# Global Current-Year Benchmarks, Multi-Tier Pricing & Continuous RL

This document explains how BuilderCost Studio produces regionally realistic construction estimates across the **United States and global markets**, automatically adapts benchmarks to the **current calendar year**, and **continuously improves** via Reinforcement Learning.

---

## 1. Current-Year Auto-Adapting Construction Benchmarks (`backend/app/benchmarks.py`)

Hardcoded pricing tables go stale every year as lumber, concrete, rebar, and skilled trade wages inflate. BuilderCost Studio solves this with a **current-year adaptive benchmark engine**:

- **Reference Baseline**: Anchored to **2026 residential construction cost benchmarks** synthesized from RSMeans Residential Cost Data, NAHB Construction Cost Surveys, Turner & Townsend International Construction Market Survey, and Rider Levett Bucknall (RLB) quarterly cost reports.
- **Automatic Annual Escalation**: At runtime, the engine reads the current calendar year (`datetime.now(timezone.utc).year` — or an optional `target_year` override for forecasting) and applies region-specific compound annual construction escalation rates (`3.2%–4.8%/yr` for North America/Europe/Oceania, `4.5%–6.5%/yr` for emerging markets):

```
adjusted_benchmark(year) = base_2026_usd_per_sqft × (1 + regional_annual_inflation) ^ (year - 2026)
```

- **Live API Inspection**: Query `GET /api/benchmarks?location=Lanham, MD&year=2026` at any time to inspect the active hard-cost USD/sq ft band (Low / Medium / High), soft-cost percentage range, regional escalation rate, and source citations.

### Verified Global Benchmark Coverage

The benchmark registry covers US state/metro/suburban corridors (including Washington D.C. / Prince George's County Maryland, New York, San Francisco Bay Area, Austin, Miami, Chicago, Seattle, Atlanta, Dallas, etc.) and major international construction markets:

- **North America**: United States (state + metro granularity), Canada (Toronto, Vancouver, Montreal, Calgary)
- **Europe**: United Kingdom (London, Regional UK), Germany, France, Netherlands, Spain, Ireland
- **Africa**: Nigeria (Lagos, Abuja), Ghana (Accra), Kenya (Nairobi), South Africa (Johannesburg, Cape Town)
- **Middle East & Asia-Pacific**: UAE (Dubai, Abu Dhabi), Saudi Arabia, India (Mumbai, Bengaluru, Delhi), Singapore, Australia (Sydney, Melbourne), Japan (Tokyo)

### Example Calibration: 9114 Sheridan St., Lanham, MD 20706 (2,291 sq ft)

Using the real approved Prince George's County permit set (`plan26778-2020`, 1,211 sq ft upper + 1,080 sq ft finished lower level = 2,291 sq ft):
- **Permit-Driven Line Items Detected Automatically**: Site grading (`4,750 sq ft` disturbed), poured 8"/10" basement foundation walls, waterproofing + interior drain tile & sump pump, 2x6 framing & engineered joists/trusses, front brick veneer + vinyl siding, mandatory Prince George's County **NFPA 13D residential fire sprinkler system**, Climate Zone 4A HVAC, DPIE building & grading permits, **WSSC** water & sewer tap charges, Maryland-licensed **geotechnical soil certification**, and construction debris dumpsters.
- **Resulting Itemized Totals (2026)**:
  - **Low (Economy)**: ~\$482,000
  - **Medium (Standard)**: ~\$563,500 (~\$214/sq ft hard construction + itemized soft costs, within the \$465k–\$615k Washington D.C. corridor benchmark)
  - **High (Premium)**: ~\$722,800

---

## 2. Multi-Retailer Live Web Pricing & Burdened Trade Labor

1. **Live Online Retailer Queries (`pricing_engine.py`)**:
   - Searches live retailer listings via `ddgs` (plus optional blank-by-default **Brave**, **Serper**, or **Tavily** search API keys) localized to the project country:
     - **US**: Home Depot, Lowe's, Menards, 84 Lumber, Ferguson
     - **UK**: B&Q, Screwfix, Wickes, Travis Perkins
     - **Canada**: Home Depot Canada, RONA, Kent
     - **Australia**: Bunnings, Mitre 10
     - **International**: Local hardware & construction material suppliers + regional baseline fallback
   - Returns clickable retailer quote URLs, matched prices, and transparent source badges (`live_web`, `benchmark_calibrated`, or `regional_baseline`).
2. **Burdened Trade Labor Model (`1.52×`)**:
   - Combines **US Bureau of Labor Statistics (BLS)** occupational trade wages (or international regional trade indices) with a **`1.52×` employer burden multiplier** (payroll taxes, workers' compensation, general liability insurance, supervision, and tools) so labor totals reflect real turnkey contractor pricing rather than bare take-home hourly wages.
3. **Three-Tier Calibration (Low / Medium / High)**:
   - **Low (Economy)**: Builder-grade finishes, stock fixtures, value-engineered assemblies.
   - **Medium (Standard)**: Mid-range architectural spec aligned to regional market median.
   - **High (Premium)**: Custom cabinetry, stone countertops, upgraded MEP/insulation, architectural roofing & glazing.

---

## 3. International Construction Options & Multi-Currency Display

Because residential construction differs dramatically across countries, BuilderCost Studio provides structured dropdowns in **Materials, Systems & Permits**:

- **Wall / Structural Method**: Wood Stick Frame (`2x4`/`2x6`), Concrete Block / Sandcrete & Reinforced Concrete (`RC`) Frame, Clay Brick Cavity Wall, Structural Steel Frame, Insulated Concrete Forms (`ICF`)
- **Structural Reinforcement**: Steel Rebar Rods for Beams, Columns & Slabs (high-yield deformed bars `Y12`/`Y16` + stirrups)
- **Aggregates**: Washed Sharp Sand, Granite / Crushed Gravel Chippings, Cement Bags / Ready-Mix Concrete
- **Ceiling System**: Gypsum Drywall, **POP (Plaster of Paris) Decorative Ceiling**, **Suspended Acoustic / PVC Grid Ceiling**, Exposed Timber
- **Roofing**: Asphalt Architectural Shingles, Long-Span Stone-Coated / Standing-Seam Metal, Clay/Concrete Roof Tiles, Flat Reinforced Concrete Slab
- **Doors & Windows**: Security Steel Entry Doors, Flush/Solid Wood Interior Doors, Double-Glazed uPVC / Aluminum Casement / Low-E Vinyl Windows
- **Plumbing & Water**: Municipal Public Water & Sewer (`WSSC` / City Tap) vs. **Deep Borehole + Overhead Tank + Septic Tank / Soakaway**
- **Electrical & Power**: Standard Grid Service (`200A`) vs. **Hybrid Solar + Lithium Inverter Backup**
- **Permits & Waste**: Municipal Building/Grading Permits, Geotechnical Soil Testing, Utility Connection Fees, and Construction Debris / Dumpster Hauling
- **Independent Display Currency**: Convert any estimate into **30+ currencies** (`USD`, `NGN`, `GBP`, `EUR`, `CAD`, `AUD`, `GHS`, `KES`, `ZAR`, `INR`, `AED`, `JPY`, etc.) while keeping Lean 4 verification mathematically exact in base USD cents.

---

## 4. Continuous Reinforcement Learning Engine (`backend/app/rl_engine.py`)

BuilderCost Studio embeds a lightweight, privacy-preserving **Continuous RL Engine** backed by a local SQLite database in WAL mode (`backend/data/rl_memory.db` — ignored by Git so personal project telemetry never leaves your computer):

```mermaid
flowchart LR
    A["New Blueprint & Location"] --> B["UCB1 Strategy Bandit<br/>(Selects Best Extraction Policy)"]
    B --> C["Experience Replay Retriever<br/>(Injects Top High-Reward Lessons)"]
    C --> D["AI Extraction + Pricing +<br/>Lean 4 Formal Verification"]
    D --> E["RLVR Reward Signal<br/>(Lean Proof + Benchmark Fit +<br/>User Actual-Cost Feedback)"]
    E --> F["TD(0) Regional Price Calibrator<br/>(Bounded ±25% Learned Multiplier)"]
    F --> A
    E --> B
    E --> C
```

### Four Online Learning Loops

1. **UCB1 Extraction Strategy Bandit**:
   - Tracks reward statistics across extraction prompt/pipeline strategies (e.g., `structured_csi_vision`, `permit_spec_guided`, `dense_takeoff_cot`) and uses Upper Confidence Bound (`UCB1`) exploration-exploitation to automatically pick the highest-performing strategy for each diagram type.
2. **Experience-Replay Prompt Lessons**:
   - Stores distilled lessons from past high-reward and corrected extractions (e.g., recurring missed components or room-count cues) and injects the highest-value lessons into Stage 1/2 prompts.
3. **TD(0) Online Regional Pricing Calibration**:
   - Maintains a learned calibration factor per `(region_key, building_type, construction_method)` updated via Temporal-Difference `TD(0)` whenever a user submits an actual contractor bid or verified benchmark delta via `POST /api/rl/feedback` (bounded strictly within `[0.75, 1.25]` to prevent runaway drift).
4. **RLVR (Reinforcement Learning with Verifiable Rewards) & JSONL Export**:
   - Automatically rewards every run using objective formal signals (Lean 4 pass rate, CSI coverage completeness, benchmark alignment, room-code confidence) plus human feedback.
   - Export all recorded trajectories anytime via `GET /api/rl/export` in standard **JSONL** format for offline fine-tuning (GRPO / DPO / SFT).
