use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::Utc;
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use crate::config::Settings;
use crate::schemas::{
    EstimateChatMessage, EstimateRevisionSummary, PersistenceStatusResponse, SavedEstimateSummary,
};

pub const BLS_FRESH_TTL_SECONDS: f64 = 24.0 * 3600.0;
pub const BLS_STALE_MAX_SECONDS: f64 = 7.0 * 24.0 * 3600.0;
pub const RETAILER_FRESH_TTL_SECONDS: f64 = 12.0 * 3600.0;
pub const RETAILER_STALE_MAX_SECONDS: f64 = 72.0 * 3600.0;
pub const GEOCODE_TTL_SECONDS: f64 = 30.0 * 24.0 * 3600.0;
pub const MAX_SAVED_ESTIMATE_PREVIEW_BYTES: usize = 1_600_000;
pub const MAX_REVISIONS_PER_ESTIMATE: i64 = 100;

const SCHEMA_SQL: &str = r#"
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

CREATE TABLE IF NOT EXISTS estimate_revisions (
    revision_id        INTEGER PRIMARY KEY AUTOINCREMENT,
    estimate_id        TEXT NOT NULL,
    revision_number    INTEGER NOT NULL,
    created_at_utc     TEXT NOT NULL,
    event_type         TEXT NOT NULL,
    summary_note       TEXT NOT NULL,
    active_tier        TEXT NOT NULL,
    display_currency   TEXT NOT NULL,
    grand_total_usd    REAL NOT NULL,
    low_total_usd      REAL NOT NULL,
    high_total_usd     REAL NOT NULL,
    overrides_applied  INTEGER NOT NULL DEFAULT 0,
    lean_verified      INTEGER NOT NULL,
    certificate_id     TEXT NOT NULL,
    report_sha256      TEXT NOT NULL,
    payload_json       TEXT NOT NULL,
    FOREIGN KEY (estimate_id) REFERENCES saved_estimates(estimate_id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS estimate_chat_messages (
    message_id         INTEGER PRIMARY KEY AUTOINCREMENT,
    estimate_id        TEXT NOT NULL,
    created_at_utc     TEXT NOT NULL,
    role               TEXT NOT NULL,
    message_text       TEXT NOT NULL,
    changes_json       TEXT NOT NULL DEFAULT '[]',
    before_total_usd   REAL,
    after_total_usd    REAL,
    revision_number    INTEGER,
    previous_rev_num   INTEGER,
    engine_used        TEXT NOT NULL DEFAULT '',
    FOREIGN KEY (estimate_id) REFERENCES saved_estimates(estimate_id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_saved_estimates_updated
    ON saved_estimates (updated_at_utc DESC);

CREATE INDEX IF NOT EXISTS idx_retailer_quote_fetched
    ON retailer_quote_cache (fetched_at DESC);

CREATE UNIQUE INDEX IF NOT EXISTS idx_estimate_revisions_est_num
    ON estimate_revisions (estimate_id, revision_number);

CREATE INDEX IF NOT EXISTS idx_estimate_revisions_est_desc
    ON estimate_revisions (estimate_id, revision_number DESC);

CREATE INDEX IF NOT EXISTS idx_estimate_chat_est_id
    ON estimate_chat_messages (estimate_id, message_id ASC);
"#;

fn utc_now_iso() -> String {
    Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn unix_timestamp_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

fn safe_estimate_id_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_-]{1,80}$").expect("valid estimate_id regex"))
}

pub fn is_valid_estimate_id(estimate_id: &str) -> bool {
    !estimate_id.is_empty() && safe_estimate_id_regex().is_match(estimate_id)
}

pub fn compact_estimate_payload_for_db(payload: &Value) -> Value {
    let mut copy = payload.clone();
    if let Some(diag) = copy.get_mut("diagram").and_then(Value::as_object_mut) {
        let raw_url = diag
            .get("preview_data_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let ann_url = diag
            .get("annotated_preview_data_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if raw_url.len() + ann_url.len() > MAX_SAVED_ESTIMATE_PREVIEW_BYTES {
            if !ann_url.is_empty() && ann_url.len() <= MAX_SAVED_ESTIMATE_PREVIEW_BYTES {
                diag.insert("preview_data_url".to_string(), Value::String(ann_url));
            } else {
                diag.insert("annotated_preview_data_url".to_string(), Value::Null);
                if raw_url.len() > MAX_SAVED_ESTIMATE_PREVIEW_BYTES {
                    diag.insert("preview_data_url".to_string(), Value::String(String::new()));
                }
            }
        }
    }
    copy
}

pub struct BuilderCostStore {
    pub db_path: PathBuf,
    lock: Mutex<()>,
}

impl BuilderCostStore {
    pub fn new(db_path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let db_path = db_path.as_ref().to_path_buf();
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let store = Self {
            db_path,
            lock: Mutex::new(()),
        };
        store.init_db()?;
        Ok(store)
    }

    fn connect(&self) -> rusqlite::Result<Connection> {
        let conn = Connection::open(&self.db_path)?;
        conn.busy_timeout(Duration::from_secs(10))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA temp_store=MEMORY;
             PRAGMA foreign_keys=ON;",
        )?;
        Ok(conn)
    }

    fn init_db(&self) -> rusqlite::Result<()> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let conn = self.connect()?;
        conn.execute_batch(SCHEMA_SQL)?;
        Ok(())
    }

    // =========================================================================
    // 1. BLS / FRED Macro Series Cache
    // =========================================================================
    pub fn get_macro_series(
        &self,
        series_ids: &[String],
        max_age_seconds: f64,
    ) -> HashMap<String, (f64, String, String)> {
        if series_ids.is_empty() {
            return HashMap::new();
        }
        let wanted: BTreeSet<&str> = series_ids.iter().map(String::as_str).collect();
        let cutoff = unix_timestamp_secs() - max_age_seconds;
        let mut out = HashMap::new();
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(conn) = self.connect() else {
            return out;
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT series_id, value, period_label, source, fetched_at \
             FROM bls_fred_series_cache WHERE fetched_at >= ?1",
        ) else {
            return out;
        };
        let Ok(rows) = stmt.query_map(params![cutoff], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, f64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        }) else {
            return out;
        };
        for row in rows.flatten() {
            if wanted.contains(row.0.as_str()) {
                out.insert(row.0, (row.1, row.2, row.3));
            }
        }
        out
    }

    pub fn save_macro_series(&self, entries: &HashMap<String, (f64, String, String)>) -> usize {
        if entries.is_empty() {
            return 0;
        }
        let now_ts = unix_timestamp_secs();
        let rows: Vec<(&str, f64, &str, &str)> = entries
            .iter()
            .filter(|(sid, _)| !sid.is_empty())
            .map(|(sid, (val, period, source))| (sid.as_str(), *val, period.as_str(), source.as_str()))
            .collect();
        if rows.is_empty() {
            return 0;
        }
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(mut conn) = self.connect() else {
            return 0;
        };
        let Ok(tx) = conn.transaction() else {
            return 0;
        };
        {
            let Ok(mut stmt) = tx.prepare(
                "INSERT INTO bls_fred_series_cache (series_id, value, period_label, source, fetched_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT(series_id) DO UPDATE SET \
                 value = excluded.value, period_label = excluded.period_label, \
                 source = excluded.source, fetched_at = excluded.fetched_at",
            ) else {
                return 0;
            };
            for &(sid, val, period, source) in &rows {
                if stmt.execute(params![sid, val, period, source, now_ts]).is_err() {
                    return 0;
                }
            }
        }
        if tx.commit().is_ok() {
            rows.len()
        } else {
            0
        }
    }

    // =========================================================================
    // 2. Online Retailer Search Snippet Cache
    // =========================================================================
    pub fn get_retailer_snippets(
        &self,
        cache_key: &str,
        max_age_seconds: f64,
    ) -> Option<Vec<HashMap<String, String>>> {
        if cache_key.is_empty() {
            return None;
        }
        let cutoff = unix_timestamp_secs() - max_age_seconds;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let conn = self.connect().ok()?;
        let blob: Option<String> = conn
            .query_row(
                "SELECT snippets_json FROM retailer_quote_cache WHERE cache_key = ?1 AND fetched_at >= ?2",
                params![cache_key, cutoff],
                |row| row.get(0),
            )
            .optional()
            .ok()??;
        let raw = blob?;
        serde_json::from_str::<Vec<HashMap<String, String>>>(&raw).ok()
    }

    pub fn save_retailer_snippets(
        &self,
        cache_key: &str,
        query: &str,
        country_code: &str,
        snippets: &[HashMap<String, String>],
    ) {
        if cache_key.is_empty() || snippets.is_empty() {
            return;
        }
        let now_ts = unix_timestamp_secs();
        let capped: Vec<&HashMap<String, String>> = snippets.iter().take(10).collect();
        let Ok(blob) = serde_json::to_string(&capped) else {
            return;
        };
        let cc = if country_code.trim().is_empty() {
            "US".to_string()
        } else {
            truncate_chars(&country_code.to_ascii_uppercase(), 8)
        };
        let q = truncate_chars(query, 400);
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(conn) = self.connect() {
            let _ = conn.execute(
                "INSERT INTO retailer_quote_cache (cache_key, query, country_code, snippets_json, fetched_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT(cache_key) DO UPDATE SET \
                 query = excluded.query, country_code = excluded.country_code, \
                 snippets_json = excluded.snippets_json, fetched_at = excluded.fetched_at",
                params![cache_key, q, cc, blob, now_ts],
            );
        }
    }

    // =========================================================================
    // 3. Geocode Cache
    // =========================================================================
    pub fn get_geocode(&self, query_key: &str, max_age_seconds: f64) -> Option<Value> {
        if query_key.is_empty() {
            return None;
        }
        let cutoff = unix_timestamp_secs() - max_age_seconds;
        let normalized = query_key.to_ascii_lowercase().trim().to_string();
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let conn = self.connect().ok()?;
        let blob: Option<String> = conn
            .query_row(
                "SELECT payload_json FROM geocode_cache WHERE query_key = ?1 AND fetched_at >= ?2",
                params![normalized, cutoff],
                |row| row.get(0),
            )
            .optional()
            .ok()??;
        let parsed: Value = serde_json::from_str(&blob?).ok()?;
        if parsed.is_object() {
            Some(parsed)
        } else {
            None
        }
    }

    pub fn save_geocode(&self, query_key: &str, payload: &Value) {
        if query_key.is_empty() || !payload.is_object() {
            return;
        }
        let normalized = query_key.to_ascii_lowercase().trim().to_string();
        let Ok(blob) = serde_json::to_string(payload) else {
            return;
        };
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(conn) = self.connect() {
            let _ = conn.execute(
                "INSERT INTO geocode_cache (query_key, payload_json, fetched_at) \
                 VALUES (?1, ?2, ?3) \
                 ON CONFLICT(query_key) DO UPDATE SET \
                 payload_json = excluded.payload_json, fetched_at = excluded.fetched_at",
                params![normalized, blob, unix_timestamp_secs()],
            );
        }
    }

    // =========================================================================
    // 4. Saved Estimates & Revision History Persistence
    // =========================================================================
    pub fn save_estimate(
        &self,
        payload: &Value,
        active_tier: &str,
        overrides_applied: i64,
    ) -> bool {
        self.save_estimate_with_revision(
            payload,
            active_tier,
            overrides_applied,
            "initial_estimate",
            "Initial Lean 4 verified estimate",
        )
        .is_some()
    }

    pub fn save_estimate_with_revision(
        &self,
        payload: &Value,
        active_tier: &str,
        overrides_applied: i64,
        event_type: &str,
        summary_note: &str,
    ) -> Option<i64> {
        let estimate_id = payload
            .get("estimate_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if !is_valid_estimate_id(estimate_id) {
            return None;
        }

        let compact = compact_estimate_payload_for_db(payload);
        let loc = compact.get("location");
        let diag = compact.get("diagram");
        let bsum = compact.get("building_summary");
        let tiers = compact.get("tiers");
        let cert = compact.get("report_certificate");

        let tier_key = match active_tier {
            "low" | "medium" | "high" => active_tier,
            _ => "medium",
        };

        let tier_obj = tiers.and_then(|t| t.get(tier_key));
        let med_totals = tier_obj
            .and_then(|t| t.get("totals"))
            .or_else(|| compact.get("totals"));
        let low_totals = tiers.and_then(|t| t.get("low")).and_then(|t| t.get("totals"));
        let high_totals = tiers
            .and_then(|t| t.get("high"))
            .and_then(|t| t.get("totals"));

        let active_mats = tier_obj
            .and_then(|t| t.get("materials"))
            .or_else(|| compact.get("materials"))
            .and_then(Value::as_array);
        let active_labs = tier_obj
            .and_then(|t| t.get("labor"))
            .or_else(|| compact.get("labor"))
            .and_then(Value::as_array);

        let mut live_count: i64 = 0;
        let mut total_lines: i64 = 0;
        for arr in [active_mats, active_labs].into_iter().flatten() {
            total_lines += arr.len() as i64;
            for item in arr {
                if let Some(src) = item.get("pricing_source").and_then(Value::as_str) {
                    if matches!(src, "live_web" | "live_api" | "developer_override") {
                        live_count += 1;
                    }
                }
            }
        }

        let prop_loc_raw = loc
            .and_then(|l| l.get("display_name").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .or_else(|| loc.and_then(|l| l.get("query").and_then(Value::as_str)))
            .filter(|s| !s.is_empty())
            .unwrap_or("Unknown Location");
        let property_location = truncate_chars(prop_loc_raw, 260);

        let cc_raw = loc
            .and_then(|l| l.get("country_code").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .unwrap_or("US");
        let country_code = truncate_chars(&cc_raw.to_ascii_uppercase(), 8);

        let plan_raw = diag
            .and_then(|d| d.get("filename").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .unwrap_or("diagram");
        let plan_filename = truncate_chars(plan_raw, 180);

        let conditioned_sqft = bsum
            .and_then(|b| b.get("conditioned_sqft").and_then(Value::as_f64))
            .unwrap_or(0.0);

        let curr_raw = loc
            .and_then(|l| l.get("currency_code").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .unwrap_or("USD");
        let display_currency = truncate_chars(&curr_raw.to_ascii_uppercase(), 8);

        let grand_total_usd = med_totals
            .and_then(|t| t.get("grand_total_usd").and_then(Value::as_f64))
            .unwrap_or(0.0);
        let low_total_usd = low_totals
            .and_then(|t| t.get("grand_total_usd").and_then(Value::as_f64))
            .unwrap_or(0.0);
        let high_total_usd = high_totals
            .and_then(|t| t.get("grand_total_usd").and_then(Value::as_f64))
            .unwrap_or(0.0);

        let lean_verified: i64 = if cert
            .and_then(|c| c.get("verified").and_then(Value::as_bool))
            .unwrap_or(false)
        {
            1
        } else {
            0
        };
        let certificate_id = truncate_chars(
            cert.and_then(|c| c.get("certificate_id").and_then(Value::as_str))
                .unwrap_or(""),
            64,
        );
        let report_sha256 = truncate_chars(
            cert.and_then(|c| c.get("report_sha256").and_then(Value::as_str))
                .unwrap_or(""),
            128,
        );

        let safe_event = truncate_chars(
            if event_type.trim().is_empty() {
                "snapshot"
            } else {
                event_type.trim()
            },
            48,
        );
        let safe_note = truncate_chars(summary_note.trim(), 240);
        let now_iso = utc_now_iso();
        let blob = serde_json::to_string(&compact).ok()?;

        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut conn = self.connect().ok()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .ok()?;

        // Legacy pre-v1.2.9 backfill: if an existing saved_estimates row has zero recorded
        // revisions yet and is being edited/updated, snapshot the prior baseline as Rev #1 first.
        let existing_rev_count: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM estimate_revisions WHERE estimate_id = ?1",
                params![estimate_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if existing_rev_count == 0 && safe_event != "initial_estimate" {
            struct PriorEstimateRow {
                created_at_utc: String,
                active_tier: String,
                display_currency: String,
                grand_total_usd: f64,
                low_total_usd: f64,
                high_total_usd: f64,
                overrides_applied: i64,
                lean_verified: i64,
                certificate_id: String,
                report_sha256: String,
                payload_json: String,
            }
            let prior_row: Option<PriorEstimateRow> = tx
                .query_row(
                    "SELECT created_at_utc, active_tier, display_currency, grand_total_usd, \
                        low_total_usd, high_total_usd, overrides_applied, lean_verified, \
                        certificate_id, report_sha256, payload_json \
                     FROM saved_estimates WHERE estimate_id = ?1",
                    params![estimate_id],
                    |r| {
                        Ok(PriorEstimateRow {
                            created_at_utc: r.get(0)?,
                            active_tier: r.get(1)?,
                            display_currency: r.get(2)?,
                            grand_total_usd: r.get(3)?,
                            low_total_usd: r.get(4)?,
                            high_total_usd: r.get(5)?,
                            overrides_applied: r.get(6)?,
                            lean_verified: r.get(7)?,
                            certificate_id: r.get(8)?,
                            report_sha256: r.get(9)?,
                            payload_json: r.get(10)?,
                        })
                    },
                )
                .optional()
                .ok()
                .flatten();

            if let Some(p) = prior_row {
                let _ = tx.execute(
                    "INSERT INTO estimate_revisions (\
                        estimate_id, revision_number, created_at_utc, event_type, summary_note, \
                        active_tier, display_currency, grand_total_usd, low_total_usd, high_total_usd, \
                        overrides_applied, lean_verified, certificate_id, report_sha256, payload_json\
                     ) VALUES (?1, 1, ?2, 'initial_estimate', 'Baseline saved prior to edit', \
                        ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                    params![
                        estimate_id,
                        p.created_at_utc,
                        p.active_tier,
                        p.display_currency,
                        p.grand_total_usd,
                        p.low_total_usd,
                        p.high_total_usd,
                        p.overrides_applied,
                        p.lean_verified,
                        p.certificate_id,
                        p.report_sha256,
                        p.payload_json
                    ],
                );
            }
        }

        tx.execute(
            "INSERT INTO saved_estimates (\
                estimate_id, created_at_utc, updated_at_utc, property_location, country_code, \
                plan_filename, conditioned_sqft, active_tier, display_currency, \
                grand_total_usd, low_total_usd, high_total_usd, lean_verified, \
                certificate_id, report_sha256, overrides_applied, live_priced_count, \
                total_line_count, payload_json\
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19) \
             ON CONFLICT(estimate_id) DO UPDATE SET \
                updated_at_utc = excluded.updated_at_utc, \
                property_location = excluded.property_location, \
                country_code = excluded.country_code, \
                plan_filename = excluded.plan_filename, \
                conditioned_sqft = excluded.conditioned_sqft, \
                active_tier = excluded.active_tier, \
                display_currency = excluded.display_currency, \
                grand_total_usd = excluded.grand_total_usd, \
                low_total_usd = excluded.low_total_usd, \
                high_total_usd = excluded.high_total_usd, \
                lean_verified = excluded.lean_verified, \
                certificate_id = excluded.certificate_id, \
                report_sha256 = excluded.report_sha256, \
                overrides_applied = excluded.overrides_applied, \
                live_priced_count = excluded.live_priced_count, \
                total_line_count = excluded.total_line_count, \
                payload_json = excluded.payload_json",
            params![
                estimate_id,
                now_iso,
                now_iso,
                property_location,
                country_code,
                plan_filename,
                conditioned_sqft,
                tier_key,
                display_currency,
                grand_total_usd,
                low_total_usd,
                high_total_usd,
                lean_verified,
                certificate_id,
                report_sha256,
                overrides_applied,
                live_count,
                total_lines,
                blob
            ],
        )
        .ok()?;

        let prev_rev: Option<i64> = tx
            .query_row(
                "SELECT MAX(revision_number) FROM estimate_revisions WHERE estimate_id = ?1",
                params![estimate_id],
                |r| r.get::<_, Option<i64>>(0),
            )
            .ok()
            .flatten();
        let next_rev: i64 = prev_rev.unwrap_or(0) + 1;

        tx.execute(
            "INSERT INTO estimate_revisions (\
                estimate_id, revision_number, created_at_utc, event_type, summary_note, \
                active_tier, display_currency, grand_total_usd, low_total_usd, high_total_usd, \
                overrides_applied, lean_verified, certificate_id, report_sha256, payload_json\
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                estimate_id,
                next_rev,
                now_iso,
                safe_event,
                safe_note,
                tier_key,
                display_currency,
                grand_total_usd,
                low_total_usd,
                high_total_usd,
                overrides_applied,
                lean_verified,
                certificate_id,
                report_sha256,
                blob
            ],
        )
        .ok()?;

        // Bounded revision retention per estimate (always keep Rev #1 baseline + newest N-1).
        if next_rev > MAX_REVISIONS_PER_ESTIMATE {
            let min_keep_recent = next_rev - (MAX_REVISIONS_PER_ESTIMATE - 2);
            let _ = tx.execute(
                "DELETE FROM estimate_revisions \
                 WHERE estimate_id = ?1 AND revision_number > 1 AND revision_number < ?2",
                params![estimate_id, min_keep_recent],
            );
        }

        tx.commit().ok()?;
        Some(next_rev)
    }

    pub fn update_estimate_recalculation(
        &self,
        estimate_id: &str,
        recalc_payload: &Value,
        building_summary: &Value,
        location: &Value,
    ) -> bool {
        if !is_valid_estimate_id(estimate_id) {
            return false;
        }
        let mut merged = if let Some(Value::Object(mut existing_map)) = self.get_estimate(estimate_id)
        {
            for key in [
                "tiers",
                "materials",
                "labor",
                "totals",
                "lean_validation",
                "report_certificate",
                "benchmark_comparison",
            ] {
                if let Some(v) = recalc_payload.get(key) {
                    existing_map.insert(key.to_string(), v.clone());
                }
            }
            Value::Object(existing_map)
        } else {
            serde_json::json!({
                "estimate_id": estimate_id,
                "building_summary": building_summary,
                "location": location,
                "diagram": {"filename": "recalculated-estimate"},
                "tiers": recalc_payload.get("tiers").cloned().unwrap_or_else(|| serde_json::json!({})),
                "materials": recalc_payload.get("materials").cloned().unwrap_or_else(|| serde_json::json!([])),
                "labor": recalc_payload.get("labor").cloned().unwrap_or_else(|| serde_json::json!([])),
                "totals": recalc_payload.get("totals").cloned().unwrap_or_else(|| serde_json::json!({})),
                "lean_validation": recalc_payload.get("lean_validation").cloned().unwrap_or_else(|| serde_json::json!({})),
                "report_certificate": recalc_payload.get("report_certificate").cloned().unwrap_or_else(|| serde_json::json!({})),
                "benchmark_comparison": recalc_payload.get("benchmark_comparison").cloned().unwrap_or(Value::Null),
            })
        };

        let active_tier = recalc_payload
            .get("active_tier")
            .and_then(Value::as_str)
            .unwrap_or("medium");
        let overrides_applied = recalc_payload
            .get("overrides_applied")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if let Some(obj) = merged.as_object_mut() {
            obj.entry("estimate_id")
                .or_insert_with(|| Value::String(estimate_id.to_string()));
        }
        let note = if overrides_applied > 0 {
            format!(
                "Applied {} price/qty {} ({} tier)",
                overrides_applied,
                if overrides_applied == 1 { "edit" } else { "edits" },
                active_tier.to_ascii_uppercase()
            )
        } else {
            format!(
                "Lean 4 re-verification & save ({} tier)",
                active_tier.to_ascii_uppercase()
            )
        };
        let event_type = if overrides_applied > 0 {
            "price_edit"
        } else {
            "reverified"
        };
        self.save_estimate_with_revision(&merged, active_tier, overrides_applied, event_type, &note)
            .is_some()
    }

    /// Persist a scope toggle (`renovation_mode`) or conversational edit (`chat_edit`) into
    /// `saved_estimates` + `estimate_revisions`, returning `(new_revision_number, previous_revision_number)`.
    #[allow(clippy::too_many_arguments)]
    pub fn update_estimate_from_change(
        &self,
        estimate_id: &str,
        change_payload: &Value,
        building_summary: &Value,
        location: &Value,
        active_tier: &str,
        event_type: &str,
        summary_note: &str,
    ) -> Option<(i64, Option<i64>)> {
        if !is_valid_estimate_id(estimate_id) {
            return None;
        }
        let prev_rev = self
            .list_estimate_revisions(estimate_id, 1)
            .first()
            .map(|r| r.revision_number);

        let mut merged = if let Some(Value::Object(mut existing_map)) = self.get_estimate(estimate_id)
        {
            existing_map.insert("building_summary".to_string(), building_summary.clone());
            existing_map.insert("location".to_string(), location.clone());
            for key in [
                "tiers",
                "materials",
                "labor",
                "totals",
                "lean_validation",
                "report_certificate",
                "benchmark_comparison",
                "build_spec_applied",
            ] {
                if let Some(v) = change_payload.get(key) {
                    if !v.is_null() {
                        existing_map.insert(key.to_string(), v.clone());
                    }
                }
            }
            Value::Object(existing_map)
        } else {
            serde_json::json!({
                "estimate_id": estimate_id,
                "building_summary": building_summary,
                "location": location,
                "diagram": {"filename": "updated-estimate"},
                "build_spec_applied": change_payload.get("build_spec_applied").cloned().unwrap_or(Value::Null),
                "tiers": change_payload.get("tiers").cloned().unwrap_or_else(|| serde_json::json!({})),
                "materials": change_payload.get("materials").cloned().unwrap_or_else(|| serde_json::json!([])),
                "labor": change_payload.get("labor").cloned().unwrap_or_else(|| serde_json::json!([])),
                "totals": change_payload.get("totals").cloned().unwrap_or_else(|| serde_json::json!({})),
                "lean_validation": change_payload.get("lean_validation").cloned().unwrap_or_else(|| serde_json::json!({})),
                "report_certificate": change_payload.get("report_certificate").cloned().unwrap_or_else(|| serde_json::json!({})),
                "benchmark_comparison": change_payload.get("benchmark_comparison").cloned().unwrap_or(Value::Null),
            })
        };

        if let Some(obj) = merged.as_object_mut() {
            obj.entry("estimate_id")
                .or_insert_with(|| Value::String(estimate_id.to_string()));
        }

        let new_rev = self.save_estimate_with_revision(
            &merged,
            active_tier,
            1,
            event_type,
            summary_note,
        )?;
        let effective_prev = prev_rev.or_else(|| if new_rev > 1 { Some(new_rev - 1) } else { None });
        Some((new_rev, effective_prev))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn append_chat_message(
        &self,
        estimate_id: &str,
        role: &str,
        text: &str,
        changes_applied: &[String],
        before_grand_total_usd: Option<f64>,
        after_grand_total_usd: Option<f64>,
        revision_number: Option<i64>,
        previous_revision_number: Option<i64>,
        engine_used: &str,
    ) -> Option<EstimateChatMessage> {
        if !is_valid_estimate_id(estimate_id) {
            return None;
        }
        let safe_role = if role == "user" { "user" } else { "assistant" };
        let safe_text = truncate_chars(text.trim(), 4000);
        let safe_engine = truncate_chars(engine_used.trim(), 48);
        let changes_json = serde_json::to_string(changes_applied).unwrap_or_else(|_| "[]".to_string());
        let now_iso = utc_now_iso();

        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let conn = self.connect().ok()?;
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM saved_estimates WHERE estimate_id = ?1",
                params![estimate_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if exists == 0 {
            return None;
        }
        conn.execute(
            "INSERT INTO estimate_chat_messages (\
                estimate_id, created_at_utc, role, message_text, changes_json, \
                before_total_usd, after_total_usd, revision_number, previous_rev_num, engine_used\
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                estimate_id,
                now_iso,
                safe_role,
                safe_text,
                changes_json,
                before_grand_total_usd,
                after_grand_total_usd,
                revision_number,
                previous_revision_number,
                safe_engine
            ],
        )
        .ok()?;
        let msg_id = conn.last_insert_rowid();
        Some(EstimateChatMessage {
            message_id: msg_id,
            estimate_id: estimate_id.to_string(),
            created_at_utc: now_iso,
            role: safe_role.to_string(),
            text: safe_text,
            changes_applied: changes_applied.to_vec(),
            before_grand_total_usd,
            after_grand_total_usd,
            revision_number,
            previous_revision_number,
            engine_used: safe_engine,
        })
    }

    pub fn list_chat_messages(&self, estimate_id: &str, limit: usize) -> Vec<EstimateChatMessage> {
        if !is_valid_estimate_id(estimate_id) {
            return Vec::new();
        }
        let safe_limit = limit.clamp(1, 200) as i64;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(conn) = self.connect() else {
            return Vec::new();
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT message_id, estimate_id, created_at_utc, role, message_text, changes_json, \
                before_total_usd, after_total_usd, revision_number, previous_rev_num, engine_used \
             FROM estimate_chat_messages \
             WHERE estimate_id = ?1 \
             ORDER BY message_id DESC LIMIT ?2",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![estimate_id, safe_limit], |r| {
            let changes_raw: String = r.get(5)?;
            let changes_applied: Vec<String> =
                serde_json::from_str(&changes_raw).unwrap_or_default();
            Ok(EstimateChatMessage {
                message_id: r.get(0)?,
                estimate_id: r.get(1)?,
                created_at_utc: r.get(2)?,
                role: r.get(3)?,
                text: r.get(4)?,
                changes_applied,
                before_grand_total_usd: r.get(6)?,
                after_grand_total_usd: r.get(7)?,
                revision_number: r.get(8)?,
                previous_revision_number: r.get(9)?,
                engine_used: r.get(10)?,
            })
        }) else {
            return Vec::new();
        };
        let mut msgs: Vec<EstimateChatMessage> = rows.flatten().collect();
        msgs.reverse();
        msgs
    }

    pub fn clear_chat_messages(&self, estimate_id: &str) -> usize {
        if !is_valid_estimate_id(estimate_id) {
            return 0;
        }
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(conn) = self.connect() else {
            return 0;
        };
        conn.execute(
            "DELETE FROM estimate_chat_messages WHERE estimate_id = ?1",
            params![estimate_id],
        )
        .unwrap_or(0)
    }

    pub fn list_estimates(&self, limit: usize) -> Vec<SavedEstimateSummary> {
        let safe_limit = limit.clamp(1, 100) as i64;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(conn) = self.connect() else {
            return Vec::new();
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT e.estimate_id, e.created_at_utc, e.updated_at_utc, e.property_location, \
                e.country_code, e.plan_filename, e.conditioned_sqft, e.active_tier, e.display_currency, \
                e.grand_total_usd, e.low_total_usd, e.high_total_usd, e.lean_verified, \
                e.certificate_id, e.overrides_applied, e.live_priced_count, e.total_line_count, \
                (SELECT COUNT(*) FROM estimate_revisions r WHERE r.estimate_id = e.estimate_id) \
             FROM saved_estimates e \
             ORDER BY e.updated_at_utc DESC LIMIT ?1",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![safe_limit], |r| {
            Ok(SavedEstimateSummary {
                estimate_id: r.get(0)?,
                created_at_utc: r.get(1)?,
                updated_at_utc: r.get(2)?,
                property_location: r.get(3)?,
                country_code: r.get(4)?,
                plan_filename: r.get(5)?,
                conditioned_sqft: r.get(6)?,
                active_tier: r.get(7)?,
                display_currency: r.get(8)?,
                grand_total_usd: r.get(9)?,
                low_total_usd: r.get(10)?,
                high_total_usd: r.get(11)?,
                lean_verified: r.get::<_, i64>(12)? != 0,
                certificate_id: r.get(13)?,
                overrides_applied: r.get(14)?,
                live_priced_count: r.get(15)?,
                total_line_count: r.get(16)?,
                revision_count: r.get(17)?,
            })
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    pub fn list_estimate_revisions(
        &self,
        estimate_id: &str,
        limit: usize,
    ) -> Vec<EstimateRevisionSummary> {
        if !is_valid_estimate_id(estimate_id) {
            return Vec::new();
        }
        let safe_limit = limit.clamp(1, 200) as i64;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(conn) = self.connect() else {
            return Vec::new();
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT r.revision_id, r.estimate_id, r.revision_number, r.created_at_utc, \
                r.event_type, r.summary_note, r.active_tier, r.display_currency, \
                r.grand_total_usd, r.low_total_usd, r.high_total_usd, r.overrides_applied, \
                r.lean_verified, r.certificate_id, r.report_sha256, \
                COALESCE(e.property_location, ''), COALESCE(e.plan_filename, '') \
             FROM estimate_revisions r \
             LEFT JOIN saved_estimates e ON e.estimate_id = r.estimate_id \
             WHERE r.estimate_id = ?1 \
             ORDER BY r.revision_number DESC LIMIT ?2",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![estimate_id, safe_limit], |r| {
            Ok(EstimateRevisionSummary {
                revision_id: r.get(0)?,
                estimate_id: r.get(1)?,
                revision_number: r.get(2)?,
                created_at_utc: r.get(3)?,
                event_type: r.get(4)?,
                summary_note: r.get(5)?,
                active_tier: r.get(6)?,
                display_currency: r.get(7)?,
                grand_total_usd: r.get(8)?,
                low_total_usd: r.get(9)?,
                high_total_usd: r.get(10)?,
                overrides_applied: r.get(11)?,
                lean_verified: r.get::<_, i64>(12)? != 0,
                certificate_id: r.get(13)?,
                report_sha256: r.get(14)?,
                property_location: r.get(15)?,
                plan_filename: r.get(16)?,
            })
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    pub fn list_all_revisions(&self, limit: usize) -> Vec<EstimateRevisionSummary> {
        let safe_limit = limit.clamp(1, 200) as i64;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(conn) = self.connect() else {
            return Vec::new();
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT r.revision_id, r.estimate_id, r.revision_number, r.created_at_utc, \
                r.event_type, r.summary_note, r.active_tier, r.display_currency, \
                r.grand_total_usd, r.low_total_usd, r.high_total_usd, r.overrides_applied, \
                r.lean_verified, r.certificate_id, r.report_sha256, \
                COALESCE(e.property_location, ''), COALESCE(e.plan_filename, '') \
             FROM estimate_revisions r \
             INNER JOIN saved_estimates e ON e.estimate_id = r.estimate_id \
             ORDER BY r.revision_id DESC LIMIT ?1",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![safe_limit], |r| {
            Ok(EstimateRevisionSummary {
                revision_id: r.get(0)?,
                estimate_id: r.get(1)?,
                revision_number: r.get(2)?,
                created_at_utc: r.get(3)?,
                event_type: r.get(4)?,
                summary_note: r.get(5)?,
                active_tier: r.get(6)?,
                display_currency: r.get(7)?,
                grand_total_usd: r.get(8)?,
                low_total_usd: r.get(9)?,
                high_total_usd: r.get(10)?,
                overrides_applied: r.get(11)?,
                lean_verified: r.get::<_, i64>(12)? != 0,
                certificate_id: r.get(13)?,
                report_sha256: r.get(14)?,
                property_location: r.get(15)?,
                plan_filename: r.get(16)?,
            })
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    pub fn get_estimate_revision(&self, estimate_id: &str, revision_number: i64) -> Option<Value> {
        if !is_valid_estimate_id(estimate_id) || revision_number < 1 {
            return None;
        }
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let conn = self.connect().ok()?;
        let raw: String = conn
            .query_row(
                "SELECT payload_json FROM estimate_revisions WHERE estimate_id = ?1 AND revision_number = ?2",
                params![estimate_id, revision_number],
                |row| row.get(0),
            )
            .optional()
            .ok()??;
        let parsed: Value = serde_json::from_str(&raw).ok()?;
        if parsed.is_object() {
            Some(parsed)
        } else {
            None
        }
    }

    pub fn restore_estimate_revision(
        &self,
        estimate_id: &str,
        revision_number: i64,
    ) -> Option<(i64, Value)> {
        if !is_valid_estimate_id(estimate_id) || revision_number < 1 {
            return None;
        }
        let (active_tier, overrides_applied, payload) = {
            let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
            let conn = self.connect().ok()?;
            let (tier, ov, raw): (String, i64, String) = conn
                .query_row(
                    "SELECT active_tier, overrides_applied, payload_json \
                     FROM estimate_revisions WHERE estimate_id = ?1 AND revision_number = ?2",
                    params![estimate_id, revision_number],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .ok()??;
            let parsed: Value = serde_json::from_str(&raw).ok()?;
            if !parsed.is_object() {
                return None;
            }
            (tier, ov, parsed)
        };

        let note = format!("Restored from Rev #{revision_number}");
        let new_rev = self.save_estimate_with_revision(
            &payload,
            &active_tier,
            overrides_applied,
            "restored_revision",
            &note,
        )?;
        Some((new_rev, payload))
    }

    pub fn get_estimate(&self, estimate_id: &str) -> Option<Value> {
        if !is_valid_estimate_id(estimate_id) {
            return None;
        }
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let conn = self.connect().ok()?;
        let blob: Option<String> = conn
            .query_row(
                "SELECT payload_json FROM saved_estimates WHERE estimate_id = ?1",
                params![estimate_id],
                |row| row.get(0),
            )
            .optional()
            .ok()??;
        let parsed: Value = serde_json::from_str(&blob?).ok()?;
        if parsed.is_object() {
            Some(parsed)
        } else {
            None
        }
    }

    pub fn delete_estimate(&self, estimate_id: &str) -> bool {
        self.delete_estimate_with_counts(estimate_id).is_some()
    }

    /// Delete a saved estimate and all of its cascaded revision snapshots from SQLite.
    /// Returns `Some(deleted_revisions_count)` if the estimate existed and was deleted.
    pub fn delete_estimate_with_counts(&self, estimate_id: &str) -> Option<usize> {
        if !is_valid_estimate_id(estimate_id) {
            return None;
        }
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut conn = self.connect().ok()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .ok()?;
        let rev_count: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM estimate_revisions WHERE estimate_id = ?1",
                params![estimate_id],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let deleted = tx
            .execute(
                "DELETE FROM saved_estimates WHERE estimate_id = ?1",
                params![estimate_id],
            )
            .ok()?;
        if deleted == 0 {
            return None;
        }
        let _ = tx.execute(
            "DELETE FROM estimate_revisions WHERE estimate_id = ?1",
            params![estimate_id],
        );
        let _ = tx.execute(
            "DELETE FROM estimate_chat_messages WHERE estimate_id = ?1",
            params![estimate_id],
        );
        tx.commit().ok()?;
        Some(rev_count.max(0) as usize)
    }

    /// Permanently delete all saved estimates and their revision snapshots from SQLite.
    /// Returns `(deleted_estimates_count, deleted_revisions_count)`.
    pub fn delete_all_estimates(&self) -> (usize, usize) {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(mut conn) = self.connect() else {
            return (0, 0);
        };
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        else {
            return (0, 0);
        };
        let rev_count: i64 = tx
            .query_row("SELECT COUNT(*) FROM estimate_revisions", [], |r| r.get(0))
            .unwrap_or(0);
        let deleted_estimates = tx.execute("DELETE FROM saved_estimates", []).unwrap_or(0);
        let deleted_orphans = tx.execute("DELETE FROM estimate_revisions", []).unwrap_or(0);
        let _ = tx.execute("DELETE FROM estimate_chat_messages", []);
        if tx.commit().is_err() {
            return (0, 0);
        }
        let total_revs = (rev_count.max(0) as usize).max(deleted_orphans);
        (deleted_estimates, total_revs)
    }

    pub fn update_estimate_agreements(
        &self,
        estimate_id: &str,
        agreed_materials: &[String],
        agreed_labor: &[String],
    ) -> bool {
        if !is_valid_estimate_id(estimate_id) {
            return false;
        }
        let clean_mats: Vec<String> = agreed_materials
            .iter()
            .map(|x| truncate_chars(x.trim(), 40))
            .filter(|x| !x.is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let clean_labs: Vec<String> = agreed_labor
            .iter()
            .map(|x| truncate_chars(x.trim(), 40))
            .filter(|x| !x.is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();

        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(mut conn) = self.connect() else {
            return false;
        };
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        else {
            return false;
        };

        let blob_opt: Option<String> = match tx
            .query_row(
                "SELECT payload_json FROM saved_estimates WHERE estimate_id = ?1",
                params![estimate_id],
                |row| row.get(0),
            )
            .optional()
        {
            Ok(v) => v,
            Err(_) => return false,
        };
        let Some(raw_blob) = blob_opt else {
            return false;
        };
        let Ok(mut existing) = serde_json::from_str::<Value>(&raw_blob) else {
            return false;
        };
        let Some(obj) = existing.as_object_mut() else {
            return false;
        };

        let now_iso = utc_now_iso();
        obj.insert(
            "developer_agreements".to_string(),
            serde_json::json!({
                "materials": clean_mats,
                "labor": clean_labs,
                "updated_at_utc": now_iso,
            }),
        );

        let Ok(updated_blob) = serde_json::to_string(&existing) else {
            return false;
        };
        let updated_rows = match tx.execute(
            "UPDATE saved_estimates SET updated_at_utc = ?1, payload_json = ?2 WHERE estimate_id = ?3",
            params![now_iso, updated_blob, estimate_id],
        ) {
            Ok(cnt) => cnt,
            Err(_) => return false,
        };
        if tx.commit().is_err() {
            return false;
        }
        updated_rows > 0
    }

    pub fn get_status(&self) -> PersistenceStatusResponse {
        let (est_cnt, rev_cnt, macro_cnt, ret_cnt, geo_cnt) = {
            let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
            if let Ok(conn) = self.connect() {
                let est = conn
                    .query_row("SELECT COUNT(*) FROM saved_estimates", [], |r| r.get(0))
                    .unwrap_or(0);
                let rev = conn
                    .query_row("SELECT COUNT(*) FROM estimate_revisions", [], |r| r.get(0))
                    .unwrap_or(0);
                let mac = conn
                    .query_row("SELECT COUNT(*) FROM bls_fred_series_cache", [], |r| {
                        r.get(0)
                    })
                    .unwrap_or(0);
                let ret = conn
                    .query_row("SELECT COUNT(*) FROM retailer_quote_cache", [], |r| {
                        r.get(0)
                    })
                    .unwrap_or(0);
                let geo = conn
                    .query_row("SELECT COUNT(*) FROM geocode_cache", [], |r| r.get(0))
                    .unwrap_or(0);
                (est, rev, mac, ret, geo)
            } else {
                (0, 0, 0, 0, 0)
            }
        };
        let size_bytes = fs::metadata(&self.db_path).map(|m| m.len()).unwrap_or(0);
        PersistenceStatusResponse {
            enabled: true,
            db_path: self.db_path.to_string_lossy().to_string(),
            db_size_bytes: size_bytes,
            saved_estimates_count: est_cnt,
            saved_revisions_count: rev_cnt,
            cached_macro_series_count: macro_cnt,
            cached_retailer_queries_count: ret_cnt,
            cached_geocodes_count: geo_cnt,
        }
    }
}

static STORE_CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<BuilderCostStore>>>> = OnceLock::new();

pub fn get_store(settings: &Settings) -> anyhow::Result<Arc<BuilderCostStore>> {
    let raw_path = settings.resolved_app_db_path();
    let key = fs::canonicalize(&raw_path).unwrap_or(raw_path.clone());
    let cache = STORE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = guard.get(&key) {
        return Ok(Arc::clone(existing));
    }
    let store = Arc::new(BuilderCostStore::new(&raw_path)?);
    guard.insert(key, Arc::clone(&store));
    Ok(store)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn temp_db_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("bc_test_{name}_{}.db", Uuid::new_v4()))
    }

    #[test]
    fn estimate_id_validation_rejects_sqli_and_accepts_safe_ids() {
        assert!(is_valid_estimate_id("est-2026_abc-123"));
        assert!(!is_valid_estimate_id(""));
        assert!(!is_valid_estimate_id("bad;DROP TABLE saved_estimates"));
        assert!(!is_valid_estimate_id("../etc/passwd"));
        assert!(!is_valid_estimate_id(&"a".repeat(81)));
    }

    #[test]
    fn sqlite_wal_crud_caches_and_agreements_roundtrip() {
        let db_path = temp_db_path("crud");
        let store = BuilderCostStore::new(&db_path).expect("create store");

        // Verify WAL mode and tables/indexes exist
        {
            let conn = store.connect().unwrap();
            let mode: String = conn
                .query_row("PRAGMA journal_mode;", [], |r| r.get(0))
                .unwrap();
            assert_eq!(mode.to_ascii_lowercase(), "wal");
            let fk: i64 = conn
                .query_row("PRAGMA foreign_keys;", [], |r| r.get(0))
                .unwrap();
            assert_eq!(fk, 1);

            let table_count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN \
                     ('bls_fred_series_cache','retailer_quote_cache','geocode_cache','saved_estimates','estimate_revisions')",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(table_count, 5);

            let idx_count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name IN \
                     ('idx_saved_estimates_updated','idx_retailer_quote_fetched','idx_estimate_revisions_est_num','idx_estimate_revisions_est_desc')",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(idx_count, 4);
        }

        // Macro series
        let mut macro_in = HashMap::new();
        macro_in.insert(
            "WPU133".to_string(),
            (365.4, "2026-02".to_string(), "bls_v2".to_string()),
        );
        assert_eq!(store.save_macro_series(&macro_in), 1);
        let macro_out = store.get_macro_series(&["WPU133".to_string()], BLS_FRESH_TTL_SECONDS);
        assert_eq!(macro_out.get("WPU133").map(|v| v.0), Some(365.4));

        // Retailer snippets
        let mut snip = HashMap::new();
        snip.insert("title".to_string(), "2x4 Stud".to_string());
        snip.insert("price".to_string(), "$4.25".to_string());
        store.save_retailer_snippets("k1", "2x4 stud", "US", &[snip]);
        let ret = store
            .get_retailer_snippets("k1", RETAILER_FRESH_TTL_SECONDS)
            .expect("snippets");
        assert_eq!(ret.len(), 1);
        assert_eq!(ret[0]["title"], "2x4 Stud");

        // Geocode cache
        store.save_geocode(
            "Austin, TX",
            &serde_json::json!({"country_code": "US", "latitude": 30.26}),
        );
        let geo = store
            .get_geocode("  austin, tx ", GEOCODE_TTL_SECONDS)
            .expect("geocode");
        assert_eq!(geo["country_code"], "US");

        // Estimate CRUD + compaction + agreements
        let oversized_url = format!("data:image/png;base64,{}", "A".repeat(1_700_000));
        let payload = serde_json::json!({
            "estimate_id": "est-001",
            "location": {
                "display_name": "Lanham, MD",
                "country_code": "US",
                "currency_code": "USD"
            },
            "diagram": {
                "filename": "plan.png",
                "preview_data_url": oversized_url,
                "annotated_preview_data_url": "data:image/png;base64,SMALL"
            },
            "building_summary": {
                "conditioned_sqft": 2400.0
            },
            "tiers": {
                "low": {"totals": {"grand_total_usd": 410000.0}},
                "medium": {
                    "totals": {"grand_total_usd": 495000.0},
                    "materials": [{"id": "mat-1", "pricing_source": "live_web"}],
                    "labor": [{"id": "lab-1", "pricing_source": "regional_baseline_fallback"}]
                },
                "high": {"totals": {"grand_total_usd": 590000.0}}
            },
            "report_certificate": {
                "verified": true,
                "certificate_id": "L4-AABBCCDDEEFF",
                "report_sha256": "deadbeef"
            }
        });
        assert!(store.save_estimate(&payload, "medium", 0));

        let listed = store.list_estimates(30);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].estimate_id, "est-001");
        assert!(listed[0].lean_verified);
        assert_eq!(listed[0].live_priced_count, 1);
        assert_eq!(listed[0].total_line_count, 2);

        let fetched = store.get_estimate("est-001").expect("saved estimate");
        assert_eq!(
            fetched["diagram"]["preview_data_url"],
            "data:image/png;base64,SMALL"
        );

        assert!(store.update_estimate_agreements(
            "est-001",
            &["mat-1".to_string(), "mat-1".to_string()],
            &["lab-1".to_string()],
        ));
        let after_agree = store.get_estimate("est-001").unwrap();
        assert_eq!(
            after_agree["developer_agreements"]["materials"],
            serde_json::json!(["mat-1"])
        );

        let status = store.get_status();
        assert_eq!(status.saved_estimates_count, 1);
        assert_eq!(status.saved_revisions_count, 1);
        assert_eq!(status.cached_macro_series_count, 1);
        assert_eq!(status.cached_retailer_queries_count, 1);
        assert_eq!(status.cached_geocodes_count, 1);

        assert!(store.delete_estimate("est-001"));
        assert!(store.get_estimate("est-001").is_none());
        assert_eq!(store.get_status().saved_revisions_count, 0);

        drop(store);
        let _ = fs::remove_file(&db_path);
        let _ = fs::remove_file(format!("{}-wal", db_path.display()));
        let _ = fs::remove_file(format!("{}-shm", db_path.display()));
    }

    #[test]
    fn sqlite_revision_history_backfill_restore_and_global_timeline_work() {
        let db_path = temp_db_path("revisions");
        let store = BuilderCostStore::new(&db_path).expect("create store");

        let base_payload = serde_json::json!({
            "estimate_id": "est-rev-1",
            "location": {"display_name": "Lanham, MD", "country_code": "US", "currency_code": "USD"},
            "diagram": {"filename": "house_v1.pdf"},
            "building_summary": {"conditioned_sqft": 2600.0},
            "tiers": {
                "low": {"totals": {"grand_total_usd": 510000.0}},
                "medium": {"totals": {"grand_total_usd": 600000.0}, "materials": [], "labor": []},
                "high": {"totals": {"grand_total_usd": 720000.0}}
            },
            "totals": {"grand_total_usd": 600000.0},
            "report_certificate": {"verified": true, "certificate_id": "L4-REV1", "report_sha256": "sha_rev1"}
        });
        assert!(store.save_estimate(&base_payload, "medium", 0));

        // Recalculation creates Rev #2
        let recalc_payload = serde_json::json!({
            "active_tier": "medium",
            "overrides_applied": 2,
            "tiers": {
                "low": {"totals": {"grand_total_usd": 525000.0}},
                "medium": {"totals": {"grand_total_usd": 617880.0}, "materials": [], "labor": []},
                "high": {"totals": {"grand_total_usd": 740000.0}}
            },
            "totals": {"grand_total_usd": 617880.0},
            "materials": [],
            "labor": [],
            "lean_validation": {"valid": true},
            "report_certificate": {"verified": true, "certificate_id": "L4-REV2", "report_sha256": "sha_rev2"}
        });
        assert!(store.update_estimate_recalculation(
            "est-rev-1",
            &recalc_payload,
            &base_payload["building_summary"],
            &base_payload["location"]
        ));

        let revs = store.list_estimate_revisions("est-rev-1", 50);
        assert_eq!(revs.len(), 2);
        assert_eq!(revs[0].revision_number, 2);
        assert_eq!(revs[0].event_type, "price_edit");
        assert_eq!(revs[0].overrides_applied, 2);
        assert!((revs[0].grand_total_usd - 617880.0).abs() < 0.01);
        assert_eq!(revs[1].revision_number, 1);
        assert_eq!(revs[1].event_type, "initial_estimate");
        assert!((revs[1].grand_total_usd - 600000.0).abs() < 0.01);

        // Non-destructive restore of Rev #1 -> restores $600,000 and records Rev #3!
        let (new_rev, restored_payload) = store
            .restore_estimate_revision("est-rev-1", 1)
            .expect("restore rev 1");
        assert_eq!(new_rev, 3);
        assert!((restored_payload["totals"]["grand_total_usd"].as_f64().unwrap() - 600000.0).abs() < 0.01);

        let after_restore = store.list_estimate_revisions("est-rev-1", 50);
        assert_eq!(after_restore.len(), 3);
        assert_eq!(after_restore[0].revision_number, 3);
        assert_eq!(after_restore[0].event_type, "restored_revision");
        assert_eq!(after_restore[0].summary_note, "Restored from Rev #1");

        // Second estimate appears in global SQLite history newest-first
        let second = serde_json::json!({
            "estimate_id": "est-rev-2",
            "location": {"display_name": "Austin, TX", "country_code": "US", "currency_code": "USD"},
            "diagram": {"filename": "duplex.png"},
            "building_summary": {"conditioned_sqft": 1800.0},
            "tiers": {
                "low": {"totals": {"grand_total_usd": 310000.0}},
                "medium": {"totals": {"grand_total_usd": 360000.0}, "materials": [], "labor": []},
                "high": {"totals": {"grand_total_usd": 420000.0}}
            },
            "totals": {"grand_total_usd": 360000.0},
            "report_certificate": {"verified": true, "certificate_id": "L4-DUP1", "report_sha256": "sha_dup1"}
        });
        assert!(store.save_estimate(&second, "medium", 0));

        let global_hist = store.list_all_revisions(50);
        assert_eq!(global_hist.len(), 4);
        assert_eq!(global_hist[0].estimate_id, "est-rev-2");
        assert_eq!(global_hist[0].plan_filename, "duplex.png");
        assert_eq!(global_hist[1].estimate_id, "est-rev-1");
        assert_eq!(global_hist[1].revision_number, 3);

        // Verify list_estimates exposes revision_count
        let listed = store.list_estimates(20);
        let e1 = listed.iter().find(|e| e.estimate_id == "est-rev-1").unwrap();
        assert_eq!(e1.revision_count, 3);

        // Cascade delete clears all revisions for est-rev-1 while keeping est-rev-2
        assert!(store.delete_estimate("est-rev-1"));
        assert!(store.list_estimate_revisions("est-rev-1", 50).is_empty());
        assert_eq!(store.list_all_revisions(50).len(), 1);
        assert_eq!(store.get_status().saved_revisions_count, 1);

        // Pre-v1.2.9 legacy backfill: simulate an older saved_estimates row with 0 revision rows
        {
            let conn = store.connect().unwrap();
            conn.execute(
                "DELETE FROM estimate_revisions WHERE estimate_id = 'est-rev-2'",
                [],
            )
            .unwrap();
        }
        assert!(store.list_estimate_revisions("est-rev-2", 50).is_empty());
        let legacy_recalc = serde_json::json!({
            "active_tier": "medium",
            "overrides_applied": 1,
            "tiers": {
                "low": {"totals": {"grand_total_usd": 315000.0}},
                "medium": {"totals": {"grand_total_usd": 368000.0}, "materials": [], "labor": []},
                "high": {"totals": {"grand_total_usd": 428000.0}}
            },
            "totals": {"grand_total_usd": 368000.0},
            "materials": [],
            "labor": [],
            "lean_validation": {"valid": true},
            "report_certificate": {"verified": true, "certificate_id": "L4-DUP2", "report_sha256": "sha_dup2"}
        });
        assert!(store.update_estimate_recalculation(
            "est-rev-2",
            &legacy_recalc,
            &second["building_summary"],
            &second["location"]
        ));
        let backfilled = store.list_estimate_revisions("est-rev-2", 50);
        assert_eq!(backfilled.len(), 2);
        assert_eq!(backfilled[0].revision_number, 2);
        assert_eq!(backfilled[0].event_type, "price_edit");
        assert_eq!(backfilled[1].revision_number, 1);
        assert_eq!(backfilled[1].summary_note, "Baseline saved prior to edit");
        assert!((backfilled[1].grand_total_usd - 360000.0).abs() < 0.01);

        // Save an additional estimate + geocode cache, then verify delete_estimate_with_counts & delete_all_estimates
        let third = serde_json::json!({
            "estimate_id": "est-rev-3",
            "location": {"display_name": "Denver, CO", "country_code": "US", "currency_code": "USD"},
            "diagram": {"filename": "cabin.png"},
            "building_summary": {"conditioned_sqft": 1400.0},
            "tiers": {
                "low": {"totals": {"grand_total_usd": 250000.0}},
                "medium": {"totals": {"grand_total_usd": 295000.0}, "materials": [], "labor": []},
                "high": {"totals": {"grand_total_usd": 350000.0}}
            },
            "totals": {"grand_total_usd": 295000.0},
            "report_certificate": {"verified": true, "certificate_id": "L4-CAB1", "report_sha256": "sha_cab1"}
        });
        assert!(store.save_estimate(&third, "medium", 0));
        store.save_geocode(
            "Denver, CO",
            &serde_json::json!({"country_code": "US", "latitude": 39.7392}),
        );

        // Single delete returns exact revision count and rejects missing/invalid IDs
        assert_eq!(store.delete_estimate_with_counts("est-rev-2"), Some(2));
        assert_eq!(store.delete_estimate_with_counts("est-rev-2"), None);
        assert_eq!(store.delete_estimate_with_counts("bad;drop"), None);
        assert_eq!(store.get_status().saved_estimates_count, 1);
        assert_eq!(store.get_status().saved_revisions_count, 1);

        // Bulk delete clears all remaining saved estimates & revisions while preserving caches
        assert_eq!(store.delete_all_estimates(), (1, 1));
        assert_eq!(store.delete_all_estimates(), (0, 0));
        let st_after = store.get_status();
        assert_eq!(st_after.saved_estimates_count, 0);
        assert_eq!(st_after.saved_revisions_count, 0);
        assert_eq!(st_after.cached_geocodes_count, 1);

        drop(store);
        let _ = fs::remove_file(&db_path);
        let _ = fs::remove_file(format!("{}-wal", db_path.display()));
        let _ = fs::remove_file(format!("{}-shm", db_path.display()));
    }

    #[test]
    fn concurrent_update_estimate_agreements_serializes_atomically() {
        let db_path = temp_db_path("agree_concurrent");
        let store = Arc::new(BuilderCostStore::new(&db_path).expect("create store"));
        let payload = serde_json::json!({
            "estimate_id": "est-concurrent-1",
            "location": {"display_name": "Austin, TX", "country_code": "US", "currency_code": "USD"},
            "diagram": {"filename": "plan.png"},
            "building_summary": {"conditioned_sqft": 2000.0},
            "tiers": {
                "low": {"totals": {"grand_total_usd": 300000.0}},
                "medium": {"totals": {"grand_total_usd": 350000.0}, "materials": [], "labor": []},
                "high": {"totals": {"grand_total_usd": 400000.0}}
            },
            "report_certificate": {"verified": true, "certificate_id": "L4-112233445566", "report_sha256": "abc"}
        });
        assert!(store.save_estimate(&payload, "medium", 0));

        let mut handles = Vec::new();
        for idx in 0..8 {
            let st = Arc::clone(&store);
            handles.push(std::thread::spawn(move || {
                st.update_estimate_agreements(
                    "est-concurrent-1",
                    &[format!("mat-{idx}")],
                    &[format!("lab-{idx}")],
                )
            }));
        }
        for h in handles {
            assert!(h.join().expect("thread join"));
        }
        let final_est = store.get_estimate("est-concurrent-1").expect("saved");
        assert!(final_est["developer_agreements"]["materials"].is_array());
        assert!(final_est["developer_agreements"]["labor"].is_array());
        assert!(!store.update_estimate_agreements(
            "non-existent-id",
            &["mat-1".to_string()],
            &[],
        ));

        drop(store);
        let _ = fs::remove_file(&db_path);
        let _ = fs::remove_file(format!("{}-wal", db_path.display()));
        let _ = fs::remove_file(format!("{}-shm", db_path.display()));
    }

    #[test]
    fn chat_messages_and_scope_change_revisions_persist_and_cascade_delete() {
        let db_path = temp_db_path("chat_scope_rev");
        let store = BuilderCostStore::new(&db_path).expect("create store");
        let payload = serde_json::json!({
            "estimate_id": "est-chat-1",
            "location": {"display_name": "Austin, TX", "country_code": "US", "currency_code": "USD"},
            "diagram": {"filename": "remodel_plan.pdf"},
            "building_summary": {"conditioned_sqft": 2100.0},
            "tiers": {
                "low": {"totals": {"grand_total_usd": 240000.0}},
                "medium": {"totals": {"grand_total_usd": 290000.0}, "materials": [], "labor": []},
                "high": {"totals": {"grand_total_usd": 350000.0}}
            },
            "totals": {"grand_total_usd": 290000.0},
            "report_certificate": {"verified": true, "certificate_id": "L4-CHAT-1", "report_sha256": "sha_c1"}
        });
        assert!(store.save_estimate(&payload, "medium", 0));

        let updated_change = serde_json::json!({
            "tiers": {
                "low": {"totals": {"grand_total_usd": 140000.0}},
                "medium": {"totals": {"grand_total_usd": 175000.0}, "materials": [], "labor": []},
                "high": {"totals": {"grand_total_usd": 215000.0}}
            },
            "totals": {"grand_total_usd": 175000.0},
            "materials": [],
            "labor": [],
            "lean_validation": {"valid": true},
            "report_certificate": {"verified": true, "certificate_id": "L4-CHAT-2", "report_sha256": "sha_c2"},
            "build_spec_applied": {"project_scope": "renovation", "existing_structures": ["foundation", "structural_frame"]}
        });
        let (new_rev, prev_rev) = store
            .update_estimate_from_change(
                "est-chat-1",
                &updated_change,
                &payload["building_summary"],
                &payload["location"],
                "medium",
                "renovation_mode",
                "Renovation Mode (2 in place)",
            )
            .expect("rev created");
        assert_eq!(new_rev, 2);
        assert_eq!(prev_rev, Some(1));

        let m1 = store
            .append_chat_message(
                "est-chat-1",
                "user",
                "Switch to renovation mode",
                &[],
                None,
                None,
                None,
                None,
                "user",
            )
            .expect("append user msg");
        assert_eq!(m1.role, "user");
        let m2 = store
            .append_chat_message(
                "est-chat-1",
                "assistant",
                "Applied Renovation Mode",
                &["Renovation Mode active".to_string()],
                Some(290000.0),
                Some(175000.0),
                Some(2),
                Some(1),
                "deterministic_engine",
            )
            .expect("append assistant msg");
        assert_eq!(m2.revision_number, Some(2));
        assert_eq!(m2.previous_revision_number, Some(1));

        let listed = store.list_chat_messages("est-chat-1", 50);
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].role, "user");
        assert_eq!(listed[1].role, "assistant");

        // Deleting the estimate cascades and wipes chat messages too
        assert_eq!(store.delete_estimate_with_counts("est-chat-1"), Some(2));
        assert!(store.list_chat_messages("est-chat-1", 50).is_empty());

        drop(store);
        let _ = fs::remove_file(&db_path);
        let _ = fs::remove_file(format!("{}-wal", db_path.display()));
        let _ = fs::remove_file(format!("{}-shm", db_path.display()));
    }
}
