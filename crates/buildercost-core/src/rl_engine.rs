//! Continuous Reinforcement Learning (RL) Engine backed by SQLite WAL (`rl_memory.db`).
//! Features:
//! 1. Contextual UCB1 Multi-Armed Bandit (`C = 0.65`) over 4 extraction strategies + replay lessons.
//! 2. Online TD(0) Pricing Value Function clamped `[0.45, 2.25]`.
//! 3. Verifiable Multi-Objective RLVR rewards (`extraction + pricing + lean`).
//! 4. Human-in-the-loop RLHF feedback & verified NDJSON trajectory export.
//!
//! Mirrors `backend/app/rl_engine.py` line-by-line.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use chrono::Utc;
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::config::{Settings, get_settings};
use crate::estimator::round_dp;
use crate::schemas::{
    RLFeedbackItem, RLFeedbackResponse, RLLearningStep, RLPolicyArmStatus, RLPricingCalibration,
    RLStatusResponse,
};

pub const UCB_EXPLORATION_C: f64 = 0.65;
pub const MIN_PRICE_MULT: f64 = 0.45;
pub const MAX_PRICE_MULT: f64 = 2.25;

pub struct ExtractionArmMeta {
    pub arm_id: &'static str,
    pub label: &'static str,
    pub guidance: &'static str,
}

pub const EXTRACTION_ARMS: &[ExtractionArmMeta] = &[
    ExtractionArmMeta {
        arm_id: "structured_takeoff_v1",
        label: "Structured CSI Takeoff",
        guidance: "Group components cleanly into canonical CSI divisions (foundation, framing, roofing, ceiling, exterior, windows_doors, plumbing, electrical, hvac, interior_finishes) with realistic residential quantities.",
    },
    ExtractionArmMeta {
        arm_id: "sheet_dimension_grounded_v2",
        label: "Dimension-Grounded Plan Reader",
        guidance: "Anchor footprint_sqft and conditioned_sqft strictly to printed wall dimensions and story count on the plan; derive roof, drywall, ceiling, and flooring quantities directly from that reconciled area.",
    },
    ExtractionArmMeta {
        arm_id: "mep_envelope_complete_v3",
        label: "Complete Envelope & MEP Coverage",
        guidance: "Ensure complete takeoff coverage across structural shell, thermal insulation, roof, doors/windows, plumbing fixtures, electrical panel/wiring, and HVAC tonnage without duplicating items across categories.",
    },
    ExtractionArmMeta {
        arm_id: "regional_spec_strict_v4",
        label: "Regional & Masonry/Spec Strict",
        guidance: "Match local construction assemblies precisely (cement/sandcrete blocks, 12m rebar rods, gravel/sand vs. timber framing; POP vs. suspended/drywall ceilings) and never mis-tag roofing or ceilings under exterior.",
    },
];

#[derive(Debug, Clone)]
pub struct SelectedExtractionPolicy {
    pub arm_id: String,
    pub arm_label: String,
    pub context_key: String,
    pub prompt_addendum: String,
    pub lessons_applied: Vec<String>,
    pub ucb_score: f64,
}

#[derive(Debug, Clone)]
pub struct CalibratedBaseline {
    pub adjusted_cents: i64,
    pub multiplier: f64,
    pub low_factor: Option<f64>,
    pub high_factor: Option<f64>,
    pub sample_count: i64,
    pub avg_td_error_pct: f64,
    pub source_scope: String,
}

#[derive(Debug, Clone)]
pub struct PricingObservation {
    pub category: String,
    pub unit: String,
    pub static_baseline_cents: i64,
    pub observed_unit_cents: i64,
    pub observed_low_cents: Option<i64>,
    pub observed_high_cents: Option<i64>,
    pub source: String,
}

pub fn normalize_unit_key(unit: &str) -> String {
    static NON_ALNUM_RE: OnceLock<Regex> = OnceLock::new();
    let re = NON_ALNUM_RE.get_or_init(|| Regex::new(r"[^a-z0-9]+").unwrap());
    let low = unit.trim().to_lowercase();
    let cleaned = re
        .replace_all(if low.is_empty() { "unit" } else { &low }, "_")
        .trim_matches('_')
        .to_string();
    match cleaned.as_str() {
        "sqft" | "sf" | "square_foot" | "square_feet" => "sq_ft".to_string(),
        "cuyd" | "cy" | "cubic_yard" => "cu_yd".to_string(),
        "ton" | "tons" => "tonne".to_string(),
        "rod" => "12m_rod".to_string(),
        "bag" => "50kg_bag".to_string(),
        "" => "unit".to_string(),
        other => other.to_string(),
    }
}

pub fn build_extraction_context_key(
    page_count: usize,
    structure_type: &str,
    country_code: &str,
) -> String {
    let scope = if page_count > 1 {
        "multipage_pdf"
    } else {
        "single_page"
    };
    let st = structure_type.to_lowercase();
    let cc = if country_code.is_empty() {
        "US".to_string()
    } else {
        country_code.to_uppercase()
    };
    let style = if matches!(st.as_str(), "cement_block_rc" | "clay_brick_rc")
        || matches!(cc.as_str(), "NG" | "GH" | "KE" | "ZA" | "IN" | "GB" | "AE")
    {
        "masonry_intl"
    } else {
        "wood_standard"
    };
    format!("{scope}:{style}")
}

fn now_utc_iso() -> String {
    Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub struct ContinuousRLEngine {
    pub db_path: std::path::PathBuf,
    lock: Mutex<()>,
}

impl ContinuousRLEngine {
    pub fn new(db_path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let eng = Self {
            db_path: db_path.as_ref().to_path_buf(),
            lock: Mutex::new(()),
        };
        eng.ensure_schema()?;
        Ok(eng)
    }

    fn connect(&self) -> rusqlite::Result<Connection> {
        if let Some(parent) = self.db_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(&self.db_path)?;
        conn.busy_timeout(std::time::Duration::from_secs(15))?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
        Ok(conn)
    }

    fn ensure_schema(&self) -> anyhow::Result<()> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let conn = self.connect()?;
        conn.execute_batch(
            "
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
            ",
        )?;
        Ok(())
    }

    pub fn select_extraction_policy(
        &self,
        page_count: usize,
        structure_type: &str,
        country_code: &str,
    ) -> SelectedExtractionPolicy {
        let context_key = build_extraction_context_key(page_count, structure_type, country_code);
        let now_utc = now_utc_iso();

        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut best_arm = EXTRACTION_ARMS[0].arm_id;
        let mut best_score = 1.5_f64;
        let mut lessons: Vec<String> = Vec::new();

        if let Ok(conn) = self.connect() {
            let mut stats: HashMap<String, (i64, f64)> = HashMap::new();
            if let Ok(mut stmt) = conn.prepare(
                "SELECT arm_id, pulls, avg_reward FROM extraction_bandit_arms WHERE context_key = ?1",
            ) {
                if let Ok(rows) = stmt.query_map(params![&context_key], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, f64>(2)?,
                    ))
                }) {
                    for row in rows.flatten() {
                        stats.insert(row.0, (row.1, row.2));
                    }
                }
            }

            for arm in EXTRACTION_ARMS {
                if !stats.contains_key(arm.arm_id) {
                    let _ = conn.execute(
                        "INSERT OR IGNORE INTO extraction_bandit_arms \
                         (context_key, arm_id, pulls, total_reward, avg_reward, last_updated_utc) \
                         VALUES (?1, ?2, 0, 0.0, 0.0, ?3)",
                        params![&context_key, arm.arm_id, &now_utc],
                    );
                    stats.insert(arm.arm_id.to_string(), (0, 0.0));
                }
            }

            let total_pulls: i64 = stats.values().map(|(p, _)| *p).sum();
            best_score = -1e9;
            for (idx, arm) in EXTRACTION_ARMS.iter().enumerate() {
                let (pulls, avg_r) = stats.get(arm.arm_id).copied().unwrap_or((0, 0.0));
                let score = if pulls == 0 {
                    1.5 + 0.01 * (idx as f64)
                } else {
                    let bonus = UCB_EXPLORATION_C * (((total_pulls as f64) + 1.0).ln() / (pulls as f64)).sqrt();
                    avg_r + bonus
                };
                if score > best_score {
                    best_score = score;
                    best_arm = arm.arm_id;
                }
            }

            if let Ok(mut stmt) = conn.prepare(
                "SELECT lesson_text FROM extraction_lessons \
                 WHERE context_key IN (?1, 'global') \
                 ORDER BY priority DESC, id DESC LIMIT 2",
            ) {
                if let Ok(rows) = stmt.query_map(params![&context_key], |r| r.get::<_, String>(0)) {
                    for txt in rows.flatten() {
                        let t = txt.trim().to_string();
                        if !t.is_empty() {
                            lessons.push(t);
                        }
                    }
                }
            }
        }

        let arm_meta = EXTRACTION_ARMS
            .iter()
            .find(|a| a.arm_id == best_arm)
            .unwrap_or(&EXTRACTION_ARMS[0]);
        let mut parts = vec![format!(
            "RL Extraction Policy [{}]: {}",
            arm_meta.label, arm_meta.guidance
        )];
        if !lessons.is_empty() {
            parts.push(format!(
                "Learned Corrections from Prior Runs: {}",
                lessons.join(" | ")
            ));
        }

        SelectedExtractionPolicy {
            arm_id: arm_meta.arm_id.to_string(),
            arm_label: arm_meta.label.to_string(),
            context_key,
            prompt_addendum: parts.join("\n"),
            lessons_applied: lessons,
            ucb_score: round_dp(best_score, 4),
        }
    }

    pub fn get_calibrated_unit_baseline(
        &self,
        country_code: &str,
        category: &str,
        unit: &str,
        static_baseline_cents: i64,
    ) -> Option<CalibratedBaseline> {
        let cc = if country_code.is_empty() {
            "US".to_string()
        } else {
            country_code.to_uppercase()
        };
        let cat = category.trim().to_lowercase();
        let uk = normalize_unit_key(unit);

        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let conn = self.connect().ok()?;

        type PolicyRow = (String, f64, Option<f64>, Option<f64>, i64, f64);
        let query_row = |scope: &str| -> Option<PolicyRow> {
            conn.query_row(
                "SELECT country_code, learned_multiplier, learned_low_ratio, learned_high_ratio, \
                        sample_count, ema_abs_td_error_pct \
                 FROM pricing_policy WHERE country_code = ?1 AND category = ?2 AND unit_key = ?3",
                params![scope, &cat, &uk],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()
            .ok()?
        };

        let row = query_row(&cc).or_else(|| {
            if cc != "GLOBAL" {
                query_row("GLOBAL")
            } else {
                None
            }
        })?;

        if row.4 < 1 {
            return None;
        }
        let mult = row.1.clamp(MIN_PRICE_MULT, MAX_PRICE_MULT);
        let adj_cents = ((static_baseline_cents as f64) * mult).round().max(1.0) as i64;
        Some(CalibratedBaseline {
            adjusted_cents: adj_cents,
            multiplier: round_dp(mult, 4),
            low_factor: row.2.map(|v| round_dp(v, 4)),
            high_factor: row.3.map(|v| round_dp(v, 4)),
            sample_count: row.4,
            avg_td_error_pct: round_dp(row.5, 2),
            source_scope: row.0,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_pricing_observation(
        &self,
        country_code: &str,
        category: &str,
        unit: &str,
        static_baseline_cents: i64,
        observed_unit_cents: i64,
        observed_low_cents: Option<i64>,
        observed_high_cents: Option<i64>,
        source: &str,
        also_update_global: bool,
    ) -> f64 {
        if static_baseline_cents <= 0 || observed_unit_cents <= 0 {
            return 0.0;
        }
        let cc = if country_code.is_empty() {
            "US".to_string()
        } else {
            country_code.to_uppercase()
        };
        let cat = category.trim().to_lowercase();
        let uk = normalize_unit_key(unit);

        let target_mult = ((observed_unit_cents as f64) / (static_baseline_cents as f64))
            .clamp(MIN_PRICE_MULT, MAX_PRICE_MULT);
        let obs_low_ratio = observed_low_cents
            .filter(|&c| c > 0)
            .map(|c| ((c as f64) / (observed_unit_cents as f64)).clamp(0.40, 0.98));
        let obs_high_ratio = observed_high_cents
            .filter(|&c| c >= observed_unit_cents)
            .map(|c| ((c as f64) / (observed_unit_cents as f64)).clamp(1.02, 2.40));

        let base_alpha = match source {
            "user_feedback" => 0.55,
            "live_api" => 0.30,
            _ => 0.25,
        };
        let now_utc = now_utc_iso();
        let mut scopes = vec![cc.clone()];
        if also_update_global && cc != "GLOBAL" {
            scopes.push("GLOBAL".to_string());
        }

        let mut primary_td_err_pct = 0.0_f64;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(conn) = self.connect() else {
            return 0.0;
        };

        for scope in scopes {
            let alpha0 = if scope == cc {
                base_alpha
            } else {
                base_alpha * 0.5
            };
            type PricingPolicyRow = (f64, Option<f64>, Option<f64>, i64, f64);
            let existing: Option<PricingPolicyRow> = conn
                .query_row(
                    "SELECT learned_multiplier, learned_low_ratio, learned_high_ratio, \
                            sample_count, ema_abs_td_error_pct \
                     FROM pricing_policy WHERE country_code = ?1 AND category = ?2 AND unit_key = ?3",
                    params![&scope, &cat, &uk],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()
                .ok()
                .flatten();

            let (cur_mult, cur_low, cur_high, n, cur_err) = match existing {
                Some((m, lr, hr, cnt, err)) => (m, lr.or(obs_low_ratio), hr.or(obs_high_ratio), cnt, err),
                None => (1.0, obs_low_ratio, obs_high_ratio, 0, 0.0),
            };

            let td_delta = target_mult - cur_mult;
            let abs_err_pct = td_delta.abs() / cur_mult.max(0.05) * 100.0;
            if scope == cc {
                primary_td_err_pct = abs_err_pct;
            }

            let lr = alpha0 / (1.0 + 0.12 * (n as f64));
            let new_mult = (cur_mult + lr * td_delta).clamp(MIN_PRICE_MULT, MAX_PRICE_MULT);
            let new_low = match (cur_low, obs_low_ratio) {
                (Some(cl), Some(ol)) => Some(cl + lr * (ol - cl)),
                (None, Some(ol)) => Some(ol),
                (cl, None) => cl,
            };
            let new_high = match (cur_high, obs_high_ratio) {
                (Some(ch), Some(oh)) => Some(ch + lr * (oh - ch)),
                (None, Some(oh)) => Some(oh),
                (ch, None) => ch,
            };
            let new_err = if n == 0 {
                abs_err_pct
            } else {
                0.75 * cur_err + 0.25 * abs_err_pct
            };
            let new_cents = ((static_baseline_cents as f64) * new_mult).round().max(1.0) as i64;

            let _ = conn.execute(
                "INSERT INTO pricing_policy ( \
                    country_code, category, unit_key, learned_multiplier, \
                    learned_unit_cents, learned_low_ratio, learned_high_ratio, \
                    sample_count, ema_abs_td_error_pct, last_source, last_updated_utc \
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
                 ON CONFLICT(country_code, category, unit_key) DO UPDATE SET \
                    learned_multiplier = excluded.learned_multiplier, \
                    learned_unit_cents = excluded.learned_unit_cents, \
                    learned_low_ratio = excluded.learned_low_ratio, \
                    learned_high_ratio = excluded.learned_high_ratio, \
                    sample_count = excluded.sample_count, \
                    ema_abs_td_error_pct = excluded.ema_abs_td_error_pct, \
                    last_source = excluded.last_source, \
                    last_updated_utc = excluded.last_updated_utc",
                params![
                    &scope,
                    &cat,
                    &uk,
                    round_dp(new_mult, 6),
                    new_cents,
                    new_low.map(|v| round_dp(v, 4)),
                    new_high.map(|v| round_dp(v, 4)),
                    n + 1,
                    round_dp(new_err, 2),
                    source,
                    &now_utc
                ],
            );
        }

        round_dp(primary_td_err_pct, 2)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_estimate_episode(
        &self,
        estimate_id: &str,
        diagram_filename: &str,
        diagram_format: &str,
        page_count: usize,
        selected_page: usize,
        country_code: &str,
        currency_code: &str,
        provider: &str,
        vision_model: Option<&str>,
        reasoning_model: Option<&str>,
        policy: &SelectedExtractionPolicy,
        repair_retries: usize,
        conditioned_sqft: f64,
        materials: &[Value],
        labor: &[Value],
        pricing_observations: &[PricingObservation],
        lean_all_valid: bool,
        grand_total_usd: f64,
        benchmark_in_range: bool,
    ) -> RLLearningStep {
        let lean_reward = if lean_all_valid { 0.35 } else { -0.50 };
        let distinct_cats = materials
            .iter()
            .filter_map(|m| m.get("category").and_then(|v| v.as_str()))
            .filter(|s| !s.is_empty())
            .collect::<HashSet<_>>()
            .len();
        let comp_count = materials.len();
        let labor_count = labor.len();

        let mut ext_r = if repair_retries == 0 { 0.15 } else { 0.06 };
        ext_r += (((distinct_cats as f64) / 6.0) * 0.10).min(0.10);
        ext_r += if labor_count >= 3 {
            0.05
        } else if labor_count >= 1 {
            0.02
        } else {
            0.0
        };
        ext_r += if conditioned_sqft >= 400.0 { 0.05 } else { 0.01 };
        let extraction_reward = round_dp(ext_r, 4);

        let live_count = materials
            .iter()
            .filter(|m| {
                matches!(
                    m.get("pricing_source").and_then(|v| v.as_str()),
                    Some("live_web") | Some("live_api")
                )
            })
            .count();
        let fallback_count = comp_count.saturating_sub(live_count);
        let live_ratio = if comp_count > 0 {
            (live_count as f64) / (comp_count as f64)
        } else {
            0.0
        };

        let mut td_errors = Vec::with_capacity(pricing_observations.len());
        let mut pricing_updates = 0_usize;
        for obs in pricing_observations {
            let err_pct = self.update_pricing_observation(
                country_code,
                &obs.category,
                &obs.unit,
                obs.static_baseline_cents,
                obs.observed_unit_cents,
                obs.observed_low_cents,
                obs.observed_high_cents,
                &obs.source,
                true,
            );
            td_errors.push(err_pct);
            pricing_updates += 1;
        }

        let avg_td_err = if td_errors.is_empty() {
            0.0
        } else {
            td_errors.iter().sum::<f64>() / (td_errors.len() as f64)
        };
        let consensus_bonus = if !td_errors.is_empty() {
            (0.10 * (1.0 - (avg_td_err / 60.0).min(1.0))).max(0.0)
        } else {
            0.04
        };
        let benchmark_bonus = if benchmark_in_range { 0.06 } else { -0.06 };
        let pricing_reward = round_dp(
            (0.14 * live_ratio + consensus_bonus + benchmark_bonus).clamp(-0.15, 0.30),
            4,
        );

        let total_reward = round_dp((lean_reward + extraction_reward + pricing_reward).clamp(-1.0, 1.0), 4);
        let now_utc = now_utc_iso();

        let auto_lesson = if repair_retries > 0 {
            Some("Emit strict valid JSON on first pass matching all 15 canonical categories with positive quantities.")
        } else if distinct_cats < 4 {
            Some("Extract at least 5 distinct building divisions (foundation, framing, roofing, openings, MEP, finishes).")
        } else {
            None
        };

        let trajectory_blob = json!({
            "estimate_id": estimate_id,
            "diagram": {
                "filename": diagram_filename,
                "format": diagram_format,
                "page_count": page_count,
                "selected_page": selected_page
            },
            "policy_arm": policy.arm_id,
            "context_key": policy.context_key,
            "country_code": country_code,
            "materials": materials.iter().map(|m| json!({
                "name": m.get("name"),
                "category": m.get("category"),
                "quantity": m.get("quantity"),
                "unit": m.get("unit"),
                "base_unit_cost_usd": m.get("base_unit_cost_usd"),
                "pricing_source": m.get("pricing_source"),
            })).collect::<Vec<_>>(),
            "labor": labor.iter().map(|l| json!({
                "trade": l.get("trade"),
                "hours": l.get("hours"),
                "adjusted_hourly_rate_usd": l.get("adjusted_hourly_rate_usd"),
            })).collect::<Vec<_>>(),
            "grand_total_usd": grand_total_usd,
            "rewards": {
                "extraction": extraction_reward,
                "pricing": pricing_reward,
                "lean": lean_reward,
                "total": total_reward,
            }
        });
        let traj_str = serde_json::to_string(&trajectory_blob).unwrap_or_else(|_| "{}".to_string());

        let mut total_ep = 1_i64;
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(conn) = self.connect() {
            let _ = conn.execute(
                "INSERT OR REPLACE INTO rl_trajectories ( \
                    estimate_id, created_utc, diagram_filename, diagram_format, \
                    page_count, selected_page, country_code, currency_code, \
                    provider, vision_model, reasoning_model, context_key, arm_id, \
                    repair_retries, component_count, distinct_categories, labor_count, \
                    live_priced_count, fallback_count, lean_all_valid, \
                    extraction_reward, pricing_reward, lean_reward, total_reward, \
                    grand_total_usd, trajectory_json \
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26)",
                params![
                    estimate_id,
                    &now_utc,
                    diagram_filename,
                    diagram_format,
                    page_count as i64,
                    selected_page as i64,
                    country_code,
                    currency_code,
                    provider,
                    vision_model,
                    reasoning_model,
                    &policy.context_key,
                    &policy.arm_id,
                    repair_retries as i64,
                    comp_count as i64,
                    distinct_cats as i64,
                    labor_count as i64,
                    live_count as i64,
                    fallback_count as i64,
                    if lean_all_valid { 1_i64 } else { 0_i64 },
                    extraction_reward,
                    pricing_reward,
                    lean_reward,
                    total_reward,
                    grand_total_usd,
                    &traj_str,
                ],
            );

            let prev: Option<(i64, f64)> = conn
                .query_row(
                    "SELECT pulls, total_reward FROM extraction_bandit_arms WHERE context_key = ?1 AND arm_id = ?2",
                    params![&policy.context_key, &policy.arm_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .ok()
                .flatten();
            let (prev_pulls, prev_sum) = prev.unwrap_or((0, 0.0));
            let new_pulls = prev_pulls + 1;
            let new_sum = prev_sum + total_reward;
            let new_avg = new_sum / (new_pulls as f64);

            let _ = conn.execute(
                "INSERT INTO extraction_bandit_arms \
                 (context_key, arm_id, pulls, total_reward, avg_reward, last_updated_utc) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
                 ON CONFLICT(context_key, arm_id) DO UPDATE SET \
                    pulls = excluded.pulls, \
                    total_reward = excluded.total_reward, \
                    avg_reward = excluded.avg_reward, \
                    last_updated_utc = excluded.last_updated_utc",
                params![
                    &policy.context_key,
                    &policy.arm_id,
                    new_pulls,
                    round_dp(new_sum, 4),
                    round_dp(new_avg, 4),
                    &now_utc
                ],
            );

            if let Some(lesson) = auto_lesson {
                let exists: Option<i64> = conn
                    .query_row(
                        "SELECT id FROM extraction_lessons WHERE context_key = ?1 AND lesson_text = ?2",
                        params![&policy.context_key, lesson],
                        |r| r.get(0),
                    )
                    .optional()
                    .ok()
                    .flatten();
                if exists.is_none() {
                    let _ = conn.execute(
                        "INSERT INTO extraction_lessons (context_key, lesson_text, priority, source, created_utc) \
                         VALUES (?1, ?2, 0.8, 'auto_critic', ?3)",
                        params![&policy.context_key, lesson, &now_utc],
                    );
                }
            }

            if let Ok(cnt) = conn.query_row("SELECT COUNT(*) FROM rl_trajectories", [], |r| r.get::<_, i64>(0)) {
                total_ep = cnt;
            }
        }

        RLLearningStep {
            episode_recorded: true,
            total_episodes: total_ep,
            policy_arm: policy.arm_id.clone(),
            policy_arm_label: policy.arm_label.clone(),
            context_key: policy.context_key.clone(),
            extraction_reward,
            pricing_reward,
            lean_reward,
            total_reward,
            pricing_updates_applied: pricing_updates,
            lessons_applied: policy.lessons_applied.clone(),
        }
    }

    pub fn apply_user_feedback<F>(
        &self,
        estimate_id: &str,
        rating: Option<i64>,
        extraction_note: &str,
        price_corrections: &[RLFeedbackItem],
        baseline_resolver: F,
    ) -> RLFeedbackResponse
    where
        F: Fn(&str, &str, &str) -> i64,
    {
        let now_utc = now_utc_iso();
        let hex = uuid::Uuid::new_v4().simple().to_string();
        let feedback_id = format!("rlfb-{}", &hex[..10]);
        let reward_delta = rating
            .map(|r| round_dp(((r.clamp(1, 5) - 3) as f64) * 0.20, 4))
            .unwrap_or(0.0);

        let mut traj_cc = "US".to_string();
        let mut lesson_stored = false;
        let clean_note = extraction_note.trim();

        {
            let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
            if let Ok(conn) = self.connect() {
                let traj: Option<(String, String, String, f64, f64)> = conn
                    .query_row(
                        "SELECT context_key, arm_id, country_code, total_reward, user_feedback_reward \
                         FROM rl_trajectories WHERE estimate_id = ?1",
                        params![estimate_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                    )
                    .optional()
                    .ok()
                    .flatten();

                let (context_key, arm_id) = if let Some((ck, aid, cc, tot, prev_fb)) = traj {
                    traj_cc = cc;
                    if let Some(r) = rating {
                        let diff_fb = reward_delta - prev_fb;
                        let new_total = round_dp((tot + diff_fb).clamp(-1.0, 1.0), 4);
                        let _ = conn.execute(
                            "UPDATE rl_trajectories SET user_rating = ?1, user_feedback_reward = ?2, total_reward = ?3 \
                             WHERE estimate_id = ?4",
                            params![r.clamp(1, 5), reward_delta, new_total, estimate_id],
                        );
                        if let Ok(Some((pulls, sum_r))) = conn
                            .query_row(
                                "SELECT pulls, total_reward FROM extraction_bandit_arms WHERE context_key = ?1 AND arm_id = ?2",
                                params![&ck, &aid],
                                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, f64>(1)?)),
                            )
                            .optional()
                        {
                            if pulls > 0 {
                                let new_sum = sum_r + diff_fb;
                                let _ = conn.execute(
                                    "UPDATE extraction_bandit_arms SET total_reward = ?1, avg_reward = ?2, last_updated_utc = ?3 \
                                     WHERE context_key = ?4 AND arm_id = ?5",
                                    params![
                                        round_dp(new_sum, 4),
                                        round_dp(new_sum / (pulls as f64), 4),
                                        &now_utc,
                                        &ck,
                                        &aid
                                    ],
                                );
                            }
                        }
                    }
                    (ck, aid)
                } else {
                    ("global".to_string(), "structured_takeoff_v1".to_string())
                };
                let _ = arm_id;

                if !clean_note.is_empty() {
                    let clipped: String = clean_note.chars().take(240).collect();
                    let _ = conn.execute(
                        "INSERT INTO extraction_lessons (context_key, lesson_text, priority, source, created_utc) \
                         VALUES (?1, ?2, 2.0, 'user_feedback', ?3)",
                        params![&context_key, &clipped, &now_utc],
                    );
                    lesson_stored = true;
                }

                let corrs_json = serde_json::to_string(price_corrections).unwrap_or_else(|_| "[]".to_string());
                let _ = conn.execute(
                    "INSERT INTO rl_feedback (id, estimate_id, created_utc, rating, extraction_note, price_corrections_json, reward_delta) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        &feedback_id,
                        estimate_id,
                        &now_utc,
                        rating,
                        if clean_note.is_empty() { None } else { Some(clean_note) },
                        &corrs_json,
                        reward_delta
                    ],
                );
            }
        }

        let mut pricing_updates = 0_usize;
        for corr in price_corrections {
            let cc = corr
                .country_code
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&traj_cc)
                .to_uppercase();
            let obs_cents = (corr.actual_unit_usd * 100.0).round().max(1.0) as i64;
            let mut static_cents = corr
                .static_baseline_usd
                .filter(|&v| v > 0.0)
                .map(|v| (v * 100.0).round() as i64)
                .unwrap_or_else(|| baseline_resolver(&corr.name, &corr.category, &corr.unit));
            if static_cents <= 0 {
                static_cents = obs_cents;
            }
            self.update_pricing_observation(
                &cc,
                &corr.category,
                &corr.unit,
                static_cents,
                obs_cents,
                None,
                None,
                "user_feedback",
                true,
            );
            pricing_updates += 1;
        }

        RLFeedbackResponse {
            feedback_id,
            estimate_id: estimate_id.to_string(),
            reward_delta,
            pricing_updates_applied: pricing_updates,
            extraction_lesson_stored: lesson_stored,
            rl_status: self.get_status(),
        }
    }

    pub fn get_status(&self) -> RLStatusResponse {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(conn) = self.connect() else {
            return RLStatusResponse {
                enabled: true,
                db_path: self.db_path.to_string_lossy().to_string(),
                total_episodes: 0,
                feedback_count: 0,
                avg_total_reward: 0.0,
                avg_extraction_reward: 0.0,
                avg_pricing_reward: 0.0,
                lean_pass_rate_pct: 100.0,
                learned_pricing_entries: 0,
                learned_extraction_lessons: 0,
                extraction_arms: Vec::new(),
                top_pricing_calibrations: Vec::new(),
                recent_lessons: Vec::new(),
            };
        };

        let (total_ep, avg_total, avg_ext, avg_price, lean_pass): (i64, f64, f64, f64, i64) = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(AVG(total_reward), 0.0), COALESCE(AVG(extraction_reward), 0.0), \
                 COALESCE(AVG(pricing_reward), 0.0), \
                 COALESCE(SUM(CASE WHEN lean_all_valid = 1 THEN 1 ELSE 0 END), 0) \
                 FROM rl_trajectories",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap_or((0, 0.0, 0.0, 0.0, 0));

        let lean_pass_rate = if total_ep > 0 {
            round_dp((lean_pass as f64 / total_ep as f64) * 100.0, 1)
        } else {
            100.0
        };

        let fb_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM rl_feedback", [], |r| r.get(0))
            .unwrap_or(0);
        let lessons_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM extraction_lessons", [], |r| r.get(0))
            .unwrap_or(0);

        let mut arm_map: HashMap<String, (i64, f64)> = HashMap::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT arm_id, SUM(pulls) AS pulls, \
             CASE WHEN SUM(pulls) > 0 THEN SUM(total_reward) / SUM(pulls) ELSE 0.0 END AS avg_r \
             FROM extraction_bandit_arms GROUP BY arm_id",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, f64>(2)?))
            }) {
                for row in rows.flatten() {
                    arm_map.insert(row.0, (row.1, round_dp(row.2, 4)));
                }
            }
        }

        let mut arms: Vec<RLPolicyArmStatus> = EXTRACTION_ARMS
            .iter()
            .map(|meta| {
                let (pulls, avg_reward) = arm_map.get(meta.arm_id).copied().unwrap_or((0, 0.0));
                RLPolicyArmStatus {
                    arm_id: meta.arm_id.to_string(),
                    label: meta.label.to_string(),
                    pulls,
                    avg_reward,
                }
            })
            .collect();
        arms.sort_by(|a, b| {
            b.avg_reward
                .total_cmp(&a.avg_reward)
                .then_with(|| b.pulls.cmp(&a.pulls))
        });

        let price_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM pricing_policy", [], |r| r.get(0))
            .unwrap_or(0);
        let mut calibrations = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT country_code, category, unit_key, learned_multiplier, \
             learned_unit_cents, sample_count, ema_abs_td_error_pct, last_source \
             FROM pricing_policy ORDER BY sample_count DESC, last_updated_utc DESC LIMIT 12",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok(RLPricingCalibration {
                    country_code: r.get(0)?,
                    category: r.get(1)?,
                    unit_key: r.get(2)?,
                    learned_multiplier: round_dp(r.get::<_, f64>(3)?, 4),
                    learned_unit_usd: round_dp((r.get::<_, i64>(4)? as f64) / 100.0, 2),
                    sample_count: r.get(5)?,
                    avg_td_error_pct: round_dp(r.get::<_, f64>(6)?, 2),
                    last_source: r.get(7)?,
                })
            }) {
                for c in rows.flatten() {
                    calibrations.push(c);
                }
            }
        }

        let mut recent_lessons = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT lesson_text FROM extraction_lessons ORDER BY priority DESC, id DESC LIMIT 6",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                for l in rows.flatten() {
                    recent_lessons.push(l);
                }
            }
        }

        RLStatusResponse {
            enabled: true,
            db_path: self.db_path.to_string_lossy().to_string(),
            total_episodes: total_ep,
            feedback_count: fb_count,
            avg_total_reward: round_dp(avg_total, 4),
            avg_extraction_reward: round_dp(avg_ext, 4),
            avg_pricing_reward: round_dp(avg_price, 4),
            lean_pass_rate_pct: lean_pass_rate,
            learned_pricing_entries: price_count,
            learned_extraction_lessons: lessons_count,
            extraction_arms: arms,
            top_pricing_calibrations: calibrations,
            recent_lessons,
        }
    }

    pub fn export_verified_trajectories_jsonl(&self, min_reward: f64) -> String {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(conn) = self.connect() else {
            return String::new();
        };
        let mut lines = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT estimate_id, created_utc, total_reward, user_rating, trajectory_json \
             FROM rl_trajectories WHERE lean_all_valid = 1 AND total_reward >= ?1 \
             ORDER BY total_reward DESC, created_utc DESC LIMIT 500",
        ) {
            if let Ok(rows) = stmt.query_map(params![min_reward], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, String>(4)?,
                ))
            }) {
                for (est_id, created_utc, total_reward, user_rating, traj_json) in rows.flatten() {
                    let Ok(traj) = serde_json::from_str::<Value>(&traj_json) else {
                        continue;
                    };
                    let rec = json!({
                        "estimate_id": est_id,
                        "created_utc": created_utc,
                        "total_reward": total_reward,
                        "user_rating": user_rating,
                        "lean_verified": true,
                        "trajectory": traj,
                    });
                    if let Ok(line) = serde_json::to_string(&rec) {
                        lines.push(line);
                    }
                }
            }
        }
        if lines.is_empty() {
            String::new()
        } else {
            format!("{}\n", lines.join("\n"))
        }
    }
}

static ENGINE_CACHE: OnceLock<Mutex<HashMap<String, Arc<ContinuousRLEngine>>>> = OnceLock::new();

pub fn get_rl_engine(settings: Option<&Settings>) -> anyhow::Result<Arc<ContinuousRLEngine>> {
    let cfg = match settings {
        Some(s) => s,
        None => get_settings(),
    };
    let db_path = cfg.resolved_rl_db_path();
    let key = db_path.to_string_lossy().to_string();
    let cache = ENGINE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = guard.get(&key) {
        return Ok(existing.clone());
    }
    let eng = Arc::new(ContinuousRLEngine::new(&db_path)?);
    guard.insert(key, eng.clone());
    Ok(eng)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ucb1_td0_rlvr_and_export_roundtrip() {
        let dir = std::env::temp_dir().join(format!("buildercost_rl_test_{}", uuid::Uuid::new_v4()));
        let db_path = dir.join("rl_memory.db");
        let eng = ContinuousRLEngine::new(&db_path).unwrap();

        assert_eq!(normalize_unit_key("sqft"), "sq_ft");
        assert_eq!(normalize_unit_key("CY"), "cu_yd");
        assert_eq!(normalize_unit_key("bag"), "50kg_bag");

        let policy = eng.select_extraction_policy(2, "wood_frame", "US");
        assert!(!policy.arm_id.is_empty());

        let step = eng.record_estimate_episode(
            "est-rl-001",
            "plan.pdf",
            "pdf",
            3,
            2,
            "US",
            "USD",
            "ollama",
            Some("moondream:latest"),
            Some("qwen2.5:7b"),
            &policy,
            0,
            2200.0,
            &[json!({"name": "Concrete", "category": "foundation", "quantity": 40.0, "unit": "cu_yd", "base_unit_cost_usd": 175.0, "pricing_source": "live_web"})],
            &[json!({"trade": "Framing", "hours": 200.0, "adjusted_hourly_rate_usd": 65.0})],
            &[PricingObservation {
                category: "foundation".into(),
                unit: "cu_yd".into(),
                static_baseline_cents: 16500,
                observed_unit_cents: 18500,
                observed_low_cents: Some(16000),
                observed_high_cents: Some(21500),
                source: "live_web".into(),
            }],
            true,
            450000.0,
            true,
        );
        assert!(step.episode_recorded);
        assert!(step.total_reward > 0.3);

        let cal = eng
            .get_calibrated_unit_baseline("US", "foundation", "sqft_or_cy", 1000)
            .is_none();
        assert!(cal);
        let cal_hit = eng
            .get_calibrated_unit_baseline("US", "foundation", "cu_yd", 16500)
            .unwrap();
        assert!(cal_hit.multiplier >= MIN_PRICE_MULT && cal_hit.multiplier <= MAX_PRICE_MULT);

        let ndjson = eng.export_verified_trajectories_jsonl(0.25);
        assert!(ndjson.contains("est-rl-001"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
