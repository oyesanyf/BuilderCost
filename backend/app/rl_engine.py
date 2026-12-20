"""Continuous Reinforcement Learning (RL) Engine for BuilderCost Studio.

Continuously improves TWO core tasks across every estimate and human feedback cycle:
1. Diagram / Image Component Extraction — via a Contextual UCB1 Multi-Armed Bandit
   over extraction prompt strategies plus persistent Experience-Replay Extraction
   Lessons learned from Lean-verified runs and user corrections.
2. Material Pricing Accuracy — via an Online TD(0) Pricing Value Function keyed by
   (country_code, category, normalized_unit) that learns from live Home Depot /
   Lowe's / regional retailer quotes, BLS API prices, and user actual-cost feedback.

All state is persisted locally in SQLite (WAL mode) with zero external dependencies,
and high-reward Lean-verified trajectories can be exported as JSONL for offline
Ollama LoRA / GRPO fine-tuning.
"""
from __future__ import annotations

import json
import math
import re
import sqlite3
import threading
import uuid
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Optional

from app.config import Settings, get_settings
from app.schemas import (
    RLFeedbackItem,
    RLFeedbackResponse,
    RLLearningStep,
    RLPolicyArmStatus,
    RLPricingCalibration,
    RLStatusResponse,
)

# ==============================================================================
# Contextual Bandit Arms for Diagram Component Extraction
# ==============================================================================
EXTRACTION_ARMS: dict[str, dict[str, str]] = {
    "structured_takeoff_v1": {
        "label": "Structured CSI Takeoff",
        "guidance": (
            "Group components cleanly into canonical CSI divisions (foundation, framing, roofing, "
            "ceiling, exterior, windows_doors, plumbing, electrical, hvac, interior_finishes) "
            "with realistic residential quantities."
        ),
    },
    "sheet_dimension_grounded_v2": {
        "label": "Dimension-Grounded Plan Reader",
        "guidance": (
            "Anchor footprint_sqft and conditioned_sqft strictly to printed wall dimensions and "
            "story count on the plan; derive roof, drywall, ceiling, and flooring quantities directly "
            "from that reconciled area."
        ),
    },
    "mep_envelope_complete_v3": {
        "label": "Complete Envelope & MEP Coverage",
        "guidance": (
            "Ensure complete takeoff coverage across structural shell, thermal insulation, roof, "
            "doors/windows, plumbing fixtures, electrical panel/wiring, and HVAC tonnage without "
            "duplicating items across categories."
        ),
    },
    "regional_spec_strict_v4": {
        "label": "Regional & Masonry/Spec Strict",
        "guidance": (
            "Match local construction assemblies precisely (cement/sandcrete blocks, 12m rebar rods, "
            "gravel/sand vs. timber framing; POP vs. suspended/drywall ceilings) and never mis-tag "
            "roofing or ceilings under exterior."
        ),
    },
}

_UCB_EXPLORATION_C = 0.65
_MIN_PRICE_MULT = 0.45
_MAX_PRICE_MULT = 2.25


@dataclass(frozen=True)
class SelectedExtractionPolicy:
    arm_id: str
    arm_label: str
    context_key: str
    prompt_addendum: str
    lessons_applied: tuple[str, ...]
    ucb_score: float


@dataclass(frozen=True)
class CalibratedBaseline:
    adjusted_cents: int
    multiplier: float
    low_factor: Optional[float]
    high_factor: Optional[float]
    sample_count: int
    avg_td_error_pct: float
    source_scope: str  # e.g. "US" or "GLOBAL"


def normalize_unit_key(unit: str) -> str:
    cleaned = re.sub(r"[^a-z0-9]+", "_", (unit or "unit").strip().lower()).strip("_")
    aliases = {
        "sqft": "sq_ft",
        "sf": "sq_ft",
        "square_foot": "sq_ft",
        "square_feet": "sq_ft",
        "cuyd": "cu_yd",
        "cy": "cu_yd",
        "cubic_yard": "cu_yd",
        "ton": "tonne",
        "tons": "tonne",
        "rod": "12m_rod",
        "bag": "50kg_bag",
    }
    return aliases.get(cleaned, cleaned or "unit")


def build_extraction_context_key(*, page_count: int, structure_type: str = "auto", country_code: str = "US") -> str:
    scope = "multipage_pdf" if page_count > 1 else "single_page"
    st = (structure_type or "auto").lower()
    cc = (country_code or "US").upper()
    if st in ("cement_block_rc", "clay_brick_rc") or cc in {"NG", "GH", "KE", "ZA", "IN", "GB", "AE"}:
        style = "masonry_intl"
    else:
        style = "wood_standard"
    return f"{scope}:{style}"


class ContinuousRLEngine:
    """Thread-safe SQLite-backed Continuous Reinforcement Learning engine."""

    def __init__(self, db_path: Path) -> None:
        self.db_path = db_path
        self._lock = threading.RLock()
        self._ensure_schema()

    def _connect(self) -> sqlite3.Connection:
        self.db_path.parent.mkdir(parents=True, exist_ok=True)
        conn = sqlite3.connect(str(self.db_path), timeout=15.0)
        conn.row_factory = sqlite3.Row
        conn.execute("PRAGMA journal_mode=WAL;")
        conn.execute("PRAGMA synchronous=NORMAL;")
        return conn

    def _ensure_schema(self) -> None:
        with self._lock:
            conn = self._connect()
            try:
                conn.executescript(
                    """
                    CREATE TABLE IF NOT EXISTS extraction_bandit_arms (
                        context_key TEXT NOT NULL,
                        arm_id TEXT NOT NULL,
                        pulls INTEGER NOT NULL DEFAULT 0,
                        total_reward REAL NOT NULL DEFAULT 0.0,
                        avg_reward REAL NOT NULL DEFAULT 0.0,
                        last_updated_utc TEXT NOT NULL,
                        PRIMARY KEY (context_key, arm_id)
                    );

                    CREATE TABLE IF NOT EXISTS extraction_lessons (
                        id INTEGER PRIMARY KEY AUTOINCREMENT,
                        context_key TEXT NOT NULL,
                        lesson_text TEXT NOT NULL,
                        priority REAL NOT NULL DEFAULT 1.0,
                        source TEXT NOT NULL DEFAULT 'auto',
                        created_utc TEXT NOT NULL
                    );

                    CREATE TABLE IF NOT EXISTS pricing_policy (
                        country_code TEXT NOT NULL,
                        category TEXT NOT NULL,
                        unit_key TEXT NOT NULL,
                        learned_multiplier REAL NOT NULL DEFAULT 1.0,
                        learned_unit_cents INTEGER NOT NULL DEFAULT 0,
                        learned_low_ratio REAL,
                        learned_high_ratio REAL,
                        sample_count INTEGER NOT NULL DEFAULT 0,
                        ema_abs_td_error_pct REAL NOT NULL DEFAULT 0.0,
                        last_source TEXT NOT NULL DEFAULT 'live_web',
                        last_updated_utc TEXT NOT NULL,
                        PRIMARY KEY (country_code, category, unit_key)
                    );

                    CREATE TABLE IF NOT EXISTS rl_trajectories (
                        estimate_id TEXT PRIMARY KEY,
                        created_utc TEXT NOT NULL,
                        diagram_filename TEXT NOT NULL,
                        diagram_format TEXT NOT NULL,
                        page_count INTEGER NOT NULL,
                        selected_page INTEGER NOT NULL,
                        country_code TEXT NOT NULL,
                        currency_code TEXT NOT NULL,
                        provider TEXT NOT NULL,
                        vision_model TEXT,
                        reasoning_model TEXT,
                        context_key TEXT NOT NULL,
                        arm_id TEXT NOT NULL,
                        repair_retries INTEGER NOT NULL DEFAULT 0,
                        component_count INTEGER NOT NULL,
                        distinct_categories INTEGER NOT NULL,
                        labor_count INTEGER NOT NULL,
                        live_priced_count INTEGER NOT NULL,
                        fallback_count INTEGER NOT NULL,
                        lean_all_valid INTEGER NOT NULL,
                        extraction_reward REAL NOT NULL,
                        pricing_reward REAL NOT NULL,
                        lean_reward REAL NOT NULL,
                        total_reward REAL NOT NULL,
                        user_rating INTEGER,
                        user_feedback_reward REAL NOT NULL DEFAULT 0.0,
                        grand_total_usd REAL NOT NULL,
                        trajectory_json TEXT NOT NULL
                    );

                    CREATE TABLE IF NOT EXISTS rl_feedback (
                        id TEXT PRIMARY KEY,
                        estimate_id TEXT NOT NULL,
                        created_utc TEXT NOT NULL,
                        rating INTEGER,
                        extraction_note TEXT,
                        price_corrections_json TEXT NOT NULL,
                        reward_delta REAL NOT NULL
                    );
                    """
                )
                conn.commit()
            finally:
                conn.close()

    # ------------------------------------------------------------------
    # 1. Contextual UCB1 Extraction Policy Selection
    # ------------------------------------------------------------------
    def select_extraction_policy(
        self,
        *,
        page_count: int,
        structure_type: str = "auto",
        country_code: str = "US",
    ) -> SelectedExtractionPolicy:
        context_key = build_extraction_context_key(
            page_count=page_count,
            structure_type=structure_type,
            country_code=country_code,
        )
        now_utc = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

        with self._lock:
            conn = self._connect()
            try:
                rows = conn.execute(
                    "SELECT arm_id, pulls, avg_reward FROM extraction_bandit_arms WHERE context_key = ?",
                    (context_key,),
                ).fetchall()
                stats = {str(r["arm_id"]): (int(r["pulls"]), float(r["avg_reward"])) for r in rows}

                # Ensure every arm exists in the table for visibility
                for arm_id in EXTRACTION_ARMS:
                    if arm_id not in stats:
                        conn.execute(
                            """
                            INSERT OR IGNORE INTO extraction_bandit_arms
                            (context_key, arm_id, pulls, total_reward, avg_reward, last_updated_utc)
                            VALUES (?, ?, 0, 0.0, 0.0, ?)
                            """,
                            (context_key, arm_id, now_utc),
                        )
                        stats[arm_id] = (0, 0.0)
                conn.commit()

                total_pulls = sum(p for p, _ in stats.values())
                best_arm = "structured_takeoff_v1"
                best_score = -1e9

                for arm_id in EXTRACTION_ARMS:
                    pulls, avg_r = stats[arm_id]
                    if pulls == 0:
                        # Cold-start exploration prioritizes untouched arms deterministically
                        score = 1.5 + (0.01 * list(EXTRACTION_ARMS.keys()).index(arm_id))
                    else:
                        bonus = _UCB_EXPLORATION_C * math.sqrt(math.log(total_pulls + 1.0) / pulls)
                        score = avg_r + bonus
                    if score > best_score:
                        best_score = score
                        best_arm = arm_id

                # Fetch top 2 high-priority learned lessons for this context or global
                lesson_rows = conn.execute(
                    """
                    SELECT lesson_text FROM extraction_lessons
                    WHERE context_key IN (?, 'global')
                    ORDER BY priority DESC, id DESC
                    LIMIT 2
                    """,
                    (context_key,),
                ).fetchall()
                lessons = tuple(str(r["lesson_text"]).strip() for r in lesson_rows if str(r["lesson_text"]).strip())
            finally:
                conn.close()

        arm_meta = EXTRACTION_ARMS[best_arm]
        parts = [f"RL Extraction Policy [{arm_meta['label']}]: {arm_meta['guidance']}"]
        if lessons:
            parts.append("Learned Corrections from Prior Runs: " + " | ".join(lessons))

        return SelectedExtractionPolicy(
            arm_id=best_arm,
            arm_label=arm_meta["label"],
            context_key=context_key,
            prompt_addendum="\n".join(parts),
            lessons_applied=lessons,
            ucb_score=round(float(best_score), 4),
        )

    # ------------------------------------------------------------------
    # 2. Online TD(0) Pricing Value Function (Lookup & Update)
    # ------------------------------------------------------------------
    def get_calibrated_unit_baseline(
        self,
        *,
        country_code: str,
        category: str,
        unit: str,
        static_baseline_cents: int,
    ) -> Optional[CalibratedBaseline]:
        cc = (country_code or "US").upper()
        cat = (category or "").strip().lower()
        uk = normalize_unit_key(unit)

        with self._lock:
            conn = self._connect()
            try:
                row = conn.execute(
                    """
                    SELECT country_code, learned_multiplier, learned_low_ratio, learned_high_ratio,
                           sample_count, ema_abs_td_error_pct
                    FROM pricing_policy
                    WHERE country_code = ? AND category = ? AND unit_key = ?
                    """,
                    (cc, cat, uk),
                ).fetchone()
                if row is None and cc != "GLOBAL":
                    row = conn.execute(
                        """
                        SELECT country_code, learned_multiplier, learned_low_ratio, learned_high_ratio,
                               sample_count, ema_abs_td_error_pct
                        FROM pricing_policy
                        WHERE country_code = 'GLOBAL' AND category = ? AND unit_key = ?
                        """,
                        (cat, uk),
                    ).fetchone()
            finally:
                conn.close()

        if row is None or int(row["sample_count"]) < 1:
            return None

        mult = max(_MIN_PRICE_MULT, min(_MAX_PRICE_MULT, float(row["learned_multiplier"])))
        adj_cents = max(1, int(round(static_baseline_cents * mult)))
        low_r = float(row["learned_low_ratio"]) if row["learned_low_ratio"] is not None else None
        high_r = float(row["learned_high_ratio"]) if row["learned_high_ratio"] is not None else None

        return CalibratedBaseline(
            adjusted_cents=adj_cents,
            multiplier=round(mult, 4),
            low_factor=round(low_r, 4) if low_r is not None else None,
            high_factor=round(high_r, 4) if high_r is not None else None,
            sample_count=int(row["sample_count"]),
            avg_td_error_pct=round(float(row["ema_abs_td_error_pct"]), 2),
            source_scope=str(row["country_code"]),
        )

    def update_pricing_observation(
        self,
        *,
        country_code: str,
        category: str,
        unit: str,
        static_baseline_cents: int,
        observed_unit_cents: int,
        observed_low_cents: Optional[int] = None,
        observed_high_cents: Optional[int] = None,
        source: str = "live_web",
        also_update_global: bool = True,
    ) -> float:
        """Apply one online TD(0) update to the learned pricing multiplier. Returns |TD error %|."""
        if static_baseline_cents <= 0 or observed_unit_cents <= 0:
            return 0.0

        cc = (country_code or "US").upper()
        cat = (category or "").strip().lower()
        uk = normalize_unit_key(unit)

        target_mult = max(_MIN_PRICE_MULT, min(_MAX_PRICE_MULT, observed_unit_cents / float(static_baseline_cents)))
        obs_low_ratio: Optional[float] = None
        obs_high_ratio: Optional[float] = None
        if observed_low_cents and observed_low_cents > 0:
            obs_low_ratio = max(0.40, min(0.98, observed_low_cents / float(observed_unit_cents)))
        if observed_high_cents and observed_high_cents >= observed_unit_cents:
            obs_high_ratio = max(1.02, min(2.40, observed_high_cents / float(observed_unit_cents)))

        base_alpha = 0.55 if source == "user_feedback" else (0.30 if source == "live_api" else 0.25)
        now_utc = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
        scopes = [cc] + (["GLOBAL"] if also_update_global and cc != "GLOBAL" else [])
        primary_td_err_pct = 0.0

        with self._lock:
            conn = self._connect()
            try:
                for scope in scopes:
                    alpha0 = base_alpha if scope == cc else base_alpha * 0.5
                    row = conn.execute(
                        """
                        SELECT learned_multiplier, learned_low_ratio, learned_high_ratio,
                               sample_count, ema_abs_td_error_pct
                        FROM pricing_policy
                        WHERE country_code = ? AND category = ? AND unit_key = ?
                        """,
                        (scope, cat, uk),
                    ).fetchone()

                    if row is None:
                        cur_mult = 1.0
                        cur_low = obs_low_ratio
                        cur_high = obs_high_ratio
                        n = 0
                        cur_err = 0.0
                    else:
                        cur_mult = float(row["learned_multiplier"])
                        cur_low = float(row["learned_low_ratio"]) if row["learned_low_ratio"] is not None else obs_low_ratio
                        cur_high = float(row["learned_high_ratio"]) if row["learned_high_ratio"] is not None else obs_high_ratio
                        n = int(row["sample_count"])
                        cur_err = float(row["ema_abs_td_error_pct"])

                    td_delta = target_mult - cur_mult
                    abs_err_pct = abs(td_delta) / max(0.05, cur_mult) * 100.0
                    if scope == cc:
                        primary_td_err_pct = abs_err_pct

                    lr = alpha0 / (1.0 + 0.12 * n)
                    new_mult = max(_MIN_PRICE_MULT, min(_MAX_PRICE_MULT, cur_mult + lr * td_delta))
                    new_low = (
                        (cur_low + lr * (obs_low_ratio - cur_low))
                        if (cur_low is not None and obs_low_ratio is not None)
                        else (obs_low_ratio if cur_low is None else cur_low)
                    )
                    new_high = (
                        (cur_high + lr * (obs_high_ratio - cur_high))
                        if (cur_high is not None and obs_high_ratio is not None)
                        else (obs_high_ratio if cur_high is None else cur_high)
                    )
                    new_err = abs_err_pct if n == 0 else (0.75 * cur_err + 0.25 * abs_err_pct)
                    new_cents = max(1, int(round(static_baseline_cents * new_mult)))

                    conn.execute(
                        """
                        INSERT INTO pricing_policy (
                            country_code, category, unit_key, learned_multiplier,
                            learned_unit_cents, learned_low_ratio, learned_high_ratio,
                            sample_count, ema_abs_td_error_pct, last_source, last_updated_utc
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                        ON CONFLICT(country_code, category, unit_key) DO UPDATE SET
                            learned_multiplier = excluded.learned_multiplier,
                            learned_unit_cents = excluded.learned_unit_cents,
                            learned_low_ratio = excluded.learned_low_ratio,
                            learned_high_ratio = excluded.learned_high_ratio,
                            sample_count = excluded.sample_count,
                            ema_abs_td_error_pct = excluded.ema_abs_td_error_pct,
                            last_source = excluded.last_source,
                            last_updated_utc = excluded.last_updated_utc
                        """,
                        (
                            scope,
                            cat,
                            uk,
                            round(new_mult, 6),
                            new_cents,
                            round(new_low, 4) if new_low is not None else None,
                            round(new_high, 4) if new_high is not None else None,
                            n + 1,
                            round(new_err, 2),
                            source,
                            now_utc,
                        ),
                    )
                conn.commit()
            finally:
                conn.close()

        return round(primary_td_err_pct, 2)

    # ------------------------------------------------------------------
    # 3. Record Full Episode & Compute Verifiable RL Rewards (RLVR)
    # ------------------------------------------------------------------
    def record_estimate_episode(
        self,
        *,
        estimate_id: str,
        diagram_filename: str,
        diagram_format: str,
        page_count: int,
        selected_page: int,
        country_code: str,
        currency_code: str,
        provider: str,
        vision_model: Optional[str],
        reasoning_model: Optional[str],
        policy: SelectedExtractionPolicy,
        repair_retries: int,
        conditioned_sqft: float,
        materials: list[dict[str, Any]],
        labor: list[dict[str, Any]],
        pricing_observations: list[dict[str, Any]],
        lean_all_valid: bool,
        grand_total_usd: float,
        benchmark_in_range: bool = True,
    ) -> RLLearningStep:
        # Verifiable multi-objective reward R in [-1.0, 1.0]
        lean_reward = 0.35 if lean_all_valid else -0.50

        distinct_cats = len({str(m.get("category") or "") for m in materials if m.get("category")})
        comp_count = len(materials)
        labor_count = len(labor)

        ext_r = 0.0
        ext_r += 0.15 if repair_retries == 0 else 0.06
        ext_r += min(0.10, (distinct_cats / 6.0) * 0.10)
        ext_r += 0.05 if labor_count >= 3 else (0.02 if labor_count >= 1 else 0.0)
        ext_r += 0.05 if conditioned_sqft >= 400.0 else 0.01
        extraction_reward = round(ext_r, 4)

        live_count = sum(1 for m in materials if m.get("pricing_source") in ("live_web", "live_api"))
        fallback_count = max(0, comp_count - live_count)
        live_ratio = (live_count / float(comp_count)) if comp_count > 0 else 0.0

        # Online TD(0) update for every live retailer / BLS price observed in this episode
        td_errors: list[float] = []
        pricing_updates = 0
        for obs in pricing_observations:
            err_pct = self.update_pricing_observation(
                country_code=country_code,
                category=str(obs["category"]),
                unit=str(obs["unit"]),
                static_baseline_cents=int(obs["static_baseline_cents"]),
                observed_unit_cents=int(obs["observed_unit_cents"]),
                observed_low_cents=obs.get("observed_low_cents"),
                observed_high_cents=obs.get("observed_high_cents"),
                source=str(obs.get("source") or "live_web"),
            )
            td_errors.append(err_pct)
            pricing_updates += 1

        avg_td_err = (sum(td_errors) / len(td_errors)) if td_errors else 0.0
        consensus_bonus = max(0.0, 0.10 * (1.0 - min(1.0, avg_td_err / 60.0))) if td_errors else 0.04
        benchmark_bonus = 0.06 if benchmark_in_range else -0.06
        pricing_reward = round(max(-0.15, min(0.30, 0.14 * live_ratio + consensus_bonus + benchmark_bonus)), 4)

        total_reward = round(max(-1.0, min(1.0, lean_reward + extraction_reward + pricing_reward)), 4)
        now_utc = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

        # Auto-distill a corrective lesson if extraction needed JSON repair or had sparse divisions
        auto_lesson: Optional[str] = None
        if repair_retries > 0:
            auto_lesson = "Emit strict valid JSON on first pass matching all 15 canonical categories with positive quantities."
        elif distinct_cats < 4:
            auto_lesson = "Extract at least 5 distinct building divisions (foundation, framing, roofing, openings, MEP, finishes)."

        trajectory_blob = {
            "estimate_id": estimate_id,
            "diagram": {"filename": diagram_filename, "format": diagram_format, "page_count": page_count, "selected_page": selected_page},
            "policy_arm": policy.arm_id,
            "context_key": policy.context_key,
            "country_code": country_code,
            "materials": [
                {
                    "name": m.get("name"),
                    "category": m.get("category"),
                    "quantity": m.get("quantity"),
                    "unit": m.get("unit"),
                    "base_unit_cost_usd": m.get("base_unit_cost_usd"),
                    "pricing_source": m.get("pricing_source"),
                }
                for m in materials
            ],
            "labor": [
                {"trade": l.get("trade"), "hours": l.get("hours"), "adjusted_hourly_rate_usd": l.get("adjusted_hourly_rate_usd")}
                for l in labor
            ],
            "grand_total_usd": grand_total_usd,
            "rewards": {
                "extraction": extraction_reward,
                "pricing": pricing_reward,
                "lean": lean_reward,
                "total": total_reward,
            },
        }

        with self._lock:
            conn = self._connect()
            try:
                conn.execute(
                    """
                    INSERT OR REPLACE INTO rl_trajectories (
                        estimate_id, created_utc, diagram_filename, diagram_format,
                        page_count, selected_page, country_code, currency_code,
                        provider, vision_model, reasoning_model, context_key, arm_id,
                        repair_retries, component_count, distinct_categories, labor_count,
                        live_priced_count, fallback_count, lean_all_valid,
                        extraction_reward, pricing_reward, lean_reward, total_reward,
                        grand_total_usd, trajectory_json
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                    """,
                    (
                        estimate_id,
                        now_utc,
                        diagram_filename,
                        diagram_format,
                        page_count,
                        selected_page,
                        country_code,
                        currency_code,
                        provider,
                        vision_model,
                        reasoning_model,
                        policy.context_key,
                        policy.arm_id,
                        repair_retries,
                        comp_count,
                        distinct_cats,
                        labor_count,
                        live_count,
                        fallback_count,
                        1 if lean_all_valid else 0,
                        extraction_reward,
                        pricing_reward,
                        lean_reward,
                        total_reward,
                        grand_total_usd,
                        json.dumps(trajectory_blob, separators=(",", ":")),
                    ),
                )

                # Update UCB1 bandit arm Q-value
                row = conn.execute(
                    "SELECT pulls, total_reward FROM extraction_bandit_arms WHERE context_key = ? AND arm_id = ?",
                    (policy.context_key, policy.arm_id),
                ).fetchone()
                prev_pulls = int(row["pulls"]) if row else 0
                prev_sum = float(row["total_reward"]) if row else 0.0
                new_pulls = prev_pulls + 1
                new_sum = prev_sum + total_reward
                new_avg = new_sum / new_pulls
                conn.execute(
                    """
                    INSERT INTO extraction_bandit_arms
                    (context_key, arm_id, pulls, total_reward, avg_reward, last_updated_utc)
                    VALUES (?, ?, ?, ?, ?, ?)
                    ON CONFLICT(context_key, arm_id) DO UPDATE SET
                        pulls = excluded.pulls,
                        total_reward = excluded.total_reward,
                        avg_reward = excluded.avg_reward,
                        last_updated_utc = excluded.last_updated_utc
                    """,
                    (policy.context_key, policy.arm_id, new_pulls, round(new_sum, 4), round(new_avg, 4), now_utc),
                )

                if auto_lesson:
                    existing = conn.execute(
                        "SELECT id FROM extraction_lessons WHERE context_key = ? AND lesson_text = ?",
                        (policy.context_key, auto_lesson),
                    ).fetchone()
                    if not existing:
                        conn.execute(
                            """
                            INSERT INTO extraction_lessons (context_key, lesson_text, priority, source, created_utc)
                            VALUES (?, ?, ?, 'auto_critic', ?)
                            """,
                            (policy.context_key, auto_lesson, 0.8, now_utc),
                        )

                total_ep = int(conn.execute("SELECT COUNT(*) FROM rl_trajectories").fetchone()[0])
                conn.commit()
            finally:
                conn.close()

        return RLLearningStep(
            episode_recorded=True,
            total_episodes=total_ep,
            policy_arm=policy.arm_id,
            policy_arm_label=policy.arm_label,
            context_key=policy.context_key,
            extraction_reward=extraction_reward,
            pricing_reward=pricing_reward,
            lean_reward=lean_reward,
            total_reward=total_reward,
            pricing_updates_applied=pricing_updates,
            lessons_applied=list(policy.lessons_applied),
        )

    # ------------------------------------------------------------------
    # 4. Human-in-the-Loop Continuous RLHF Feedback
    # ------------------------------------------------------------------
    def apply_user_feedback(
        self,
        *,
        estimate_id: str,
        rating: Optional[int] = None,
        extraction_note: str = "",
        price_corrections: list[RLFeedbackItem] | None = None,
        baseline_resolver: Any = None,
    ) -> RLFeedbackResponse:
        now_utc = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
        feedback_id = f"rlfb-{uuid.uuid4().hex[:10]}"
        corrections = price_corrections or []

        # Map 1..5 star rating to [-0.40, +0.40] continuous reward delta
        reward_delta = 0.0
        if rating is not None:
            clamped_r = max(1, min(5, int(rating)))
            reward_delta = round((clamped_r - 3) * 0.20, 4)

        pricing_updates = 0
        lesson_stored = False

        with self._lock:
            conn = self._connect()
            try:
                traj = conn.execute(
                    "SELECT context_key, arm_id, country_code, total_reward, user_feedback_reward FROM rl_trajectories WHERE estimate_id = ?",
                    (estimate_id,),
                ).fetchone()
                context_key = str(traj["context_key"]) if traj else "global"
                arm_id = str(traj["arm_id"]) if traj else "structured_takeoff_v1"
                traj_cc = str(traj["country_code"]) if traj else "US"

                if traj and rating is not None:
                    prev_fb = float(traj["user_feedback_reward"])
                    diff_fb = reward_delta - prev_fb
                    new_total = round(max(-1.0, min(1.0, float(traj["total_reward"]) + diff_fb)), 4)
                    conn.execute(
                        """
                        UPDATE rl_trajectories
                        SET user_rating = ?, user_feedback_reward = ?, total_reward = ?
                        WHERE estimate_id = ?
                        """,
                        (max(1, min(5, int(rating))), reward_delta, new_total, estimate_id),
                    )
                    # Backpropagate human feedback reward delta into the selected UCB1 extraction arm
                    arm_row = conn.execute(
                        "SELECT pulls, total_reward FROM extraction_bandit_arms WHERE context_key = ? AND arm_id = ?",
                        (context_key, arm_id),
                    ).fetchone()
                    if arm_row and int(arm_row["pulls"]) > 0:
                        pulls = int(arm_row["pulls"])
                        new_sum = float(arm_row["total_reward"]) + diff_fb
                        conn.execute(
                            """
                            UPDATE extraction_bandit_arms
                            SET total_reward = ?, avg_reward = ?, last_updated_utc = ?
                            WHERE context_key = ? AND arm_id = ?
                            """,
                            (round(new_sum, 4), round(new_sum / pulls, 4), now_utc, context_key, arm_id),
                        )

                clean_note = (extraction_note or "").strip()
                if clean_note:
                    conn.execute(
                        """
                        INSERT INTO extraction_lessons (context_key, lesson_text, priority, source, created_utc)
                        VALUES (?, ?, ?, 'user_feedback', ?)
                        """,
                        (context_key, clean_note[:240], 2.0, now_utc),
                    )
                    lesson_stored = True

                conn.execute(
                    """
                    INSERT INTO rl_feedback (id, estimate_id, created_utc, rating, extraction_note, price_corrections_json, reward_delta)
                    VALUES (?, ?, ?, ?, ?, ?, ?)
                    """,
                    (
                        feedback_id,
                        estimate_id,
                        now_utc,
                        rating,
                        clean_note or None,
                        json.dumps([c.model_dump() for c in corrections], separators=(",", ":")),
                        reward_delta,
                    ),
                )
                conn.commit()
            finally:
                conn.close()

        # Apply high-alpha TD(0) pricing updates for each human-verified unit cost
        for corr in corrections:
            cc = (corr.country_code or traj_cc or "US").upper()
            obs_cents = max(1, int(round(corr.actual_unit_usd * 100)))
            static_cents = 0
            if corr.static_baseline_usd and corr.static_baseline_usd > 0:
                static_cents = int(round(corr.static_baseline_usd * 100))
            elif baseline_resolver is not None:
                static_cents = int(baseline_resolver(corr.name, corr.category, corr.unit))
            if static_cents <= 0:
                static_cents = obs_cents
            self.update_pricing_observation(
                country_code=cc,
                category=corr.category,
                unit=corr.unit,
                static_baseline_cents=static_cents,
                observed_unit_cents=obs_cents,
                source="user_feedback",
            )
            pricing_updates += 1

        status = self.get_status()
        return RLFeedbackResponse(
            feedback_id=feedback_id,
            estimate_id=estimate_id,
            reward_delta=reward_delta,
            pricing_updates_applied=pricing_updates,
            extraction_lesson_stored=lesson_stored,
            rl_status=status,
        )

    # ------------------------------------------------------------------
    # 5. Live Telemetry Status & Verified JSONL Dataset Export
    # ------------------------------------------------------------------
    def get_status(self) -> RLStatusResponse:
        with self._lock:
            conn = self._connect()
            try:
                ep_row = conn.execute(
                    """
                    SELECT COUNT(*) AS n,
                           COALESCE(AVG(total_reward), 0.0) AS avg_total,
                           COALESCE(AVG(extraction_reward), 0.0) AS avg_ext,
                           COALESCE(AVG(pricing_reward), 0.0) AS avg_price,
                           COALESCE(SUM(CASE WHEN lean_all_valid = 1 THEN 1 ELSE 0 END), 0) AS lean_pass
                    FROM rl_trajectories
                    """
                ).fetchone()
                total_ep = int(ep_row["n"])
                avg_total = round(float(ep_row["avg_total"]), 4)
                avg_ext = round(float(ep_row["avg_ext"]), 4)
                avg_price = round(float(ep_row["avg_price"]), 4)
                lean_pass_rate = round((int(ep_row["lean_pass"]) / total_ep) * 100.0, 1) if total_ep > 0 else 100.0

                fb_count = int(conn.execute("SELECT COUNT(*) FROM rl_feedback").fetchone()[0])
                lessons_count = int(conn.execute("SELECT COUNT(*) FROM extraction_lessons").fetchone()[0])

                arm_rows = conn.execute(
                    """
                    SELECT arm_id,
                           SUM(pulls) AS pulls,
                           CASE WHEN SUM(pulls) > 0 THEN SUM(total_reward) / SUM(pulls) ELSE 0.0 END AS avg_r
                    FROM extraction_bandit_arms
                    GROUP BY arm_id
                    ORDER BY avg_r DESC, pulls DESC
                    """
                ).fetchall()
                arm_map = {str(r["arm_id"]): (int(r["pulls"]), round(float(r["avg_r"]), 4)) for r in arm_rows}
                arms: list[RLPolicyArmStatus] = []
                for arm_id, meta in EXTRACTION_ARMS.items():
                    p, avg_r = arm_map.get(arm_id, (0, 0.0))
                    arms.append(
                        RLPolicyArmStatus(
                            arm_id=arm_id,
                            label=meta["label"],
                            pulls=p,
                            avg_reward=avg_r,
                        )
                    )
                arms.sort(key=lambda a: (a.avg_reward, a.pulls), reverse=True)

                price_count = int(conn.execute("SELECT COUNT(*) FROM pricing_policy").fetchone()[0])
                price_rows = conn.execute(
                    """
                    SELECT country_code, category, unit_key, learned_multiplier,
                           learned_unit_cents, sample_count, ema_abs_td_error_pct, last_source
                    FROM pricing_policy
                    ORDER BY sample_count DESC, last_updated_utc DESC
                    LIMIT 12
                    """
                ).fetchall()
                calibrations = [
                    RLPricingCalibration(
                        country_code=str(r["country_code"]),
                        category=str(r["category"]),
                        unit_key=str(r["unit_key"]),
                        learned_multiplier=round(float(r["learned_multiplier"]), 4),
                        learned_unit_usd=round(int(r["learned_unit_cents"]) / 100.0, 2),
                        sample_count=int(r["sample_count"]),
                        avg_td_error_pct=round(float(r["ema_abs_td_error_pct"]), 2),
                        last_source=str(r["last_source"]),
                    )
                    for r in price_rows
                ]

                recent_lessons = [
                    str(r["lesson_text"])
                    for r in conn.execute(
                        "SELECT lesson_text FROM extraction_lessons ORDER BY priority DESC, id DESC LIMIT 6"
                    ).fetchall()
                ]
            finally:
                conn.close()

        return RLStatusResponse(
            enabled=True,
            db_path=str(self.db_path),
            total_episodes=total_ep,
            feedback_count=fb_count,
            avg_total_reward=avg_total,
            avg_extraction_reward=avg_ext,
            avg_pricing_reward=avg_price,
            lean_pass_rate_pct=lean_pass_rate,
            learned_pricing_entries=price_count,
            learned_extraction_lessons=lessons_count,
            extraction_arms=arms,
            top_pricing_calibrations=calibrations,
            recent_lessons=recent_lessons,
        )

    def export_verified_trajectories_jsonl(self, min_reward: float = 0.25) -> str:
        """Export Lean-verified RL trajectories as JSONL for offline Ollama SFT/GRPO fine-tuning."""
        with self._lock:
            conn = self._connect()
            try:
                rows = conn.execute(
                    """
                    SELECT estimate_id, created_utc, total_reward, user_rating, trajectory_json
                    FROM rl_trajectories
                    WHERE lean_all_valid = 1 AND total_reward >= ?
                    ORDER BY total_reward DESC, created_utc DESC
                    LIMIT 500
                    """,
                    (min_reward,),
                ).fetchall()
            finally:
                conn.close()

        lines: list[str] = []
        for r in rows:
            try:
                traj = json.loads(str(r["trajectory_json"]))
            except Exception:
                continue
            record = {
                "estimate_id": str(r["estimate_id"]),
                "created_utc": str(r["created_utc"]),
                "total_reward": float(r["total_reward"]),
                "user_rating": r["user_rating"],
                "lean_verified": True,
                "trajectory": traj,
            }
            lines.append(json.dumps(record, separators=(",", ":")))
        return "\n".join(lines) + ("\n" if lines else "")


_ENGINE_CACHE_LOCK = threading.Lock()
_ENGINE_CACHE: dict[str, ContinuousRLEngine] = {}


def get_rl_engine(settings: Optional[Settings] = None) -> ContinuousRLEngine:
    cfg = settings or get_settings()
    db_path = cfg.resolved_rl_db_path()
    key = str(db_path.resolve())
    with _ENGINE_CACHE_LOCK:
        engine = _ENGINE_CACHE.get(key)
        if engine is None:
            engine = ContinuousRLEngine(db_path)
            _ENGINE_CACHE[key] = engine
        return engine
