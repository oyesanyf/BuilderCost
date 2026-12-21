"""Persistent SQLite Store for BuilderCost Studio.

Provides durable, thread-safe WAL-mode SQLite persistence across server restarts for:
1. Live Macro Series Cache (`bls_fred_series_cache`): US BLS & free FRED construction wage
   and material PPI indices (24h fresh TTL, 7-day stale-while-throttled resilience so the
   25/day unauthenticated BLS cap never wipes out live labor & material index pricing).
2. Live Online Retailer Quote Cache (`retailer_quote_cache`): Home Depot, Lowe's, Menards,
   HomeGuide, Homewyse, and international supplier search snippets (12h fresh TTL, 72h stale
   fallback when free search engines throttle burst requests).
3. Saved Estimates Ledger (`saved_estimates`): Complete Lean 4 verified estimate snapshots
   (materials, labor, developer price overrides, room codes, 5-phase breakdown, certificate
   metadata) queryable and restorable from the Web UI across browser/PC restarts.
4. Geocode & FX Cache (`geocode_cache`): Persistent Nominatim/Photon/Open-Meteo geocoding
   results (30-day TTL) so repeat locations resolve in <1 ms offline or online.

Security invariant: ZERO paid AI or search API keys are ever persisted in SQLite.
"""
from __future__ import annotations

import json
import re
import sqlite3
import threading
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Optional

from app.config import Settings, get_settings

# Default cache retention windows
BLS_FRESH_TTL_SECONDS = 24.0 * 3600.0        # 24 hours fresh
BLS_STALE_MAX_SECONDS = 7.0 * 24.0 * 3600.0  # 7 days stale fallback when BLS daily cap is hit
RETAILER_FRESH_TTL_SECONDS = 12.0 * 3600.0   # 12 hours fresh
RETAILER_STALE_MAX_SECONDS = 72.0 * 3600.0   # 72 hours stale fallback when free search throttles
GEOCODE_TTL_SECONDS = 30.0 * 24.0 * 3600.0   # 30 days
MAX_SAVED_ESTIMATE_PREVIEW_BYTES = 1_600_000

_SAFE_ESTIMATE_ID_RE = re.compile(r"^[A-Za-z0-9_-]{1,80}$")

_SCHEMA_SQL = """
CREATE TABLE IF NOT EXISTS bls_fred_series_cache (
    series_id     TEXT PRIMARY KEY,
    value         REAL NOT NULL,
    period_label  TEXT NOT NULL,
    source        TEXT NOT NULL,
    fetched_at    REAL NOT NULL
);

CREATE TABLE IF NOT EXISTS retailer_quote_cache (
    cache_key     TEXT PRIMARY KEY,
    query         TEXT NOT NULL,
    country_code  TEXT NOT NULL,
    snippets_json TEXT NOT NULL,
    fetched_at    REAL NOT NULL
);

CREATE TABLE IF NOT EXISTS geocode_cache (
    query_key     TEXT PRIMARY KEY,
    payload_json  TEXT NOT NULL,
    fetched_at    REAL NOT NULL
);

CREATE TABLE IF NOT EXISTS saved_estimates (
    estimate_id        TEXT PRIMARY KEY,
    created_at_utc     TEXT NOT NULL,
    updated_at_utc     TEXT NOT NULL,
    property_location  TEXT NOT NULL,
    country_code       TEXT NOT NULL,
    plan_filename      TEXT NOT NULL,
    conditioned_sqft   REAL NOT NULL,
    active_tier        TEXT NOT NULL,
    display_currency   TEXT NOT NULL,
    grand_total_usd    REAL NOT NULL,
    low_total_usd      REAL NOT NULL,
    high_total_usd     REAL NOT NULL,
    lean_verified      INTEGER NOT NULL,
    certificate_id     TEXT NOT NULL,
    report_sha256      TEXT NOT NULL,
    overrides_applied  INTEGER NOT NULL DEFAULT 0,
    live_priced_count  INTEGER NOT NULL DEFAULT 0,
    total_line_count   INTEGER NOT NULL DEFAULT 0,
    payload_json       TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_saved_estimates_updated
    ON saved_estimates (updated_at_utc DESC);

CREATE INDEX IF NOT EXISTS idx_retailer_quote_fetched
    ON retailer_quote_cache (fetched_at DESC);
"""


def _utc_now_iso() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def is_valid_estimate_id(estimate_id: str) -> bool:
    return bool(estimate_id and _SAFE_ESTIMATE_ID_RE.match(estimate_id))


def _compact_estimate_payload_for_db(payload: dict[str, Any]) -> dict[str, Any]:
    """Keep complete estimate data while trimming oversized duplicate base64 diagram previews."""
    copy = json.loads(json.dumps(payload))
    diag = copy.get("diagram")
    if isinstance(diag, dict):
        raw_url = diag.get("preview_data_url") or ""
        ann_url = diag.get("annotated_preview_data_url") or ""
        if len(raw_url) + len(ann_url) > MAX_SAVED_ESTIMATE_PREVIEW_BYTES:
            if ann_url and len(ann_url) <= MAX_SAVED_ESTIMATE_PREVIEW_BYTES:
                diag["preview_data_url"] = ann_url
            else:
                diag["annotated_preview_data_url"] = None
                if len(raw_url) > MAX_SAVED_ESTIMATE_PREVIEW_BYTES:
                    diag["preview_data_url"] = ""
    return copy


class BuilderCostStore:
    """Thread-safe SQLite persistence layer for live pricing caches and saved estimates."""

    def __init__(self, db_path: Path) -> None:
        self.db_path = Path(db_path)
        self.db_path.parent.mkdir(parents=True, exist_ok=True)
        self._lock = threading.RLock()
        self._init_db()

    def _connect(self) -> sqlite3.Connection:
        conn = sqlite3.connect(str(self.db_path), timeout=10.0, check_same_thread=False)
        conn.row_factory = sqlite3.Row
        conn.execute("PRAGMA journal_mode=WAL;")
        conn.execute("PRAGMA synchronous=NORMAL;")
        conn.execute("PRAGMA temp_store=MEMORY;")
        return conn

    def _init_db(self) -> None:
        with self._lock:
            with self._connect() as conn:
                conn.executescript(_SCHEMA_SQL)

    # =========================================================================
    # 1. BLS / FRED Macro Series Cache
    # =========================================================================
    def get_macro_series(
        self,
        series_ids: list[str],
        *,
        max_age_seconds: float = BLS_FRESH_TTL_SECONDS,
    ) -> dict[str, tuple[float, str, str]]:
        """Return {series_id: (value, period_label, source)} for non-expired series."""
        if not series_ids:
            return {}
        wanted = set(series_ids)
        cutoff = time.time() - max_age_seconds
        out: dict[str, tuple[float, str, str]] = {}
        with self._lock:
            with self._connect() as conn:
                rows = conn.execute(
                    "SELECT series_id, value, period_label, source, fetched_at "
                    "FROM bls_fred_series_cache "
                    "WHERE fetched_at >= ?",
                    (cutoff,),
                ).fetchall()
                for row in rows:
                    sid = str(row["series_id"])
                    if sid in wanted:
                        out[sid] = (
                            float(row["value"]),
                            str(row["period_label"]),
                            str(row["source"]),
                        )
        return out

    def save_macro_series(
        self,
        entries: dict[str, tuple[float, str, str]],
    ) -> int:
        """Persist {series_id: (value, period_label, source)} to SQLite."""
        if not entries:
            return 0
        now_ts = time.time()
        rows = [
            (sid, float(val), str(period), str(source), now_ts)
            for sid, (val, period, source) in entries.items()
            if sid
        ]
        if not rows:
            return 0
        with self._lock:
            with self._connect() as conn:
                conn.executemany(
                    "INSERT INTO bls_fred_series_cache (series_id, value, period_label, source, fetched_at) "
                    "VALUES (?, ?, ?, ?, ?) "
                    "ON CONFLICT(series_id) DO UPDATE SET "
                    "value = excluded.value, period_label = excluded.period_label, "
                    "source = excluded.source, fetched_at = excluded.fetched_at",
                    rows,
                )
        return len(rows)

    # =========================================================================
    # 2. Online Retailer Search Snippet Cache
    # =========================================================================
    def get_retailer_snippets(
        self,
        cache_key: str,
        *,
        max_age_seconds: float = RETAILER_FRESH_TTL_SECONDS,
    ) -> Optional[list[dict[str, str]]]:
        if not cache_key:
            return None
        cutoff = time.time() - max_age_seconds
        with self._lock:
            with self._connect() as conn:
                row = conn.execute(
                    "SELECT snippets_json FROM retailer_quote_cache "
                    "WHERE cache_key = ? AND fetched_at >= ?",
                    (cache_key, cutoff),
                ).fetchone()
        if row is None:
            return None
        try:
            parsed = json.loads(str(row["snippets_json"]))
            if isinstance(parsed, list):
                return [x for x in parsed if isinstance(x, dict)]
        except Exception:
            return None
        return None

    def save_retailer_snippets(
        self,
        cache_key: str,
        query: str,
        country_code: str,
        snippets: list[dict[str, str]],
    ) -> None:
        if not cache_key or not snippets:
            return
        now_ts = time.time()
        blob = json.dumps(snippets[:10], ensure_ascii=False)
        with self._lock:
            with self._connect() as conn:
                conn.execute(
                    "INSERT INTO retailer_quote_cache (cache_key, query, country_code, snippets_json, fetched_at) "
                    "VALUES (?, ?, ?, ?, ?) "
                    "ON CONFLICT(cache_key) DO UPDATE SET "
                    "query = excluded.query, country_code = excluded.country_code, "
                    "snippets_json = excluded.snippets_json, fetched_at = excluded.fetched_at",
                    (cache_key, query[:400], (country_code or "US").upper()[:8], blob, now_ts),
                )

    # =========================================================================
    # 3. Geocode Cache
    # =========================================================================
    def get_geocode(
        self,
        query_key: str,
        *,
        max_age_seconds: float = GEOCODE_TTL_SECONDS,
    ) -> Optional[dict[str, Any]]:
        if not query_key:
            return None
        cutoff = time.time() - max_age_seconds
        with self._lock:
            with self._connect() as conn:
                row = conn.execute(
                    "SELECT payload_json FROM geocode_cache WHERE query_key = ? AND fetched_at >= ?",
                    (query_key.lower().strip(), cutoff),
                ).fetchone()
        if row is None:
            return None
        try:
            parsed = json.loads(str(row["payload_json"]))
            return parsed if isinstance(parsed, dict) else None
        except Exception:
            return None

    def save_geocode(self, query_key: str, payload: dict[str, Any]) -> None:
        if not query_key or not isinstance(payload, dict):
            return
        with self._lock:
            with self._connect() as conn:
                conn.execute(
                    "INSERT INTO geocode_cache (query_key, payload_json, fetched_at) "
                    "VALUES (?, ?, ?) "
                    "ON CONFLICT(query_key) DO UPDATE SET "
                    "payload_json = excluded.payload_json, fetched_at = excluded.fetched_at",
                    (query_key.lower().strip(), json.dumps(payload, ensure_ascii=False), time.time()),
                )

    # =========================================================================
    # 4. Saved Estimates Persistence
    # =========================================================================
    def save_estimate(
        self,
        payload: dict[str, Any],
        *,
        active_tier: str = "medium",
        overrides_applied: int = 0,
    ) -> bool:
        estimate_id = str(payload.get("estimate_id") or "").strip()
        if not is_valid_estimate_id(estimate_id):
            return False

        compact = _compact_estimate_payload_for_db(payload)
        loc = compact.get("location") or {}
        diag = compact.get("diagram") or {}
        bsum = compact.get("building_summary") or {}
        tiers = compact.get("tiers") or {}
        cert = compact.get("report_certificate") or {}

        tier_key = active_tier if active_tier in ("low", "medium", "high") else "medium"
        med_totals = (tiers.get(tier_key) or {}).get("totals") or compact.get("totals") or {}
        low_totals = (tiers.get("low") or {}).get("totals") or {}
        high_totals = (tiers.get("high") or {}).get("totals") or {}

        active_mats = (tiers.get(tier_key) or {}).get("materials") or compact.get("materials") or []
        active_labs = (tiers.get(tier_key) or {}).get("labor") or compact.get("labor") or []
        live_count = sum(
            1 for item in [*active_mats, *active_labs]
            if isinstance(item, dict) and item.get("pricing_source") in ("live_web", "live_api", "developer_override")
        )
        total_lines = len(active_mats) + len(active_labs)

        now_iso = _utc_now_iso()
        blob = json.dumps(compact, ensure_ascii=False)

        with self._lock:
            with self._connect() as conn:
                conn.execute(
                    "INSERT INTO saved_estimates ("
                    "  estimate_id, created_at_utc, updated_at_utc, property_location, country_code, "
                    "  plan_filename, conditioned_sqft, active_tier, display_currency, "
                    "  grand_total_usd, low_total_usd, high_total_usd, lean_verified, "
                    "  certificate_id, report_sha256, overrides_applied, live_priced_count, "
                    "  total_line_count, payload_json"
                    ") VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) "
                    "ON CONFLICT(estimate_id) DO UPDATE SET "
                    "  updated_at_utc = excluded.updated_at_utc, "
                    "  property_location = excluded.property_location, "
                    "  country_code = excluded.country_code, "
                    "  plan_filename = excluded.plan_filename, "
                    "  conditioned_sqft = excluded.conditioned_sqft, "
                    "  active_tier = excluded.active_tier, "
                    "  display_currency = excluded.display_currency, "
                    "  grand_total_usd = excluded.grand_total_usd, "
                    "  low_total_usd = excluded.low_total_usd, "
                    "  high_total_usd = excluded.high_total_usd, "
                    "  lean_verified = excluded.lean_verified, "
                    "  certificate_id = excluded.certificate_id, "
                    "  report_sha256 = excluded.report_sha256, "
                    "  overrides_applied = excluded.overrides_applied, "
                    "  live_priced_count = excluded.live_priced_count, "
                    "  total_line_count = excluded.total_line_count, "
                    "  payload_json = excluded.payload_json",
                    (
                        estimate_id,
                        now_iso,
                        now_iso,
                        str(loc.get("display_name") or loc.get("query") or "Unknown Location")[:260],
                        str(loc.get("country_code") or "US").upper()[:8],
                        str(diag.get("filename") or "diagram")[:180],
                        float(bsum.get("conditioned_sqft") or 0.0),
                        tier_key,
                        str(loc.get("currency_code") or "USD").upper()[:8],
                        float(med_totals.get("grand_total_usd") or 0.0),
                        float(low_totals.get("grand_total_usd") or 0.0),
                        float(high_totals.get("grand_total_usd") or 0.0),
                        1 if bool(cert.get("verified")) else 0,
                        str(cert.get("certificate_id") or "")[:64],
                        str(cert.get("report_sha256") or "")[:128],
                        int(overrides_applied),
                        int(live_count),
                        int(total_lines),
                        blob,
                    ),
                )
        return True

    def update_estimate_recalculation(
        self,
        estimate_id: str,
        recalc_payload: dict[str, Any],
        *,
        building_summary: dict[str, Any],
        location: dict[str, Any],
    ) -> bool:
        """Merge a developer-edited recalculation into the persisted SQLite estimate record."""
        if not is_valid_estimate_id(estimate_id):
            return False
        existing = self.get_estimate(estimate_id)
        if existing is not None:
            merged = dict(existing)
            merged["tiers"] = recalc_payload.get("tiers", merged.get("tiers"))
            merged["materials"] = recalc_payload.get("materials", merged.get("materials"))
            merged["labor"] = recalc_payload.get("labor", merged.get("labor"))
            merged["totals"] = recalc_payload.get("totals", merged.get("totals"))
            merged["lean_validation"] = recalc_payload.get("lean_validation", merged.get("lean_validation"))
            merged["report_certificate"] = recalc_payload.get("report_certificate", merged.get("report_certificate"))
            merged["benchmark_comparison"] = recalc_payload.get("benchmark_comparison", merged.get("benchmark_comparison"))
        else:
            merged = {
                "estimate_id": estimate_id,
                "building_summary": building_summary,
                "location": location,
                "diagram": {"filename": "recalculated-estimate"},
                "tiers": recalc_payload.get("tiers") or {},
                "materials": recalc_payload.get("materials") or [],
                "labor": recalc_payload.get("labor") or [],
                "totals": recalc_payload.get("totals") or {},
                "lean_validation": recalc_payload.get("lean_validation") or {},
                "report_certificate": recalc_payload.get("report_certificate") or {},
                "benchmark_comparison": recalc_payload.get("benchmark_comparison"),
            }
        return self.save_estimate(
            merged,
            active_tier=str(recalc_payload.get("active_tier") or "medium"),
            overrides_applied=int(recalc_payload.get("overrides_applied") or 0),
        )

    def list_estimates(self, limit: int = 30) -> list[dict[str, Any]]:
        safe_limit = max(1, min(100, int(limit)))
        with self._lock:
            with self._connect() as conn:
                rows = conn.execute(
                    "SELECT estimate_id, created_at_utc, updated_at_utc, property_location, "
                    "  country_code, plan_filename, conditioned_sqft, active_tier, display_currency, "
                    "  grand_total_usd, low_total_usd, high_total_usd, lean_verified, "
                    "  certificate_id, overrides_applied, live_priced_count, total_line_count "
                    "FROM saved_estimates "
                    "ORDER BY updated_at_utc DESC LIMIT ?",
                    (safe_limit,),
                ).fetchall()
        return [
            {
                "estimate_id": str(r["estimate_id"]),
                "created_at_utc": str(r["created_at_utc"]),
                "updated_at_utc": str(r["updated_at_utc"]),
                "property_location": str(r["property_location"]),
                "country_code": str(r["country_code"]),
                "plan_filename": str(r["plan_filename"]),
                "conditioned_sqft": float(r["conditioned_sqft"]),
                "active_tier": str(r["active_tier"]),
                "display_currency": str(r["display_currency"]),
                "grand_total_usd": float(r["grand_total_usd"]),
                "low_total_usd": float(r["low_total_usd"]),
                "high_total_usd": float(r["high_total_usd"]),
                "lean_verified": bool(r["lean_verified"]),
                "certificate_id": str(r["certificate_id"]),
                "overrides_applied": int(r["overrides_applied"]),
                "live_priced_count": int(r["live_priced_count"]),
                "total_line_count": int(r["total_line_count"]),
            }
            for r in rows
        ]

    def get_estimate(self, estimate_id: str) -> Optional[dict[str, Any]]:
        if not is_valid_estimate_id(estimate_id):
            return None
        with self._lock:
            with self._connect() as conn:
                row = conn.execute(
                    "SELECT payload_json FROM saved_estimates WHERE estimate_id = ?",
                    (estimate_id,),
                ).fetchone()
        if row is None:
            return None
        try:
            parsed = json.loads(str(row["payload_json"]))
            return parsed if isinstance(parsed, dict) else None
        except Exception:
            return None

    def delete_estimate(self, estimate_id: str) -> bool:
        if not is_valid_estimate_id(estimate_id):
            return False
        with self._lock:
            with self._connect() as conn:
                cur = conn.execute(
                    "DELETE FROM saved_estimates WHERE estimate_id = ?",
                    (estimate_id,),
                )
                return cur.rowcount > 0

    def update_estimate_agreements(
        self,
        estimate_id: str,
        *,
        agreed_materials: list[str],
        agreed_labor: list[str],
    ) -> bool:
        """Autosave developer Agree checkmarks for an estimate directly into SQLite."""
        if not is_valid_estimate_id(estimate_id):
            return False
        existing = self.get_estimate(estimate_id)
        if existing is None:
            return False
        clean_mats = sorted({str(x).strip()[:40] for x in agreed_materials if str(x).strip()})
        clean_labs = sorted({str(x).strip()[:40] for x in agreed_labor if str(x).strip()})
        existing["developer_agreements"] = {
            "materials": clean_mats,
            "labor": clean_labs,
            "updated_at_utc": _utc_now_iso(),
        }
        now_iso = _utc_now_iso()
        blob = json.dumps(existing, ensure_ascii=False)
        with self._lock:
            with self._connect() as conn:
                cur = conn.execute(
                    "UPDATE saved_estimates SET updated_at_utc = ?, payload_json = ? WHERE estimate_id = ?",
                    (now_iso, blob, estimate_id),
                )
                return cur.rowcount > 0

    def get_status(self) -> dict[str, Any]:
        with self._lock:
            with self._connect() as conn:
                est_cnt = int(conn.execute("SELECT COUNT(*) FROM saved_estimates").fetchone()[0])
                macro_cnt = int(conn.execute("SELECT COUNT(*) FROM bls_fred_series_cache").fetchone()[0])
                ret_cnt = int(conn.execute("SELECT COUNT(*) FROM retailer_quote_cache").fetchone()[0])
                geo_cnt = int(conn.execute("SELECT COUNT(*) FROM geocode_cache").fetchone()[0])
        size_bytes = self.db_path.stat().st_size if self.db_path.is_file() else 0
        return {
            "enabled": True,
            "db_path": str(self.db_path),
            "db_size_bytes": size_bytes,
            "saved_estimates_count": est_cnt,
            "cached_macro_series_count": macro_cnt,
            "cached_retailer_queries_count": ret_cnt,
            "cached_geocodes_count": geo_cnt,
        }


_STORE_LOCK = threading.Lock()
_STORES: dict[str, BuilderCostStore] = {}


def get_store(settings: Optional[Settings] = None) -> BuilderCostStore:
    cfg = settings or get_settings()
    resolved = str(cfg.resolved_app_db_path().resolve())
    with _STORE_LOCK:
        store = _STORES.get(resolved)
        if store is None:
            store = BuilderCostStore(Path(resolved))
            _STORES[resolved] = store
        return store
