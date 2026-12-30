# BuilderCost Studio — Native Rust + Lean 4 Autoresearch (`program.md`)

This runbook adapts `karpathy/autoresearch` directly to **BuilderCost Studio** with **zero Python runtime**, **zero DOS windows** (`CREATE_NO_WINDOW` via `buildercost_core::process::command`), **strict Train / blind-Holdout discipline**, and a **fail-closed Lean 4 formal proof gate** (`BuilderCost.validateBundle_sound`).

Human researchers edit **this file** (`autoresearch/program.md`) to direct research priorities. Autonomous coding agents edit **one allowlisted production Rust module at a time**, invoke the locked native CLI ratchet, and keep only verified improvements.

---

## 1. Non-Negotiable Rules (Enforced Mechanically by `buildercost-cli`)

1. **Dedicated Research Branch Only:** NEVER run the ratchet on `main` or `master`. Create a fresh branch first:
   ```powershell
   git checkout -b research/<short-topic>
   ```
2. **Locked Files (NEVER Modify):**
   - `crates/buildercost-core/src/autoresearch.rs` (locked evaluator & Train/Holdout corpus, fingerprinted by `corpus_sha256`)
   - `crates/buildercost-cli/src/autoresearch_cmd.rs` (locked ratchet harness)
   - `crates/buildercost-cli/src/tests.rs` (locked regression & security invariants)
   - `lean_validator/**` (locked Lean 4 formal theorem proofs — zero `sorry` allowed)
   - `.github/**`, `Cargo.toml`, `Cargo.lock`
3. **Single-File Edit Scope Per Experiment:** Modify **exactly one** file from the allowlist per iteration:
   - `crates/buildercost-core/src/build_spec.rs` — Renovation Offset Rule, takeoff calibration, scope reconciliation
   - `crates/buildercost-core/src/benchmarks.rs` — Regional benchmark tables & scope scaling
   - `crates/buildercost-core/src/diagram_loader.rs` — Plan & Scope NLP classification, AIA `(E)`/`(N)`/`E.T.R.` callout extraction, deliverable negation handling, address extraction
   - `crates/buildercost-core/src/pricing_engine.rs` — Live retailer quote parsing, blog/ad trap rejection, unit-mismatch rejection, trimmed-percentile tiering
   - `crates/buildercost-core/src/rl_engine.rs` — UCB1 strategy bandit & TD(0) regional pricing learner
   - `crates/buildercost-core/src/ai_providers.rs` — Stage 2 `<think>`-stripped JSON repair & category normalization
   - `crates/buildercost-core/src/chat_engine.rs` — Grounded estimate change parser & plan-scope query guard
4. **Zero Shortcuts / Fail-Closed Verification:** Every candidate edit MUST pass ALL FOUR gates before it can be kept:
   - Blank secret defaults (`verify-blank-secrets`)
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace` (full Rust + Lean 4 formal proof suite)
   - Locked `autoresearch-eval --split train` with `lean_gate_passed == true` (100% Lean 4 proofs) AND strictly lower `composite_loss`
5. **Blind Holdout Discipline:**
   - Optimize ONLY against `--split train` during the hill-climbing loop.
   - Run `--split all` (which scores both `train` and blind `holdout` plus `holdout_generalization_gap`) ONLY before opening a Pull Request. If `holdout` worsens while `train` improves, the change overfit and MUST be rejected.
6. **Zero MSI Bloat:** `autoresearch/` and untracked `results.tsv` are NEVER staged into the Windows MSI installer.

---

## 2. Commands (All Native Rust, Zero DOS Popups)

### Step A — Record a Clean Baseline on Your `research/*` Branch
```powershell
git checkout -b research/calibration-pass-1
cargo run -q -p buildercost-cli -- autoresearch-eval `
  --split train `
  --target all `
  --record-tsv results.tsv `
  --status keep `
  --description "baseline before experiments"
```

### Step B — Edit ONE Allowlisted File and Run the Keep/Discard Ratchet
```powershell
cargo run -q -p buildercost-cli -- autoresearch-ratchet `
  --target-file crates/buildercost-core/src/diagram_loader.rs `
  --target nlp `
  --results-tsv results.tsv `
  --description "tighten AIA (E) retained structure extraction for multi-page notes"
```
- If all 4 gates pass and `candidate_loss < baseline_loss`: the ratchet commits ONLY that single file with metrics in the commit message, logs `keep` to untracked `results.tsv`, and prints `RATCHET_DECISION=KEEP`.
- If Clippy, tests, Lean 4 proofs, secrets audit, or loss fails to improve: the ratchet automatically reverts the file (`git checkout -- <target-file>`), logs `discard` / `crash_*` to `results.tsv`, and prints `RATCHET_DECISION=DISCARD`.

### Step C — Pre-PR Blind Holdout Audit & Solo-Dev Ship
Before opening a PR to `main`, run the full Train + Holdout evaluation:
```powershell
cargo run -q -p buildercost-cli -- autoresearch-eval --split all --target all
```
Verify:
- `lean_gate_passed == true` (`32/32` formal Lean 4 proofs)
- `holdout` composite loss improved (or stayed flat with zero regression)
- `git status -s` is clean (`results.tsv` is gitignored and never committed)
- Ship through the standard reviewed PR workflow (`buildercost-cli ship`).

---

## 3. Target Loss Definitions (Lower Is Better)

| Target (`--target`) | Primary Modules | What Is Measured | Weight in `all` |
| --- | --- | --- | ---: |
| `calibration` | `build_spec.rs`, `benchmarks.rs`, Lean 4 | Benchmark range alignment, mean & max absolute % variance across US/UK/EU/Nigeria New Build & Renovation depths, idempotent roundtrip drift, **100% Lean 4 formal proofs** (hard `+100.0` failure penalty) | `0.40` |
| `nlp` | `diagram_loader.rs` | Renovation vs. New Construction accuracy, retained/replaced structure F1, negation-safe deliverable F1, zero false-positive deliverables, residential street address accuracy | `0.25` |
| `pricing` | `pricing_engine.rs` | Installed-cost blog & ad-URL trap rejection rate, unit-mismatch filtering, median USD MAPE vs. real retail ground truth, `Low <= Medium <= High` tier ordering | `0.20` |
| `rl` | `rl_engine.rs`, `ai_providers.rs` | Honest 5-baseline matched-seed comparison (`Disabled`, `Random`, `Heuristic`, `NoLearning`, `Learned`) with 95% CIs (`local_synthetic_benchmark`), TD(0) price MAPE, Stage 2 `<think>`-stripped JSON repair & category normalization | `0.15` |

---

## 4. High-Leverage Research Queue

1. **Calibration Tightening (`build_spec.rs` / `benchmarks.rs`):** Reduce `mean_abs_variance_pct` across regional New Build vs. Light/Major/Gut Renovation scenarios while keeping `max_roundtrip_drift_pct < 0.01%` and `32/32` Lean 4 proofs green.
2. **Plan/Scope NLP Precision (`diagram_loader.rs`):** Drive `scope_accuracy`, `retained_f1`, `replace_f1`, `deliverable_f1`, and `address_accuracy` toward `1.000` with `0` false-positive deliverables on complex permit title blocks and negated scope clauses ("do NOT include solar/pool").
3. **Live Pricing Outlier Shield (`pricing_engine.rs`):** Maintain `100%` trap rejection on SEO blogs, sponsored ads, and per-sq-ft vs. per-piece unit mismatches while lowering `median_mape_pct`.
4. **Continuous RL Convergence (`rl_engine.rs`):** Maximize `learned_vs_best_baseline_margin` and cut TD(0) price MAPE across matched-seed episodes without destabilizing UCB1 exploration.
