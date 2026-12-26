---
name: buildercost-ui-zero-clipping
description: >-
  Use this skill whenever creating, editing, styling, or auditing any BuilderCost
  Studio Web UI view, table, card, modal, print report, or interactive toolbar
  (`frontend/public/styles.css`, `frontend/public/index.html`,
  `frontend/public/app.js`) to guarantee zero horizontal clipping at every
  viewport width, expandable full-width/full-screen views, and intuitive
  save/recalculation controls.
---

# BuilderCost Studio Zero-Clipping UI, Expandable Views & Intuitive Controls Standard

## Absolute Invariant: Nothing Must Ever Cut Off at Any Viewport Width

Every BuilderCost Studio screen, card, table, KPI tile, badge, modal, and printable Lean 4 report MUST render 100% intact with zero clipped columns, truncated buttons, or hidden text across desktop (`1920px`, `1440px`, `1366px`, `1280px`), tablet (`1024px`, `768px`), mobile (`375px`), expanded full-screen views, and PDF/print output.

### 1. Mandatory CSS Grid & Flex Anti-Overflow Rules (`frontend/public/styles.css`)

1. **Page Root Clip Guard**: `html, body` MUST set `overflow-x: clip;` (never `overflow-x: hidden`, which breaks `position: sticky`).
2. **Grid/Flex Shrinking (`min-width: 0; max-width: 100%`)**: Every grid column, flex column, and card container (`.config-column`, `.results-column`, `.results-stack`, `.card`, `.two-col-cards > *`, `.kpi-card`, `.tier-card`, `.room-plan-layout > *`, `.analytics-grid > *`, `.lean-columns > *`, `.api-settings-columns > *`, `.spec-grid > *`, `.rl-metrics-grid > *`, `.lean-meta-grid > *`, `.rpt-kpi-card`, `.rpt-cert-grid > *`) MUST enforce `min-width: 0` so wide children can never blow out a track or clip past card padding.
3. **Never Silently Clip Cards or Text**:
   - Never put `overflow: hidden` on `.card`, `.kpi-card`, or `.kpi-sub` to hide overflow.
   - Never apply `white-space: nowrap; text-overflow: ellipsis; overflow: hidden;` to `.kpi-sub` or `.badge-soft` where full model names, theorem refs, or currency figures must remain legible.
   - Use fluid typography (`clamp(...)`) plus `overflow-wrap: anywhere` on `.kpi-value`, `.tier-price`, `.source-col`, `.source-meta`, `.quote-chip`, `.detail-dl dd`, and `.invariant-list li`.
4. **Responsive Workspace Breakpoints**:
   - Wide desktop (`> 1480px`): `.workspace-grid` uses `375px minmax(0, 1fr)`.
   - Standard laptop (`1281px .. 1480px`): `.workspace-grid` tightens to `340px minmax(0, 1fr)`.
   - Split / compact desktop (`<= 1280px`): `.workspace-grid` collapses cleanly to `minmax(0, 1fr)` so wide itemized tables always get full viewport width.
   - `.kpi-grid` uses `repeat(auto-fit, minmax(175px, 1fr))` so KPI cards wrap naturally instead of squeezing.

### 2. Editable Data Table Rules (Zero Cut-Off Right Column)

1. **Input Selector Specificity Guard**: Global form styles (`input[type="number"]` with `width: 100%`, specificity `(0, 1, 1)`) WILL override a bare `.inline-edit-input` class (`(0, 1, 0)`). Always style inline table inputs with explicit specificity:
   - `input[type="number"].inline-edit-input` (`width: 82px; min-width: 68px; max-width: 90px; padding: 5px 6px; font-size: 12px;`)
   - `input[type="number"].inline-edit-input.inline-qty-input` (`width: 64px; min-width: 56px; max-width: 72px;`)
2. **Vertical Unit Stacking**: Stack `.inline-edit-wrap` vertically (`flex-direction: column; align-items: flex-end; gap: 2px;`) so long unit tokens (`fixture_assembly`, `waterproof_pkg`, `12m_rod`) sit neatly under the numeric input instead of expanding the column by 100+ px.
3. **Wrapping Numeric Headers**: `th.num` MUST use `white-space: normal; line-height: 1.25;` (only `td.num` keeps `white-space: nowrap;`). Keep column headers concise (`Adj. Unit (Edit)`, `Hours (Edit)`, `Adj. Rate (Edit)`).
4. **Accessible Scroll Containers**: Every `.table-scroll` in `frontend/public/index.html` MUST include `role="region" tabindex="0" aria-label="..."` and use `width: 100%; max-width: 100%; overflow-x: auto; overscroll-behavior-x: contain; scrollbar-gutter: stable;` with CSS edge scroll-shadow cues for ultra-narrow mobile viewports.
5. **Certified Report Modal & `@media print`**: Every `.rpt-table` emitted by `buildPrintableReportHtml()` MUST be wrapped in `<div class="rpt-table-wrap">`, and `@media print` MUST declare `@page { size: auto; margin: 0.45in; }` with compact print cell padding so zero columns clip on screen or PDF printouts.

### 3. Expandable Views Contract

Users MUST always be able to expand estimate views for comfortable full-width inspection:

1. **Full-Width Workspace Toggle**: `#expand-results-btn` (topbar) and `#expand-results-inline-btn` (results quick-jump bar) toggle `html[data-layout="expanded"]`, hiding `.config-column` and widening `.app-shell` up to `1840px` (persisted in `localStorage`). Clicking a setup breadcrumb (`Upload Plan`, `Location & Currency`, `Systems & Permits`) or `New / Clear` automatically restores the setup panel.
2. **Per-Card Full-Screen Focus Mode**: Every major result card (`#cost-analytics-card`, `#estimate-chat-card`, `#room-schedule-card`, `#benchmark-card`, `#materials-card`, `#labor-card`, `#rl-card`, `#lean-details-panel`, `#history-card`) includes a `.card-expand-btn[data-expand-card="..."]` toggle applying `.card-expanded` (`position: fixed; inset: 16px; z-index: 950;`) with sticky card & table headers, backdrop click-to-close (`#card-expand-backdrop`), and `Escape` key dismissal.
3. **Expandable Certified Report Modal**: `#report-modal-expand-btn` toggles `.report-modal-expanded` (`96vw x 96vh`).
4. **Separate Building Diagram & Project Plan Dual Imports (Left Setup + Chatbox), Always-Visible Scope Bar & Dark/Obsidian WCAG AA Contract (`v1.2.14`)**:
   - Step 01 (`#card-upload`) MUST expose **two separate import dropzones**: `1A · Building Diagram` (`#diagram-dropzone` / `#diagram-input` + `#diagram-clear-btn`) and `1B · Project Plan / Scope` (`#plan-dropzone` / `#scope-file-input` + `#scope-file-clear-btn`), both supporting native file pickers and drag-and-drop independently or jointly.
   - `#estimate-chat-card` MUST remain always accessible before and after estimation (never hidden by default), reachable via `#open-chat-topbar-btn`, `#empty-import-diagram-chat-btn`, and `#empty-import-plan-chat-btn`, with **two separate native imports** (`+ Import Diagram` -> `#chat-diagram-file-input` and `+ Import Plan` -> `#chat-plan-file-input`, plus composer shortcuts `#chat-composer-diagram-btn` / `#chat-composer-plan-btn`), dual synced attachment pills (`#chat-attachment-pills`), drag-and-drop overlay, clipboard image paste (`Ctrl+V`), and Generative UI Plan Verdict + Cost-Impact Diff cards.
   - `#results-scope-bar` MUST keep `#results-renovation-btn` and depth presets (`Light Remodel`, `Structural Gut`) always visible alongside `#results-benchmark-pill` and `#results-new-build-btn`.
   - Top chrome MUST stay compact: `#tools-status-panel` auto-collapses to `#tools-summary-chip` when all 5 runtimes are Ready (auto-expanding on warnings/errors), `#results-quick-jump` pins sticky above results, sidebar Steps 3–5 use collapsible `<details.sidebar-collapsible>` with live summary badges and a sticky `#estimate-submit-cta-bar`, and `<= 1280px` viewports auto-focus results once an estimate is active while `> 1280px` desktops pin a scrollable `.config-column`.
   - Zero mid-word badge/theorem splits: use `renderBreakableToken` (`<wbr>` after `.` and `_`) on Lean 4 theorem refs & unit suffixes, `white-space: nowrap` human-readable `.cat-pill` labels, and `white-space: nowrap` `.room-code-pill` / `.room-floor-cell`.
   - Complete Light / Dark / Obsidian WCAG AA parity: every `html[data-theme="dark"]` override MUST also target `html[data-theme="obsidian"]`, `.cat-pill` uses theme-aware CSS custom properties (`--cat-fg-dark`, `--cat-bg-dark`), and `.back-to-top-btn` offsets clear of `.config-column` on `> 1280px` desktops (docking at `left: 16px` when sidebar is hidden or on `<= 1280px`) and hides when `body.has-expanded-card` is active.
   - Clickable Cost Distribution division bars cross-filter Itemized Materials live (`#materials-category-filter-chip`), and `#labor-card` provides both `#labor-check-all-btn` and `#labor-uncheck-all-btn`.

### 4. Intuitive Price Review & Save/Recalculate UX Contract

Never confuse users with an aggressive `"Save & Regenerate (Lean 4)"` CTA or `"0 override(s) applied"` when everything is already saved:

- Include a plain-English 1-line helper in `#price-review-bar` explaining that editing Qty, Unit Price, or Labor Rate recalculates, re-verifies in Lean 4, and saves automatically (never re-running AI).
- When `editCount === 0`: `#regenerate-estimate-btn` & `#regenerate-estimate-labor-btn` MUST appear as calm secondary buttons (`btn-secondary`) labeled `✓ Saved · Re-Verify Totals`, and `#save-estimate-btn` MUST show `✓ Saved`.
- When `editCount > 0`: switch to high-contrast `btn-primary` labeled `Apply & Recalculate (N edit/edits)` (and `Save Changes (N)` in top bar) alongside `Discard Edits`. Clicking `Discard Edits` MUST cancel any pending `priceAutosaveTimer` and reset `#agreements-autosave-badge` so no stale `"Auto-saving price edit..."` text lingers.
- Label `#recalc-teach-rl-checkbox` clearly as `Learn my price edits (RL)`.
- **SQLite Estimate Deletion UX**: Users MUST be able to permanently delete saved SQLite estimates directly from `#history-card` (both `This Estimate` via `#history-delete-current-btn` + row `Delete` button and `All Saved (SQLite)` via per-row `Delete` + `#history-delete-all-btn`) as well as the topbar `#delete-saved-estimate-btn`, confirmed through the native accessible `<dialog id="delete-confirm-dialog">` (`showModal()`) and cleanly clearing stale `localStorage` session data when the active estimate is deleted.

### 5. Mandatory Verification Gate (Rust Tests + Multi-Viewport Browser Proof)

Before shipping any UI change:
1. Run `cargo test -p buildercost-cli ui_zero_clipping_expandable_views_and_intuitive_recalc_invariants` (and full `cargo test --workspace`).
2. Verify live in `/browser` across **`1440x900`**, **`1280x800`**, and **`1024x768`** (plus **Expanded Results**, **Expanded Materials Card**, and **Certified Report Modal**):
   - `document.documentElement.scrollWidth <= window.innerWidth`
   - Every visible `.card` satisfies `card.scrollWidth <= card.clientWidth + 1`
   - Materials & Labor rightmost `Pricing Source` column `td.getBoundingClientRect().right <= card.getBoundingClientRect().right` with zero cut-off chips or links
   - Inspect screenshots visually via `read_file` to confirm zero visual clipping.
