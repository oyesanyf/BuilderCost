//! Construction build specification overrides & RSMeans/NAHB 15-category takeoff
//! reconciliation. Mirrors `backend/app/build_spec.py` line-by-line.

use std::collections::HashSet;

use crate::estimator::{PricedLabor, PricedMaterial, round_dp};
use crate::schemas::{
    BuildSpecOptions, DEFAULT_RENOVATION_EXISTING_STRUCTURES, ExtractedComponentSpec,
    ExtractedDiagramData, ExtractedLaborHint, LocationResponse, PermitSpecsDetected,
    PricingSource, ScopeOfWorkAnalysis, existing_structure_label, normalize_existing_structures,
};

const MASONRY_DOMINANT_COUNTRIES: &[&str] = &[
    "NG", "GH", "KE", "ZA", "TZ", "UG", "RW", "EG", "MA", "SN", "CI", "CM", "IN", "PK", "BD", "PH",
    "VN", "TH", "ID", "MY", "CN", "MX", "BR", "CO", "AR", "CL", "JM", "TT", "AE", "SA", "IL", "TR",
    "ES", "IT", "PT", "DE", "FR", "NL", "BE", "PL", "GB", "IE",
];

const TROPICAL_INTL_COUNTRIES: &[&str] = &[
    "NG", "GH", "KE", "TZ", "UG", "RW", "SN", "CI", "CM", "JM", "TT", "PH", "IN",
];

const SQM_TO_SQFT: f64 = 10.7639;

pub fn has_explicit_spec_choices(spec: Option<&BuildSpecOptions>) -> bool {
    let Some(s) = spec else {
        return false;
    };
    if s.project_scope == "renovation"
        || !s.existing_structures.is_empty()
        || !s.scope_of_work.trim().is_empty()
    {
        return true;
    }
    let dropdowns = [
        s.structure_type.as_str(),
        s.rebar_spec.as_str(),
        s.ceiling_type.as_str(),
        s.roofing_type.as_str(),
        s.doors_type.as_str(),
        s.windows_type.as_str(),
        s.plumbing_type.as_str(),
        s.electrical_type.as_str(),
        s.permit_scope.as_str(),
        s.debris_scope.as_str(),
    ];
    if dropdowns.iter().any(|&v| v != "auto") {
        return true;
    }
    if s.override_area.is_some_and(|a| a > 0.0) {
        return true;
    }
    if s.override_stories.is_some_and(|st| st >= 1) {
        return true;
    }
    false
}

pub fn resolve_build_spec(
    spec: &BuildSpecOptions,
    location: &LocationResponse,
) -> BuildSpecOptions {
    let cc = if location.country_code.is_empty() {
        "US".to_string()
    } else {
        location.country_code.to_uppercase()
    };
    let is_masonry_region = MASONRY_DOMINANT_COUNTRIES.contains(&cc.as_str());
    let is_tropical_intl = TROPICAL_INTL_COUNTRIES.contains(&cc.as_str());

    let structure = if spec.structure_type == "auto" {
        if is_masonry_region {
            "cement_block_rc"
        } else {
            "wood_frame"
        }
    } else {
        spec.structure_type.as_str()
    };

    let rebar = if spec.rebar_spec == "auto" {
        if matches!(structure, "cement_block_rc" | "clay_brick_rc" | "steel_frame") {
            "standard_rc_beams"
        } else {
            "foundation_only"
        }
    } else {
        spec.rebar_spec.as_str()
    };

    let ceiling = if spec.ceiling_type == "auto" {
        if is_tropical_intl {
            "pop_ceiling"
        } else {
            "drywall_ceiling"
        }
    } else {
        spec.ceiling_type.as_str()
    };

    let roofing = if spec.roofing_type == "auto" {
        if is_tropical_intl {
            "longspan_aluminum"
        } else if matches!(cc.as_str(), "GB" | "DE" | "FR" | "ES" | "IT") {
            "clay_concrete_tile"
        } else {
            "asphalt_shingles"
        }
    } else {
        spec.roofing_type.as_str()
    };

    let doors = if spec.doors_type == "auto" {
        if is_tropical_intl {
            "security_steel_flush"
        } else {
            "standard_composite"
        }
    } else {
        spec.doors_type.as_str()
    };

    let windows = if spec.windows_type == "auto" {
        if is_tropical_intl {
            "aluminum_casement"
        } else {
            "vinyl_double_pane"
        }
    } else {
        spec.windows_type.as_str()
    };

    let plumbing = if spec.plumbing_type == "auto" {
        if matches!(cc.as_str(), "NG" | "GH" | "KE" | "TZ" | "UG" | "RW") {
            "borehole_tank_septic"
        } else {
            "standard_concealed"
        }
    } else {
        spec.plumbing_type.as_str()
    };

    let electrical = if spec.electrical_type == "auto" {
        if matches!(cc.as_str(), "NG" | "GH" | "KE" | "ZA") {
            "solar_inverter_ready"
        } else {
            "standard_conduit"
        }
    } else {
        spec.electrical_type.as_str()
    };

    let permit_scope = if spec.permit_scope == "auto" {
        "full_permits"
    } else {
        spec.permit_scope.as_str()
    };

    let debris_scope = if spec.debris_scope == "auto" {
        "full_debris_haul"
    } else {
        spec.debris_scope.as_str()
    };

    let project_scope = if spec.project_scope == "renovation" {
        "renovation"
    } else {
        "new_build"
    };
    let existing_structures = normalize_existing_structures(project_scope, &spec.existing_structures);

    BuildSpecOptions {
        display_currency: location.currency_code.clone(),
        project_scope: project_scope.to_string(),
        existing_structures,
        scope_of_work: spec.scope_of_work.trim().to_string(),
        structure_type: structure.to_string(),
        rebar_spec: rebar.to_string(),
        ceiling_type: ceiling.to_string(),
        roofing_type: roofing.to_string(),
        doors_type: doors.to_string(),
        windows_type: windows.to_string(),
        plumbing_type: plumbing.to_string(),
        electrical_type: electrical.to_string(),
        permit_scope: permit_scope.to_string(),
        debris_scope: debris_scope.to_string(),
        override_area: spec.override_area,
        override_area_unit: spec.override_area_unit.clone(),
        override_stories: spec.override_stories,
    }
}

pub fn format_build_spec_prompt_notes(spec: Option<&BuildSpecOptions>) -> String {
    if !has_explicit_spec_choices(spec) {
        return String::new();
    }
    let Some(s) = spec else {
        return String::new();
    };
    let mut lines = vec![
        "Developer-Selected Construction Specifications (honor these materials/systems):"
            .to_string(),
    ];
    if s.project_scope == "renovation" {
        let existing = normalize_existing_structures("renovation", &s.existing_structures);
        let labels: Vec<&str> = existing.iter().map(|k| existing_structure_label(k)).collect();
        lines.push(format!(
            "- Project Scope: RENOVATION / REMODEL (Major existing structures ALREADY IN PLACE: {}). Do NOT price new construction of these existing structures; focus on interior remodeling, finishes, MEP updates, and selective demolition.",
            labels.join(", ")
        ));
    }
    if !s.scope_of_work.trim().is_empty() {
        let sw: String = s.scope_of_work.trim().chars().take(1200).collect();
        lines.push(format!(
            "- Explicit Scope of Work (reconcile against the architectural plan):\n  {sw}"
        ));
    }
    if s.structure_type != "auto" {
        lines.push(format!("- Wall / Structure System: {}", s.structure_type));
    }
    if s.rebar_spec != "auto" {
        lines.push(format!(
            "- Beams, Columns & Slab Reinforcement Rods: {}",
            s.rebar_spec
        ));
    }
    if s.ceiling_type != "auto" {
        lines.push(format!("- Ceiling System: {}", s.ceiling_type));
    }
    if s.roofing_type != "auto" {
        lines.push(format!("- Roofing System: {}", s.roofing_type));
    }
    if s.doors_type != "auto" {
        lines.push(format!("- Doors Spec: {}", s.doors_type));
    }
    if s.windows_type != "auto" {
        lines.push(format!("- Windows Spec: {}", s.windows_type));
    }
    if s.plumbing_type != "auto" {
        lines.push(format!("- Plumbing Scope: {}", s.plumbing_type));
    }
    if s.electrical_type != "auto" {
        lines.push(format!("- Electrical Scope: {}", s.electrical_type));
    }
    if s.permit_scope != "auto" {
        lines.push(format!("- Permits & Approvals: {}", s.permit_scope));
    }
    if s.debris_scope != "auto" {
        lines.push(format!(
            "- Debris Collection & Waste Hauling: {}",
            s.debris_scope
        ));
    }
    if let Some(area) = s.override_area.filter(|&a| a > 0.0) {
        let sqft = if s.override_area_unit == "sq_m" {
            area * SQM_TO_SQFT
        } else {
            area
        };
        lines.push(format!(
            "- Target Conditioned Area: {} sq ft ({} {})",
            round_dp(sqft, 1),
            area,
            s.override_area_unit
        ));
    }
    if let Some(stories) = s.override_stories.filter(|&st| st >= 1) {
        lines.push(format!("- Number of Floors / Stories: {stories}"));
    }
    lines.join("\n")
}

fn replace_categories(
    comps: Vec<ExtractedComponentSpec>,
    drop_categories: &[&str],
    additions: Vec<ExtractedComponentSpec>,
    drop_name_keywords: &[&str],
    protected_categories: &HashSet<&'static str>,
) -> Vec<ExtractedComponentSpec> {
    let mut kept = Vec::with_capacity(comps.len() + additions.len());
    for c in comps {
        if drop_categories.contains(&c.category.as_str()) {
            continue;
        }
        if !protected_categories.contains(c.category.as_str()) && !drop_name_keywords.is_empty() {
            let low = c.name.to_lowercase();
            if drop_name_keywords.iter().any(|k| low.contains(k)) {
                continue;
            }
        }
        kept.push(c);
    }
    kept.extend(additions);
    kept
}

fn build_structure_items(
    resolved: &BuildSpecOptions,
    cond: f64,
    foot: f64,
    stories: i64,
) -> Vec<ExtractedComponentSpec> {
    let is_multi_deck = stories >= 2 || resolved.rebar_spec == "heavy_suspended_slab";

    if matches!(
        resolved.structure_type.as_str(),
        "cement_block_rc" | "clay_brick_rc"
    ) {
        let cement_bags = round_dp(cond * if is_multi_deck { 0.58 } else { 0.44 }, 0).max(120.0);
        let wall_units = round_dp(
            cond * if resolved.structure_type == "cement_block_rc" {
                3.1
            } else {
                7.2
            },
            0,
        )
        .max(1200.0);
        let wall_name = if resolved.structure_type == "cement_block_rc" {
            "Sandcrete / Concrete Masonry Blocks (9-in & 6-in)"
        } else {
            "Fired Clay Structural Bricks"
        };
        let rebar_factor = if resolved.rebar_spec == "heavy_suspended_slab" {
            0.19
        } else if is_multi_deck {
            0.145
        } else {
            0.095
        };
        let rebar_rods = round_dp(cond * rebar_factor, 0).max(70.0);
        let gravel_tonnes = round_dp(cond * if is_multi_deck { 0.052 } else { 0.038 }, 1).max(18.0);
        let sand_tonnes = round_dp(cond * if is_multi_deck { 0.072 } else { 0.055 }, 1).max(24.0);
        let formwork_sqft = round_dp(foot * if is_multi_deck { 1.55 } else { 0.70 }, 0).max(350.0);

        return vec![
            ExtractedComponentSpec {
                name: "Portland Cement (50kg Bags — Footings, RC Frame, Mortar & Plaster)".to_string(),
                category: "masonry_concrete".to_string(),
                specification: "Grade 42.5N Portland cement for foundation, columns, beams, blockwork & plastering".to_string(),
                quantity: cement_bags,
                unit: "50kg_bag".to_string(),
            },
            ExtractedComponentSpec {
                name: wall_name.to_string(),
                category: "masonry_concrete".to_string(),
                specification: "Load-bearing exterior & interior masonry partition walls".to_string(),
                quantity: wall_units,
                unit: "block".to_string(),
            },
            ExtractedComponentSpec {
                name: "High-Tensile Steel Reinforcement Rods (Rebar for Beams, Columns & Slab)".to_string(),
                category: "masonry_concrete".to_string(),
                specification: if resolved.rebar_spec != "foundation_only" {
                    "16mm & 12mm high-tensile main bars + 10mm/8mm stirrups & binding wire (12m lengths)".to_string()
                } else {
                    "12mm foundation footing & ground-beam rebar rods (12m lengths)".to_string()
                },
                quantity: rebar_rods,
                unit: "12m_rod".to_string(),
            },
            ExtractedComponentSpec {
                name: "Crushed Granite / Gravel Aggregate (3/4-in Concrete Stone)".to_string(),
                category: "masonry_concrete".to_string(),
                specification: "Washed granite chippings for footings, beams, columns & floor slabs".to_string(),
                quantity: gravel_tonnes,
                unit: "tonne".to_string(),
            },
            ExtractedComponentSpec {
                name: "Sharp Concrete Sand & Fine Plastering Sand".to_string(),
                category: "masonry_concrete".to_string(),
                specification: "Washed sharp river sand for concrete/block mortar + soft plaster sand".to_string(),
                quantity: sand_tonnes,
                unit: "tonne".to_string(),
            },
            ExtractedComponentSpec {
                name: "Timber Formwork, Shuttering Boards & Props (Beams & Decking)".to_string(),
                category: "framing".to_string(),
                specification: "Marine plywood / formwork planks & steel/bamboo props for RC beams and slabs".to_string(),
                quantity: formwork_sqft,
                unit: "sq_ft".to_string(),
            },
        ];
    }

    if resolved.structure_type == "steel_frame" {
        let concrete_cy = round_dp(foot * 0.044, 1).max(28.0);
        let rebar_rods = round_dp(cond * 0.095, 0).max(65.0);
        let gravel_tonnes = round_dp(foot * 0.036, 1).max(18.0);
        let sand_tonnes = round_dp(foot * 0.025, 1).max(14.0);
        let steel_sqft = round_dp(cond, 0).max(300.0);
        return vec![
            ExtractedComponentSpec {
                name: "Ready-Mix Concrete Footings, Foundation Walls & Slab (4000 PSI)".to_string(),
                category: "foundation".to_string(),
                specification: "Reinforced foundation footings, stem walls, waterproofing & slab-on-grade".to_string(),
                quantity: concrete_cy,
                unit: "cu_yd".to_string(),
            },
            ExtractedComponentSpec {
                name: "Steel Reinforcement Rods (Rebar for Footings, Beams & Anchor Bolts)".to_string(),
                category: "masonry_concrete".to_string(),
                specification: "16mm/12mm deformed rebar rods (12m lengths) & foundation anchors".to_string(),
                quantity: rebar_rods,
                unit: "12m_rod".to_string(),
            },
            ExtractedComponentSpec {
                name: "Crushed Gravel Sub-Base & Bedding Sand".to_string(),
                category: "masonry_concrete".to_string(),
                specification: "Compacted crushed stone & sharp concrete sand".to_string(),
                quantity: round_dp(gravel_tonnes + sand_tonnes, 1),
                unit: "tonne".to_string(),
            },
            ExtractedComponentSpec {
                name: "Structural Steel I-Beams, Columns & Metal Decking".to_string(),
                category: "framing".to_string(),
                specification: "A992 structural steel frame members, bracing + galvanized floor/roof decking".to_string(),
                quantity: steel_sqft,
                unit: "sq_ft".to_string(),
            },
        ];
    }

    let concrete_cy = round_dp(foot * if stories >= 2 { 0.058 } else { 0.044 }, 1).max(28.0);
    let rebar_rods = round_dp(foot * if stories >= 2 { 0.062 } else { 0.042 }, 0).max(45.0);
    let gravel_tonnes = round_dp(foot * 0.036, 1).max(18.0);
    let sand_tonnes = round_dp(foot * 0.020, 1).max(12.0);
    vec![
        ExtractedComponentSpec {
            name: "Concrete Footings, 8-in/10-in Poured Foundation Walls & 4000 PSI Slab".to_string(),
            category: "foundation".to_string(),
            specification: "Excavated reinforced footings, poured concrete basement/stem walls, concrete ledge & slab".to_string(),
            quantity: concrete_cy,
            unit: "cu_yd".to_string(),
        },
        ExtractedComponentSpec {
            name: "Foundation Waterproofing, Interior Perimeter Drain Tile & Sump Pump".to_string(),
            category: "foundation".to_string(),
            specification: "Exterior damp-proofing membrane, interior footing drain tile, gravel bed & sump crock/pump".to_string(),
            quantity: 1.0,
            unit: "waterproof_pkg".to_string(),
        },
        ExtractedComponentSpec {
            name: "Foundation & Grade-Beam Steel Rebar Rods (#4/#5 / 12mm–16mm)".to_string(),
            category: "masonry_concrete".to_string(),
            specification: "Deformed steel reinforcement bars for footings, foundation walls, piers & slab mesh".to_string(),
            quantity: rebar_rods,
            unit: "12m_rod".to_string(),
        },
        ExtractedComponentSpec {
            name: "Crushed Gravel Sub-Base, Perimeter Drain Stone & Bedding Sand".to_string(),
            category: "masonry_concrete".to_string(),
            specification: "Washed #57 crushed stone drainage base under slab & foundation drains + concrete sand".to_string(),
            quantity: round_dp(gravel_tonnes + sand_tonnes, 1),
            unit: "tonne".to_string(),
        },
        ExtractedComponentSpec {
            name: "Complete 2x6 Wood Framing Lumber, Engineered Floor Joists, Roof Trusses & OSB Sheathing".to_string(),
            category: "framing".to_string(),
            specification: "Kiln-dried 2x6 exterior & 2x4 interior framing, engineered I-joists, prefabricated roof trusses & 7/16-in OSB sheathing".to_string(),
            quantity: round_dp(cond, 0),
            unit: "framing_sqft".to_string(),
        },
    ]
}

fn build_ceiling_items(resolved: &BuildSpecOptions, cond: f64) -> Vec<ExtractedComponentSpec> {
    let ceil_area = round_dp(cond * 0.96, 0).max(150.0);
    match resolved.ceiling_type.as_str() {
        "pop_ceiling" => vec![ExtractedComponentSpec {
            name: "POP (Plaster of Paris) Decorative Cast Ceiling".to_string(),
            category: "ceiling".to_string(),
            specification: "Casting POP bags, hemp fiber, recessed cove moldings, cornices & wall screeding".to_string(),
            quantity: ceil_area,
            unit: "sq_ft".to_string(),
        }],
        "suspended_grid" => vec![ExtractedComponentSpec {
            name: "Suspended Acoustic / Gypsum Grid Ceiling System".to_string(),
            category: "ceiling".to_string(),
            specification: "Galvanized T-bar suspension grid, hanger wires & moisture-resistant ceiling tiles".to_string(),
            quantity: ceil_area,
            unit: "sq_ft".to_string(),
        }],
        "pop_and_suspended" => {
            let pop_area = round_dp(ceil_area * 0.55, 0);
            let susp_area = round_dp(ceil_area - pop_area, 0).max(50.0);
            vec![
                ExtractedComponentSpec {
                    name: "POP (Plaster of Paris) Ceiling — Living, Dining & Primary Suite".to_string(),
                    category: "ceiling".to_string(),
                    specification: "Custom cast POP recessed ceiling with LED cove trim & fiber reinforcement".to_string(),
                    quantity: pop_area,
                    unit: "sq_ft".to_string(),
                },
                ExtractedComponentSpec {
                    name: "Suspended Grid Ceiling — Bedrooms, Baths & Corridors".to_string(),
                    category: "ceiling".to_string(),
                    specification: "Suspended gypsum/acoustic ceiling grid tiles with galvanized runners".to_string(),
                    quantity: susp_area,
                    unit: "sq_ft".to_string(),
                },
            ]
        }
        "pvc_ceiling" => vec![ExtractedComponentSpec {
            name: "PVC Interlocking Ceiling Panels & Timber Battens".to_string(),
            category: "ceiling".to_string(),
            specification: "Waterproof PVC ceiling boards, edge trims & treated wood noggins".to_string(),
            quantity: ceil_area,
            unit: "sq_ft".to_string(),
        }],
        _ => vec![ExtractedComponentSpec {
            name: "Gypsum Plasterboard / Drywall Ceiling Assembly (5/8-in Fire-Rated)".to_string(),
            category: "ceiling".to_string(),
            specification: "5/8-in ceiling drywall, corner bead, tape, Level-4 joint compound & primer".to_string(),
            quantity: ceil_area,
            unit: "sq_ft".to_string(),
        }],
    }
}

fn build_roofing_items(resolved: &BuildSpecOptions, foot: f64) -> Vec<ExtractedComponentSpec> {
    let roof_sqft = round_dp(foot * 1.30, 0).max(250.0);
    let roof_squares = round_dp(roof_sqft / 100.0, 1).max(5.0);
    match resolved.roofing_type.as_str() {
        "longspan_aluminum" => vec![ExtractedComponentSpec {
            name: "Long-Span Aluminum / Stone-Coated Steel Roofing & Trusses".to_string(),
            category: "roofing".to_string(),
            specification: "0.55mm oven-baked aluminum / Gerard stone-coated sheets, ridge caps & hardwood/steel trusses".to_string(),
            quantity: roof_sqft,
            unit: "sq_ft".to_string(),
        }],
        "standing_seam_metal" => vec![ExtractedComponentSpec {
            name: "Standing Seam Architectural Metal Roof System".to_string(),
            category: "roofing".to_string(),
            specification: "24-gauge Kynar-coated standing seam panels, synthetic underlayment & flashing".to_string(),
            quantity: roof_sqft,
            unit: "sq_ft".to_string(),
        }],
        "clay_concrete_tile" => vec![ExtractedComponentSpec {
            name: "Interlocking Clay / Concrete Roof Tiles & Battens".to_string(),
            category: "roofing".to_string(),
            specification: "Heavy-duty clay/concrete roof tiles, waterproof membrane & treated battens".to_string(),
            quantity: roof_sqft,
            unit: "sq_ft".to_string(),
        }],
        "flat_concrete_roof" => vec![ExtractedComponentSpec {
            name: "Flat Reinforced Concrete Roof Slab & Bitumen Waterproofing".to_string(),
            category: "roofing".to_string(),
            specification: "Screed-to-fall roof deck, torch-on waterproofing membrane, parapet flashing & roof drains".to_string(),
            quantity: roof_sqft,
            unit: "sq_ft".to_string(),
        }],
        _ => vec![ExtractedComponentSpec {
            name: "Architectural Asphalt Shingle Roof System (30-Yr Laminated, Underlayment & Gutters)".to_string(),
            category: "roofing".to_string(),
            specification: "Class-A laminated shingles, ice & water shield, synthetic underlayment, drip edge, ridge vent & seamless gutters".to_string(),
            quantity: roof_squares,
            unit: "roof_square".to_string(),
        }],
    }
}

fn build_openings_items(resolved: &BuildSpecOptions, cond: f64) -> Vec<ExtractedComponentSpec> {
    let est_windows = round_dp(cond / 145.0, 0).max(8.0);
    let est_doors = round_dp(cond / 155.0, 0).max(8.0);
    let ext_doors = round_dp(est_doors * 0.22, 0).clamp(2.0, 4.0);
    let int_doors = (est_doors - ext_doors).max(5.0);

    let (d_name, d_spec) = match resolved.doors_type.as_str() {
        "security_steel_flush" => (
            "Armored Steel Security Exterior & Veneered Flush Interior Doors",
            "Multi-point lock armored steel entry doors + veneered flush interior doors, frames & hardware",
        ),
        "hardwood_panel" => (
            "Solid Hardwood / Mahogany Panel Doors & Frames",
            "Seasoned solid hardwood paneled doors, frames, mortise locks & architectural hardware",
        ),
        "aluminum_glass" => (
            "Architectural Aluminum & Tempered Glass Doors",
            "Powder-coated thermal aluminum sliding/pivot doors with laminated safety glass",
        ),
        _ => (
            "Insulated Entry, Patio/Garage & Solid-Core Interior Doors + Hardware",
            "Pre-hung insulated fiberglass entry, sliding patio/garage door + solid-core interior doors & locksets",
        ),
    };

    let (w_name, w_spec) = match resolved.windows_type.as_str() {
        "aluminum_casement" => (
            "Powder-Coated Aluminum Casement / Sliding Windows",
            "Anodized/powder-coated aluminum frames, tinted reflective glass, fly screens & security bars",
        ),
        "thermal_clad_wood" => (
            "Thermal-Break Aluminum / Clad Wood Architectural Windows",
            "Low-E argon-filled architectural casement & picture windows",
        ),
        _ => (
            "Energy Star Double-Pane Low-E Vinyl (uPVC) Windows",
            "Double-glazed argon-filled Low-E insulated windows with flashing & exterior trim",
        ),
    };

    vec![
        ExtractedComponentSpec {
            name: w_name.to_string(),
            category: "windows_doors".to_string(),
            specification: w_spec.to_string(),
            quantity: est_windows,
            unit: "window".to_string(),
        },
        ExtractedComponentSpec {
            name: d_name.to_string(),
            category: "windows_doors".to_string(),
            specification: format!(
                "{} exterior + {} interior — {}",
                ext_doors as i64, int_doors as i64, d_spec
            ),
            quantity: est_doors,
            unit: "door".to_string(),
        },
    ]
}

fn build_plumbing_items(
    resolved: &BuildSpecOptions,
    cond: f64,
    include_fire_sprinkler: bool,
) -> Vec<ExtractedComponentSpec> {
    let fixture_assemblies = round_dp(cond / 250.0, 0).max(7.0);
    let mut items = match resolved.plumbing_type.as_str() {
        "borehole_tank_septic" => vec![
            ExtractedComponentSpec {
                name: "Concealed PPR/PVC Plumbing Rough-In, Sanitary Fixtures & Water Heaters".to_string(),
                category: "plumbing".to_string(),
                specification: "Pressure PPR hot/cold supply, PVC waste/soil pipes, WC suites, mixers, vanities & heaters".to_string(),
                quantity: fixture_assemblies,
                unit: "fixture_assembly".to_string(),
            },
            ExtractedComponentSpec {
                name: "Borehole Drilling, Submersible Pump, Overhead Tank & Septic/Soakaway".to_string(),
                category: "plumbing".to_string(),
                specification: "Complete independent water supply (borehole, stanchion, tank, pump) + septic tank & soakaway pit".to_string(),
                quantity: 1.0,
                unit: "borehole_system".to_string(),
            },
        ],
        "premium_copper_tankless" => vec![ExtractedComponentSpec {
            name: "Premium Copper / PEX-A Plumbing, Tankless Heater & Designer Bath/Kitchen Fixtures".to_string(),
            category: "plumbing".to_string(),
            specification: "Manifold PEX-A/copper supply, DWV piping, tankless water heater, tiled showers & architectural fixtures".to_string(),
            quantity: fixture_assemblies,
            unit: "fixture_assembly".to_string(),
        }],
        _ => vec![ExtractedComponentSpec {
            name: "Complete PEX / PVC Plumbing Rough-In, Water Heater, Bath & Kitchen Fixtures".to_string(),
            category: "plumbing".to_string(),
            specification: "Whole-house supply manifold, DWV vent/waste piping, water heater, 3-bath/kitchen/laundry rough-in & trim".to_string(),
            quantity: fixture_assemblies,
            unit: "fixture_assembly".to_string(),
        }],
    };

    if include_fire_sprinkler {
        items.push(ExtractedComponentSpec {
            name: "Mandatory NFPA 13D Automatic Residential Fire Sprinkler System".to_string(),
            category: "plumbing".to_string(),
            specification: "CPVC/PEX fire sprinkler piping, recessed concealed heads, riser valve, backflow preventer & hydraulic calc".to_string(),
            quantity: round_dp(cond, 0),
            unit: "sprinkler_sqft".to_string(),
        });
    }
    items
}

fn build_electrical_items(resolved: &BuildSpecOptions, cond: f64) -> Vec<ExtractedComponentSpec> {
    match resolved.electrical_type.as_str() {
        "solar_inverter_ready" => vec![
            ExtractedComponentSpec {
                name: "Concealed Conduit Wiring, Distribution Board & Recessed LED Lighting Package".to_string(),
                category: "electrical".to_string(),
                specification: "PVC conduit, copper armored cable, MCB distribution panel, earthing, switches, sockets & fixtures".to_string(),
                quantity: round_dp(cond, 0),
                unit: "elec_sqft".to_string(),
            },
            ExtractedComponentSpec {
                name: "Solar / Hybrid Inverter Backup Pre-Wire, Changeover & Surge Protection".to_string(),
                category: "electrical".to_string(),
                specification: "Dedicated inverter sub-circuit, automatic changeover switch, solar roof conduit & earthing rod".to_string(),
                quantity: 1.0,
                unit: "solar_prewire".to_string(),
            },
        ],
        "smart_three_phase" => vec![ExtractedComponentSpec {
            name: "3-Phase 200A Panel, Copper Conduit Wiring, Smart Switches & LED Lighting Package".to_string(),
            category: "electrical".to_string(),
            specification: "3-phase load center, whole-house surge arrestor, CAT6/smart dimmers & architectural LED fixtures".to_string(),
            quantity: round_dp(cond, 0),
            unit: "elec_sqft".to_string(),
        }],
        _ => vec![ExtractedComponentSpec {
            name: "Complete Electrical Package — 200A Main Panel, Copper Wiring, Breakers & Lighting".to_string(),
            category: "electrical".to_string(),
            specification: "200A service entrance & panel, copper NM-B/conduit rough-in, AFCI/GFCI breakers, smoke alarms & LED fixtures".to_string(),
            quantity: round_dp(cond, 0),
            unit: "elec_sqft".to_string(),
        }],
    }
}

fn build_permit_items(
    resolved: &BuildSpecOptions,
    cond: f64,
    permit_specs: Option<&PermitSpecsDetected>,
) -> Vec<ExtractedComponentSpec> {
    if resolved.permit_scope == "none" {
        return Vec::new();
    }
    let size_factor = round_dp(cond / 2000.0, 2).max(1.0);
    let mut items = vec![ExtractedComponentSpec {
        name: "County Building & Grading Permits, Architectural Plan Review & DPIE Fees".to_string(),
        category: "permits_approvals".to_string(),
        specification: "Municipal/county plan check, structural stamping, zoning clearance & building/grading permits".to_string(),
        quantity: size_factor,
        unit: "permit_pkg".to_string(),
    }];
    if resolved.permit_scope == "full_permits" {
        let has_wssc = permit_specs.is_some_and(|p| p.has_wssc_or_public_utility_tap);
        let has_geo = permit_specs.is_some_and(|p| p.has_geotech_certification);
        items.push(ExtractedComponentSpec {
            name: if has_wssc {
                "Public Water & Sewer Connection Charges (WSSC Utility Tap & Hookup)"
            } else {
                "Municipal Water, Sewer & Utility Connection Tap Fees"
            }
            .to_string(),
            category: "permits_approvals".to_string(),
            specification: "System development / water & sewer connection tap charges, meter set & utility hookup permits".to_string(),
            quantity: size_factor,
            unit: "utility_tap_pkg".to_string(),
        });
        items.push(ExtractedComponentSpec {
            name: if has_geo {
                "Licensed Geotechnical Engineer Soil Testing, Footing Certification & Stage Inspections"
            } else {
                "Stage Code Inspections, Soil Bearing / Geotech Testing & Stormwater Review"
            }
            .to_string(),
            category: "permits_approvals".to_string(),
            specification: "Licensed soils engineer bearing-capacity testing/certification letter, SWM & MEP/structural inspections".to_string(),
            quantity: size_factor,
            unit: "geotech_pkg".to_string(),
        });
    }
    items
}

fn build_debris_items(resolved: &BuildSpecOptions, cond: f64, foot: f64) -> Vec<ExtractedComponentSpec> {
    if resolved.debris_scope == "none" {
        return Vec::new();
    }
    let debris_loads = (cond / 550.0).ceil().max(3.0);
    let mut items = vec![ExtractedComponentSpec {
        name: "Construction Debris Collection, Roll-Off Dumpster / Skip Hire & Waste Hauling".to_string(),
        category: "debris_waste".to_string(),
        specification: "30-yard roll-off dumpster rentals, timber/masonry rubble hauling & approved landfill tipping fees".to_string(),
        quantity: debris_loads,
        unit: "debris_load".to_string(),
    }];
    if resolved.debris_scope == "full_debris_haul" {
        let clear_loads = (foot / 800.0).ceil().max(2.0);
        items.push(ExtractedComponentSpec {
            name: "Site Clearing, Excavation Spoil Haulage & Final Post-Build Cleanout".to_string(),
            category: "debris_waste".to_string(),
            specification: "Lot clearing, excess footing/basement spoil tipper haulage & broom-clean handover cleanup".to_string(),
            quantity: clear_loads,
            unit: "debris_load".to_string(),
        });
    }
    items
}

pub fn reconcile_labor_trades(
    existing_labor: &[ExtractedLaborHint],
    resolved: &BuildSpecOptions,
    cond: f64,
    include_fire_sprinkler: bool,
) -> Vec<ExtractedLaborHint> {
    let is_masonry = matches!(
        resolved.structure_type.as_str(),
        "cement_block_rc" | "clay_brick_rc"
    );
    let is_special_ceiling = matches!(
        resolved.ceiling_type.as_str(),
        "pop_ceiling" | "suspended_grid" | "pop_and_suspended"
    );

    let mut canonical_trades: Vec<(&str, &[&str], f64)> = vec![
        (
            "Site Excavation, Grading & Silt/Sediment Control",
            &["excavat", "site", "grading"],
            round_dp(cond * 0.068, 1).max(48.0),
        ),
        (
            if is_masonry {
                "Masonry, Blockwork, Concrete Foundation & Steel Rebar Fixing"
            } else {
                "Concrete Foundation, Basement Walls, Footings & Rebar"
            },
            &["concrete", "foundation", "masonry", "blockwork", "rebar"],
            round_dp(cond * if is_masonry { 0.22 } else { 0.120 }, 1).max(90.0),
        ),
        (
            if is_masonry {
                "Formwork Carpentry, Roof Trusses & Timber Framing"
            } else {
                "Rough Carpentry, Structural Framing, Trusses & Sheathing"
            },
            &["framing", "carpentry", "framer", "formwork"],
            round_dp(cond * if is_masonry { 0.13 } else { 0.235 }, 1).max(105.0),
        ),
        (
            "Roofing, Brick Veneer / Siding & Exterior Envelope",
            &["roof", "siding", "exterior", "brick"],
            round_dp(cond * 0.112, 1).max(72.0),
        ),
        (
            "Plumbing Rough-In, DWV & 3-Bath / Kitchen Trim-Out",
            &["plumb"],
            round_dp(cond * 0.088, 1).max(60.0),
        ),
        (
            "Electrical Rough-In, 200A Service Panel & Lighting Trim",
            &["electr"],
            round_dp(cond * 0.092, 1).max(65.0),
        ),
        (
            "HVAC Ductwork & Climate-Zone Equipment Installation",
            &["hvac", "mechanical"],
            round_dp(cond * 0.060, 1).max(48.0),
        ),
        (
            if is_special_ceiling {
                "POP / Suspended Ceiling, Insulation & Wall Plastering"
            } else {
                "Insulation, Drywall Hanging, Taping & Ceiling Finish"
            },
            &["ceiling", "pop", "drywall", "insulation", "plaster"],
            round_dp(cond * 0.120, 1).max(80.0),
        ),
        (
            "Interior Cabinetry, Flooring, Doors, Trim, Stairs & Painting",
            &["interior", "trim", "cabinet", "floor", "paint", "finish"],
            round_dp(cond * 0.132, 1).max(90.0),
        ),
        (
            "Debris Hauling, Site Safety & Final Cleanout",
            &["debris", "cleanout", "waste"],
            round_dp(cond * 0.032, 1).max(26.0),
        ),
    ];

    if include_fire_sprinkler {
        canonical_trades.insert(
            5,
            (
                "NFPA 13D Fire Sprinkler Piping & Head Installation",
                &["sprinkler", "fire"],
                round_dp(cond * 0.028, 1).max(32.0),
            ),
        );
    }

    let mut reconciled = Vec::with_capacity(canonical_trades.len());
    for (trade_name, keywords, baseline_hours) in canonical_trades {
        let mut matched_hours = 0.0_f64;
        for h in existing_labor {
            let low = h.trade.to_lowercase();
            if keywords.iter().any(|k| low.contains(k)) {
                matched_hours += h.hours;
            }
        }
        let final_hours = if matched_hours >= baseline_hours * 0.85 {
            round_dp(matched_hours.min(baseline_hours * 1.75), 1)
        } else {
            baseline_hours
        };
        reconciled.push(ExtractedLaborHint {
            trade: trade_name.to_string(),
            hours: final_hours,
        });
    }
    reconciled
}

fn scope_explicitly_requests_sprinkler(scope_text: &str) -> bool {
    let low = scope_text.to_ascii_lowercase();
    if low.contains("no sprinkler")
        || low.contains("without sprinkler")
        || low.contains("exclude sprinkler")
        || low.contains("omit sprinkler")
    {
        return false;
    }
    low.contains("nfpa 13d")
        || low.contains("nfpa-13d")
        || low.contains("fire sprinkler")
        || low.contains("automatic sprinkler")
        || low.contains("retrofit sprinkler")
        || low.contains("new sprinkler")
        || low.contains("install sprinkler")
        || low.contains("add sprinkler")
}

fn is_fire_sprinkler_material(name_low: &str, unit_low: &str) -> bool {
    unit_low == "sprinkler_sqft"
        || name_low.contains("nfpa 13d")
        || name_low.contains("nfpa-13d")
        || name_low.contains("fire sprinkler")
}

fn is_fire_sprinkler_labor(trade_low: &str) -> bool {
    trade_low.contains("sprinkler") || trade_low.contains("nfpa 13d")
}

fn reconcile_existing_structures_for_lean_categories(
    resolved: &mut BuildSpecOptions,
    categories: &HashSet<&str>,
) {
    if resolved.project_scope != "renovation" {
        return;
    }
    let has_masonry = categories.contains("masonry_concrete");
    resolved.existing_structures.retain(|k| match k.as_str() {
        "foundation" => !categories.contains("foundation"),
        "roof_structure" => !categories.contains("roofing"),
        "exterior_shell" => !categories.contains("exterior"),
        "windows_doors" => !categories.contains("windows_doors"),
        "site_utilities" => !categories.contains("sitework"),
        _ => true,
    });
    if has_masonry
        && resolved.existing_structures.iter().any(|k| k == "foundation")
        && resolved
            .existing_structures
            .iter()
            .any(|k| k == "structural_frame")
    {
        resolved
            .existing_structures
            .retain(|k| k != "structural_frame");
    }
    if resolved.existing_structures.is_empty() {
        resolved.project_scope = "new_build".to_string();
    }
}

pub fn apply_build_spec_to_extraction(
    data: &ExtractedDiagramData,
    spec: Option<&BuildSpecOptions>,
    location: &LocationResponse,
    reconcile_full_takeoff: bool,
    permit_specs: Option<&PermitSpecsDetected>,
    mandatory_fire_sprinkler: bool,
) -> (ExtractedDiagramData, Option<BuildSpecOptions>) {
    apply_build_spec_to_extraction_with_scope(
        data,
        spec,
        location,
        reconcile_full_takeoff,
        permit_specs,
        None,
        mandatory_fire_sprinkler,
    )
}

/// Apply developer build specs, permit specs, AND joint Plan + Scope of Work analysis to extraction.
#[allow(clippy::too_many_arguments)]
pub fn apply_build_spec_to_extraction_with_scope(
    data: &ExtractedDiagramData,
    spec: Option<&BuildSpecOptions>,
    location: &LocationResponse,
    reconcile_full_takeoff: bool,
    permit_specs: Option<&PermitSpecsDetected>,
    scope_analysis: Option<&ScopeOfWorkAnalysis>,
    mandatory_fire_sprinkler: bool,
) -> (ExtractedDiagramData, Option<BuildSpecOptions>) {
    let explicit = has_explicit_spec_choices(spec)
        || scope_analysis.is_some_and(|sa| {
            sa.detected_project_scope == "renovation"
                || !sa.detected_work_items.is_empty()
                || !sa.user_scope_of_work_text.is_empty()
        });
    if !explicit && !reconcile_full_takeoff {
        return (data.clone(), None);
    }

    let mut effective_spec = spec
        .cloned()
        .unwrap_or_else(|| BuildSpecOptions {
            display_currency: location.currency_code.clone(),
            ..Default::default()
        });
    if effective_spec.scope_of_work.trim().is_empty() {
        if let Some(sa) = scope_analysis {
            if !sa.user_scope_of_work_text.trim().is_empty() {
                effective_spec.scope_of_work = sa.user_scope_of_work_text.trim().to_string();
            }
        }
    }
    if effective_spec.project_scope == "auto" {
        if let Some(sa) = scope_analysis {
            if sa.detected_project_scope == "renovation" {
                effective_spec.project_scope = "renovation".to_string();
                if effective_spec.existing_structures.is_empty() {
                    effective_spec.existing_structures = sa.detected_existing_structures.clone();
                }
            } else {
                effective_spec.project_scope = "new_build".to_string();
            }
        } else {
            effective_spec.project_scope = "new_build".to_string();
        }
    }
    let mut summary = data.building_summary.clone();

    if let Some(st) = effective_spec.override_stories.filter(|&v| (1..=20).contains(&v)) {
        summary.stories = st;
    }

    if let Some(area) = effective_spec.override_area.filter(|&a| a > 0.0) {
        let mult = if effective_spec.override_area_unit == "sq_m" {
            SQM_TO_SQFT
        } else {
            1.0
        };
        let target_sqft = round_dp(area * mult, 2).max(120.0);
        summary.conditioned_sqft = target_sqft;
        summary.footprint_sqft = round_dp(target_sqft / (summary.stories.max(1) as f64), 2).max(100.0);
    } else if let Some(det) = permit_specs.and_then(|p| p.detected_sqft).filter(|&s| s >= 400.0) {
        summary.conditioned_sqft = round_dp(det, 2);
        if let Some(upper) = permit_specs.and_then(|p| p.upper_sqft).filter(|&u| u >= 200.0) {
            summary.footprint_sqft = round_dp(upper, 2);
            if permit_specs.and_then(|p| p.lower_sqft).is_some() && summary.stories < 2 {
                summary.stories = 2;
            }
        } else {
            summary.footprint_sqft = round_dp(summary.conditioned_sqft / (summary.stories.max(1) as f64), 2).max(100.0);
        }
    } else {
        let max_cond = summary.footprint_sqft * (summary.stories as f64) * 1.10;
        if summary.conditioned_sqft > max_cond {
            summary.conditioned_sqft = round_dp(summary.footprint_sqft * (summary.stories as f64), 2);
        }
    }

    let mut resolved = resolve_build_spec(&effective_spec, location);
    let cond = summary.conditioned_sqft;
    let foot = summary.footprint_sqft;
    let stories = summary.stories;

    let explicit_sow_text = format!(
        "{}\n{}",
        resolved.scope_of_work,
        scope_analysis
            .map(|sa| sa.user_scope_of_work_text.as_str())
            .unwrap_or("")
    );
    let reno_retains_shell = resolved.project_scope == "renovation"
        && resolved.existing_structures.iter().any(|k| {
            matches!(
                k.as_str(),
                "foundation" | "structural_frame" | "mep_roughin"
            )
        });
    let include_sprinkler = if reno_retains_shell {
        scope_explicitly_requests_sprinkler(&explicit_sow_text)
    } else {
        mandatory_fire_sprinkler
            || permit_specs.is_some_and(|p| p.has_fire_sprinkler_nfpa13d)
            || scope_explicitly_requests_sprinkler(&explicit_sow_text)
    };
    let has_brick_front = permit_specs.is_some_and(|p| p.has_brick_veneer);

    let mut comps = data.components.clone();
    let existing_cats: HashSet<String> = comps.iter().map(|c| c.category.clone()).collect();
    let mut synthesized_cats: HashSet<&'static str> = HashSet::new();

    if explicit || reconcile_full_takeoff {
        let structure_items = build_structure_items(&resolved, cond, foot, stories);
        comps = replace_categories(
            comps,
            &["foundation", "framing", "masonry_concrete"],
            structure_items,
            &["wall/structure", "structure system", "framing lumber", "concrete slab", "2x4", "stud"],
            &synthesized_cats,
        );
        synthesized_cats.insert("foundation");
        synthesized_cats.insert("framing");
        synthesized_cats.insert("masonry_concrete");
    }

    if effective_spec.ceiling_type != "auto" || reconcile_full_takeoff {
        comps = replace_categories(
            comps,
            &["ceiling"],
            build_ceiling_items(&resolved, cond),
            &["ceiling", "pop "],
            &synthesized_cats,
        );
        synthesized_cats.insert("ceiling");
    }

    if effective_spec.roofing_type != "auto" || reconcile_full_takeoff {
        comps = replace_categories(
            comps,
            &["roofing"],
            build_roofing_items(&resolved, foot),
            &["roof", "shingle"],
            &synthesized_cats,
        );
        synthesized_cats.insert("roofing");
    }

    if effective_spec.doors_type != "auto"
        || effective_spec.windows_type != "auto"
        || reconcile_full_takeoff
    {
        comps = replace_categories(
            comps,
            &["windows_doors"],
            build_openings_items(&resolved, cond),
            &["window", "door"],
            &synthesized_cats,
        );
        synthesized_cats.insert("windows_doors");
    }

    if effective_spec.plumbing_type != "auto" || reconcile_full_takeoff || include_sprinkler {
        comps = replace_categories(
            comps,
            &["plumbing"],
            build_plumbing_items(&resolved, cond, include_sprinkler),
            &["plumb", "sanitary", "water heater", "sprinkler"],
            &synthesized_cats,
        );
        synthesized_cats.insert("plumbing");
    }

    if effective_spec.electrical_type != "auto" || reconcile_full_takeoff {
        comps = replace_categories(
            comps,
            &["electrical"],
            build_electrical_items(&resolved, cond),
            &["electr", "panel", "wiring", "romex"],
            &synthesized_cats,
        );
        synthesized_cats.insert("electrical");
    }

    if reconcile_full_takeoff {
        let disturbed_qty = if let Some(dist) = permit_specs.and_then(|p| p.disturbed_area_sqft) {
            round_dp(dist * 0.28, 0).max(800.0)
        } else {
            round_dp(foot * 1.05, 0).max(600.0)
        };
        comps = replace_categories(
            comps,
            &["sitework"],
            vec![ExtractedComponentSpec {
                name: "Site Clearing, Fine Grading, Silt Fence, Stabilized Entrance & Concrete Driveway".to_string(),
                category: "sitework".to_string(),
                specification: "Lot clearing, basement excavation, backfill, sediment/silt control, concrete driveway & front steps/railing".to_string(),
                quantity: disturbed_qty,
                unit: "sitework_sqft".to_string(),
            }],
            &["driveway", "grading", "sitework"],
            &synthesized_cats,
        );
        synthesized_cats.insert("sitework");

        let ext_wall_total = round_dp(cond * 1.02, 0).max(500.0);
        let exterior_items = if has_brick_front {
            let brick_area = round_dp(ext_wall_total * 0.24, 0).max(250.0);
            let siding_area = round_dp(ext_wall_total - brick_area, 0).max(300.0);
            vec![
                ExtractedComponentSpec {
                    name: "Front Brick Veneer Facade on 4-in Concrete Ledge & Steel Lintels".to_string(),
                    category: "exterior".to_string(),
                    specification: "Clay face brick veneer, mortar, brick ties, flashing, weep holes & galvanized steel lintels".to_string(),
                    quantity: brick_area,
                    unit: "brick_veneer_sqft".to_string(),
                },
                ExtractedComponentSpec {
                    name: "Exterior Vinyl / Fiber-Cement Siding (Sides & Rear), Fascia, Soffit & Shutters".to_string(),
                    category: "exterior".to_string(),
                    specification: "Housewrap WRB, vinyl/fiber-cement lap siding, aluminum-wrapped fascia/rakes, shutters & exterior trim".to_string(),
                    quantity: siding_area,
                    unit: "exterior_sqft".to_string(),
                },
            ]
        } else {
            vec![ExtractedComponentSpec {
                name: "Exterior Siding / Cladding, Weather Barrier, Soffit, Fascia & Exterior Trim".to_string(),
                category: "exterior".to_string(),
                specification: "Insulated fiber-cement/vinyl siding or stucco render, Tyvek housewrap, flashing & porch trim".to_string(),
                quantity: ext_wall_total,
                unit: "exterior_sqft".to_string(),
            }]
        };
        comps = replace_categories(
            comps,
            &["exterior"],
            exterior_items,
            &["siding", "cladding", "exterior wall", "brick veneer"],
            &synthesized_cats,
        );
        synthesized_cats.insert("exterior");

        comps = replace_categories(
            comps,
            &["insulation"],
            vec![ExtractedComponentSpec {
                name: "Thermal & Sound Insulation Package (R-49 Attic / R-20 Walls / R-15–19 Basement)".to_string(),
                category: "insulation".to_string(),
                specification: "Blown-in attic insulation, fiberglass wall batts, basement wall insulation & air-sealing per IECC".to_string(),
                quantity: round_dp(cond, 0),
                unit: "sq_ft".to_string(),
            }],
            &["insulation", "r-19", "r-20", "r-21", "r-38", "r-49"],
            &synthesized_cats,
        );
        synthesized_cats.insert("insulation");

        let hvac_tons = round_dp(cond / 600.0, 1).max(2.0);
        comps = replace_categories(
            comps,
            &["hvac"],
            vec![ExtractedComponentSpec {
                name: format!("Central Heat Pump / AC HVAC Equipment, Ductwork & Controls ({hvac_tons}-Ton)"),
                category: "hvac".to_string(),
                specification: "Climate-zone sized heat pump / furnace & condenser, air handler, insulated supply/return trunks & thermostat".to_string(),
                quantity: hvac_tons,
                unit: "hvac_ton".to_string(),
            }],
            &["hvac", "heat pump", "air condition", "furnace", "duct"],
            &synthesized_cats,
        );
        synthesized_cats.insert("hvac");

        comps = replace_categories(
            comps,
            &["interior_finishes"],
            vec![
                ExtractedComponentSpec {
                    name: "Interior Drywall Walls, Hardwood / LVP Flooring, Stairs, Baseboard Trim & Paint".to_string(),
                    category: "interior_finishes".to_string(),
                    specification: "1/2-in gypsum wallboard across all levels, finish taping, flooring, interior stairs, trim casings & 2-coat paint".to_string(),
                    quantity: round_dp(cond, 0),
                    unit: "interior_sqft".to_string(),
                },
                ExtractedComponentSpec {
                    name: "Kitchen Cabinetry, Quartz / Stone Countertops, Appliances & Bath Vanities / Tile".to_string(),
                    category: "interior_finishes".to_string(),
                    specification: "Kitchen cabinets, countertops, appliance package, bath vanities, ceramic tile surrounds & mirrors".to_string(),
                    quantity: round_dp(cond, 0),
                    unit: "millwork_sqft".to_string(),
                },
            ],
            &["drywall", "flooring", "paint", "cabinet", "countertop", "interior finish"],
            &synthesized_cats,
        );
        synthesized_cats.insert("interior_finishes");
    }

    if resolved.permit_scope == "none" {
        comps = replace_categories(comps, &["permits_approvals"], Vec::new(), &[], &synthesized_cats);
    } else if effective_spec.permit_scope != "auto"
        || reconcile_full_takeoff
        || !existing_cats.contains("permits_approvals")
    {
        comps = replace_categories(
            comps,
            &["permits_approvals"],
            build_permit_items(&resolved, cond, permit_specs),
            &["permit", "plan approval", "inspection", "wssc", "geotech"],
            &synthesized_cats,
        );
        synthesized_cats.insert("permits_approvals");
    }

    if resolved.debris_scope == "none" {
        comps = replace_categories(comps, &["debris_waste"], Vec::new(), &[], &synthesized_cats);
    } else if effective_spec.debris_scope != "auto"
        || reconcile_full_takeoff
        || !existing_cats.contains("debris_waste")
    {
        comps = replace_categories(
            comps,
            &["debris_waste"],
            build_debris_items(&resolved, cond, foot),
            &["debris", "dumpster", "skip hire", "cleanout"],
            &synthesized_cats,
        );
        synthesized_cats.insert("debris_waste");
    }

    let labor = if reconcile_full_takeoff {
        reconcile_labor_trades(&data.labor_hints, &resolved, cond, include_sprinkler)
    } else {
        data.labor_hints.clone()
    };

    let (mut final_comps, mut final_labor) = if resolved.project_scope == "renovation" {
        apply_renovation_filter_to_extraction(comps, labor, &resolved, cond, foot)
    } else {
        (comps, labor)
    };

    // Inject special Scope of Work / Plan additions (deck, patio, LVL beam, solar, EV charger, fence, generator, pool, etc.)
    let scope_blob = format!(
        "{}\n{}",
        resolved.scope_of_work,
        scope_analysis
            .map(|sa| format!(
                "{}\n{}",
                sa.user_scope_of_work_text,
                sa.detected_work_items.join(" ")
            ))
            .unwrap_or_default()
    );
    apply_scope_of_work_special_items(&scope_blob, cond, &mut final_comps, &mut final_labor);

    // Keep Renovation existing_structures mathematically consistent with final categories for Lean 4
    let final_cats: HashSet<&str> = final_comps.iter().map(|c| c.category.as_str()).collect();
    reconcile_existing_structures_for_lean_categories(&mut resolved, &final_cats);

    (
        ExtractedDiagramData {
            building_summary: summary,
            components: final_comps,
            labor_hints: final_labor,
        },
        Some(resolved),
    )
}

/// Append concrete specialty line items called out in the Scope of Work or architectural plan notes
/// (deck, porch, patio, structural LVL/steel beam, solar PV, EV charger, fence, generator, pool, landscaping)
/// whenever not already present in the reconciled takeoff.
pub fn apply_scope_of_work_special_items(
    scope_blob: &str,
    cond_sqft: f64,
    comps: &mut Vec<ExtractedComponentSpec>,
    labor: &mut Vec<ExtractedLaborHint>,
) {
    let low = scope_blob.to_ascii_lowercase();
    if low.trim().len() < 5 {
        return;
    }

    let has_mat = |needle: &str, list: &[ExtractedComponentSpec]| -> bool {
        list.iter().any(|c| c.name.to_ascii_lowercase().contains(needle))
    };
    let has_lab = |needle: &str, list: &[ExtractedLaborHint]| -> bool {
        list.iter().any(|l| l.trade.to_ascii_lowercase().contains(needle))
    };

    if (low.contains("deck") || low.contains("covered porch") || low.contains("screened porch"))
        && !low.contains("no deck")
        && !has_mat("deck", comps)
    {
        let deck_sqft = round_dp((cond_sqft * 0.14).clamp(160.0, 480.0), 0);
        comps.push(ExtractedComponentSpec {
            name: "Exterior Composite / Treated Wood Deck & Railing System (Per Scope of Work)".to_string(),
            category: "framing".to_string(),
            specification: "Concrete pier footings, pressure-treated ledger/joists, composite/cedar decking & guardrails".to_string(),
            quantity: deck_sqft,
            unit: "sq_ft".to_string(),
        });
        if !has_lab("deck", labor) {
            labor.push(ExtractedLaborHint {
                trade: "Exterior Deck & Porch Carpentry".to_string(),
                hours: round_dp((deck_sqft * 0.16).max(24.0), 1),
            });
        }
    }

    if (low.contains("patio") || low.contains("pergola") || low.contains("outdoor kitchen"))
        && !low.contains("no patio")
        && !has_mat("patio", comps)
    {
        let patio_sqft = round_dp((cond_sqft * 0.12).clamp(180.0, 500.0), 0);
        comps.push(ExtractedComponentSpec {
            name: "Concrete / Paver Patio & Outdoor Hardscape (Per Scope of Work)".to_string(),
            category: "sitework".to_string(),
            specification: "Compacted aggregate base, broom-finish concrete or architectural stone pavers & edging".to_string(),
            quantity: patio_sqft,
            unit: "sq_ft".to_string(),
        });
    }

    if (low.contains("lvl beam")
        || low.contains("steel beam")
        || low.contains("structural beam")
        || low.contains("load-bearing wall")
        || low.contains("load bearing wall"))
        && !has_mat("beam", comps)
    {
        comps.push(ExtractedComponentSpec {
            name: "Structural LVL / Steel Header Beam & Load-Bearing Wall Opening Package (Per Scope)".to_string(),
            category: "framing".to_string(),
            specification: "Temporary shoring, engineered LVL / W-flange steel beam, jack studs, hangers & structural engineer inspection".to_string(),
            quantity: 1.0,
            unit: "allowance".to_string(),
        });
        if !has_lab("structural beam", labor) {
            labor.push(ExtractedLaborHint {
                trade: "Structural Beam & Load-Bearing Wall Modification".to_string(),
                hours: 32.0,
            });
        }
    }

    if (low.contains("solar panel") || low.contains("solar pv") || low.contains("solar array"))
        && !has_mat("solar", comps)
    {
        comps.push(ExtractedComponentSpec {
            name: "Rooftop Solar PV Array, Inverter & Grid Tie-In Package (Per Scope of Work)".to_string(),
            category: "electrical".to_string(),
            specification: "High-efficiency monocrystalline solar panels, racking, hybrid inverter & net-meter disconnect".to_string(),
            quantity: 1.0,
            unit: "solar_prewire".to_string(),
        });
    }

    if (low.contains("ev charger")
        || low.contains("electric vehicle charger")
        || low.contains("level 2 charger")
        || low.contains("tesla wall connector"))
        && !has_mat("ev charger", comps)
    {
        comps.push(ExtractedComponentSpec {
            name: "Level-2 EV Charger 240V/50A Dedicated Circuit & Wall Unit (Per Scope of Work)".to_string(),
            category: "electrical".to_string(),
            specification: "50A GFCI breaker, 6 AWG copper conduit run & NEMA 14-50 / hardwired Level-2 EVSE".to_string(),
            quantity: 1.0,
            unit: "unit".to_string(),
        });
    }

    if (low.contains("standby generator") || low.contains("backup generator") || low.contains("generac"))
        && !has_mat("generator", comps)
    {
        comps.push(ExtractedComponentSpec {
            name: "Whole-House Standby Backup Generator & Automatic Transfer Switch (Per Scope)".to_string(),
            category: "electrical".to_string(),
            specification: "18–24 kW natural gas/propane standby generator, concrete pad, ATS & fuel tie-in".to_string(),
            quantity: 1.0,
            unit: "allowance".to_string(),
        });
    }

    if (low.contains("privacy fence") || low.contains("wood fence") || low.contains("new fence") || low.contains("fencing"))
        && !low.contains("silt fence")
        && !has_mat("perimeter", comps)
    {
        comps.push(ExtractedComponentSpec {
            name: "Perimeter Privacy Fencing & Entry Gate Package (Per Scope of Work)".to_string(),
            category: "sitework".to_string(),
            specification: "6-ft cedar/vinyl privacy fence panels, concrete-set posts & framed pedestrian/driveway gate".to_string(),
            quantity: 160.0,
            unit: "lf".to_string(),
        });
    }

    if (low.contains("landscaping") || low.contains("irrigation")) && !has_mat("landscaping", comps) {
        comps.push(ExtractedComponentSpec {
            name: "Site Landscaping, Topsoil Grading, Sod & Shrubs Package (Per Scope of Work)".to_string(),
            category: "sitework".to_string(),
            specification: "Screened topsoil, finish grading, turf sod, foundation plantings & mulch beds".to_string(),
            quantity: 1.0,
            unit: "allowance".to_string(),
        });
    }
}

fn is_foundation_material(category: &str, name_low: &str) -> bool {
    category == "foundation"
        || name_low.contains("waterproofing")
        || name_low.contains("drain tile")
        || name_low.contains("sump pump")
        || (category == "masonry_concrete"
            && (name_low.contains("foundation")
                || name_low.contains("footing")
                || name_low.contains("grade-beam")
                || name_low.contains("sub-base")
                || name_low.contains("drain stone")))
}

fn is_core_whole_house_mep_material(category: &str, unit_low: &str) -> bool {
    (category == "plumbing" && unit_low == "fixture_assembly")
        || (category == "electrical" && unit_low == "elec_sqft")
        || (category == "hvac" && unit_low == "hvac_ton")
}

fn ceiling_share_for_item(name_low: &str, ceiling_line_count: usize) -> f64 {
    if ceiling_line_count <= 1 {
        return 1.0;
    }
    if name_low.contains("pop") || name_low.contains("plaster of paris") {
        0.55
    } else if name_low.contains("suspended") {
        0.45
    } else {
        1.0 / (ceiling_line_count as f64)
    }
}

fn is_structural_frame_material(category: &str, name_low: &str) -> bool {
    if name_low.contains("interior non-structural partition")
        || (name_low.contains("deck")
            && !name_low.contains("decking")
            && !name_low.contains("formwork"))
        || name_low.contains("structural lvl")
        || name_low.contains("header beam")
        || name_low.contains("per scope")
    {
        return false;
    }
    category == "framing"
        || (category == "masonry_concrete"
            && !name_low.contains("interior")
            && !name_low.contains("patch"))
}

fn is_offsite_utility_material(category: &str, name_low: &str, unit_low: &str) -> bool {
    unit_low == "borehole_system"
        || name_low.contains("borehole")
        || name_low.contains("septic")
        || name_low.contains("soakaway")
        || name_low.contains("well drilling")
        || name_low.contains("leach field")
        || name_low.contains("transformer")
        || (category == "plumbing" && name_low.contains("overhead tank"))
}

fn is_utility_tap_or_geotech_permit(category: &str, name_low: &str, unit_low: &str) -> (bool, bool) {
    if category != "permits_approvals" {
        return (false, false);
    }
    let is_tap = unit_low == "utility_tap_pkg"
        || name_low.contains("water & sewer")
        || name_low.contains("water, sewer")
        || name_low.contains("utility tap")
        || name_low.contains("wssc")
        || name_low.contains("impact fee")
        || name_low.contains("meter deposit");
    let is_geotech = unit_low == "geotech_pkg"
        || name_low.contains("geotech")
        || name_low.contains("soil bearing")
        || name_low.contains("soil compaction")
        || name_low.contains("concrete cylinder")
        || name_low.contains("footing certification");
    (is_tap, is_geotech)
}

/// Filter & adapt extracted components and labor for Renovation mode where major structures are already in place.
/// Always preserves at least 1 valid canonical material and 1 labor trade so Lean 4 proofs remain valid.
pub fn apply_renovation_filter_to_extraction(
    comps: Vec<ExtractedComponentSpec>,
    labor: Vec<ExtractedLaborHint>,
    resolved: &BuildSpecOptions,
    cond: f64,
    _foot: f64,
) -> (Vec<ExtractedComponentSpec>, Vec<ExtractedLaborHint>) {
    let existing: HashSet<&str> = resolved
        .existing_structures
        .iter()
        .map(String::as_str)
        .collect();
    let has_foundation = existing.contains("foundation");
    let has_frame = existing.contains("structural_frame");
    let has_roof = existing.contains("roof_structure");
    let has_exterior = existing.contains("exterior_shell");
    let has_site = existing.contains("site_utilities");
    let has_vertical = existing.contains("vertical_hardscape");
    let has_openings = existing.contains("windows_doors");
    let has_mep = existing.contains("mep_roughin");
    let keep_sprinkler = scope_explicitly_requests_sprinkler(&resolved.scope_of_work);

    let ceiling_line_count = comps
        .iter()
        .filter(|c| c.category == "ceiling" && c.unit.eq_ignore_ascii_case("sq_ft"))
        .count();
    let mut out_comps: Vec<ExtractedComponentSpec> = Vec::with_capacity(comps.len() + 4);
    let mut dropped_structural_frame = false;
    let mut suppressed_any = false;

    for mut c in comps {
        let cat = c.category.as_str();
        let name_low = c.name.to_ascii_lowercase();
        let unit_low = c.unit.to_ascii_lowercase();

        if has_foundation && is_foundation_material(cat, &name_low) {
            suppressed_any = true;
            continue;
        }
        if has_foundation && has_frame && cat == "masonry_concrete" {
            dropped_structural_frame = true;
            suppressed_any = true;
            continue;
        }
        if has_frame && is_structural_frame_material(cat, &name_low) {
            dropped_structural_frame = true;
            suppressed_any = true;
            continue;
        }
        if has_roof && cat == "roofing" {
            suppressed_any = true;
            continue;
        }
        if has_exterior && cat == "exterior" {
            suppressed_any = true;
            continue;
        }
        if (has_site || has_vertical) && cat == "sitework" && !name_low.contains("patio") && !name_low.contains("per scope") {
            suppressed_any = true;
            continue;
        }
        if has_site && is_offsite_utility_material(cat, &name_low, &unit_low) {
            suppressed_any = true;
            continue;
        }
        if has_openings && cat == "windows_doors" {
            suppressed_any = true;
            continue;
        }
        if (has_foundation || has_frame || has_mep)
            && !keep_sprinkler
            && is_fire_sprinkler_material(&name_low, &unit_low)
        {
            suppressed_any = true;
            continue;
        }
        let (is_tap, is_geotech) = is_utility_tap_or_geotech_permit(cat, &name_low, &unit_low);
        if (has_site && is_tap) || (has_foundation && is_geotech) {
            suppressed_any = true;
            continue;
        }
        // Replace greenfield roll-off dumpsters & site clearing haul-off with the single
        // Renovation Offset selective demolition line so dumpsters are never billed twice.
        if cat == "debris_waste"
            && !name_low.contains("selective interior demolition")
            && !name_low.contains("renovation offset")
        {
            suppressed_any = true;
            continue;
        }

        if cat == "permits_approvals" && !is_tap && !is_geotech {
            c.name = "Renovation / Alteration Building Permit, Trade Permits & Inspections".to_string();
            c.specification = "Municipal renovation permit review (greenfield impact fees & civil/geotech excluded), interior alteration check & trade inspections".to_string();
            c.quantity = round_dp((cond / 2000.0).max(1.0) * 0.50, 2).max(0.5);
        }

        if cat == "insulation" {
            if has_roof && has_exterior {
                c.name = "Selective Interior Acoustic & Thermal Top-Up Insulation (Existing Exterior Envelope Retained)".to_string();
                c.specification = "Existing attic & exterior wall thermal envelope retained; selective interior partition sound batts & localized thermal patching only".to_string();
                c.quantity = round_dp((cond * 0.25).max(120.0), 0);
                suppressed_any = true;
            } else if has_roof || has_exterior {
                c.name = "Partial Envelope Thermal & Interior Acoustic Insulation (Retained Envelope Adjusted)".to_string();
                c.specification = "Adjusted for retained roof or exterior wall assembly; localized thermal/sound batt replacement".to_string();
                c.quantity = round_dp((cond * 0.55).max(150.0), 0);
                suppressed_any = true;
            }
        }

        if cat == "ceiling" {
            let share = ceiling_share_for_item(&name_low, ceiling_line_count);
            if has_roof && has_mep {
                c.quantity = round_dp((cond * 0.45 * share).max(60.0), 0);
                suppressed_any = true;
            } else if has_roof && has_exterior {
                c.quantity = round_dp((cond * 0.65 * share).max(75.0), 0);
                suppressed_any = true;
            }
        }

        if cat == "interior_finishes" && !name_low.contains("patch-and-blend") && !name_low.contains("cabinet") {
            let area_factor = if has_mep && has_openings {
                0.72
            } else if has_vertical {
                0.92
            } else {
                1.0
            };
            if has_vertical && name_low.contains("stairs") {
                c.name = "Interior Drywall, Hardwood / LVP Flooring, Baseboard Trim & Paint (Existing Stairs Retained)".to_string();
                c.specification = "Existing interior stairs, stringers & structural landings retained; new drywall walls, flooring, casing trim & 2-coat finish paint".to_string();
            }
            if area_factor < 0.99 {
                c.quantity = round_dp((cond * area_factor).max(100.0), 0);
            }
        }

        if has_mep && is_core_whole_house_mep_material(cat, &unit_low) {
            if !name_low.contains("branch tie-in") && !name_low.contains("existing rough-in") {
                c.name = format!("{} (Core Trunks Retained — Branch Tie-Ins & Fixture Swaps)", c.name);
                c.specification = "Existing main panel, primary HVAC/trunks & main plumbing stacks retained; localized branch extensions, tie-ins & fixture swaps only".to_string();
            }
            c.quantity = round_dp((c.quantity * 0.42).max(1.0), 2);
            suppressed_any = true;
        }

        out_comps.push(c);
    }

    if has_frame && dropped_structural_frame {
        let already_has_patch = out_comps
            .iter()
            .any(|c| c.name.to_ascii_lowercase().contains("interior non-structural partition"));
        if !already_has_patch {
            out_comps.insert(
                0,
                ExtractedComponentSpec {
                    name: "Interior Non-Structural Partition Framing & Structural Patching".to_string(),
                    category: "framing".to_string(),
                    specification: "Existing primary structural shell retained; selective 2x4 interior partition framing, headers & blocking repairs".to_string(),
                    quantity: round_dp(cond * 0.22, 0).max(120.0),
                    unit: "partition_sqft".to_string(),
                },
            );
        }
    }

    // Renovation Offset Rule: whenever existing structures/MEP are suppressed, trigger conditional
    // renovation substitutes: (1) selective demo & haul-off, (2) dust containment & surface protection,
    // and (3) patch-and-blend finishes (feathering new drywall/flooring/trim into old).
    if suppressed_any {
        let has_patch_blend = out_comps
            .iter()
            .any(|c| c.name.to_ascii_lowercase().contains("patch-and-blend"));
        if !has_patch_blend {
            out_comps.push(ExtractedComponentSpec {
                name: "Renovation Offset: Patch-and-Blend Finishes (Feathering New Drywall, Trim & Flooring Into Existing)".to_string(),
                category: "interior_finishes".to_string(),
                specification: "Skim-coating, Level-4 drywall feathering, subfloor transitions, trim matching & tie-in blending at existing-to-new boundaries".to_string(),
                quantity: round_dp(cond * 0.18, 0).max(120.0),
                unit: "patch_blend_sqft".to_string(),
            });
        }
    }

    if resolved.debris_scope != "none" {
        let has_demo = out_comps
            .iter()
            .any(|c| c.name.to_ascii_lowercase().contains("selective interior demolition"));
        if !has_demo {
            let demo_loads = (cond / 480.0).ceil().max(2.0);
            out_comps.push(ExtractedComponentSpec {
                name: "Renovation Offset: Selective Interior Demolition, Dust Containment & Debris Haul-Off".to_string(),
                category: "debris_waste".to_string(),
                specification: "Selective interior tear-out, ZipWall dust barriers, Ram Board floor/stair protection, HEPA negative-air scrubbing & roll-off haul-off".to_string(),
                quantity: demo_loads,
                unit: "debris_load".to_string(),
            });
        }
    }

    if out_comps.is_empty() {
        out_comps.push(ExtractedComponentSpec {
            name: "Interior Renovation Finish & General Repair Allowance".to_string(),
            category: "interior_finishes".to_string(),
            specification: "General interior renovation surfaces, patching, trim & finish paint allowance".to_string(),
            quantity: round_dp(cond * 0.25, 0).max(100.0),
            unit: "interior_sqft".to_string(),
        });
    }

    let mut out_labor: Vec<ExtractedLaborHint> = Vec::with_capacity(labor.len() + 1);
    for mut l in labor {
        let low = l.trade.to_ascii_lowercase();
        if has_site && (low.contains("excavat") || low.contains("grading") || low.contains("silt")) {
            continue;
        }
        if has_foundation
            && (low.contains("foundation") || low.contains("footing") || low.contains("basement"))
            && (has_frame || !low.contains("masonry"))
        {
            continue;
        }
        if has_foundation && has_frame && (low.contains("masonry") || low.contains("blockwork") || low.contains("rebar")) {
            continue;
        }
        if (has_foundation || has_frame || has_mep) && !keep_sprinkler && is_fire_sprinkler_labor(&low) {
            continue;
        }
        if has_frame && (low.contains("framing") || low.contains("formwork") || low.contains("rough carpentry")) {
            l.trade = "Interior Partition Framing & Structural Repair Carpentry".to_string();
            l.hours = round_dp((l.hours * 0.35).max(24.0), 1);
        }
        if (low.contains("roof") || low.contains("siding") || low.contains("exterior") || low.contains("brick"))
            && !low.contains("interior")
        {
            if has_roof && has_exterior {
                continue;
            } else if has_roof {
                l.trade = "Exterior Envelope, Siding & Flashing Renovation".to_string();
                l.hours = round_dp((l.hours * 0.55).max(24.0), 1);
            } else if has_exterior {
                l.trade = "Roofing Replacement & Exterior Flashing".to_string();
                l.hours = round_dp((l.hours * 0.55).max(24.0), 1);
            }
        }
        if low.contains("insulation") || low.contains("drywall") || low.contains("ceiling") || low.contains("pop") {
            if has_mep && has_roof && has_exterior {
                l.trade = "Selective Drywall Patching, Acoustic Insulation & Ceiling Finish".to_string();
                l.hours = round_dp((l.hours * 0.42).max(32.0), 1);
            } else if has_roof && has_exterior {
                l.trade = "Interior Drywall, Selective Insulation & Ceiling Finish (Exterior Envelope Retained)".to_string();
                l.hours = round_dp((l.hours * 0.58).max(40.0), 1);
            } else if has_roof || has_exterior {
                l.hours = round_dp((l.hours * 0.78).max(48.0), 1);
            }
        }
        if low.contains("interior") && (low.contains("cabinet") || low.contains("floor") || low.contains("trim") || low.contains("paint") || low.contains("stairs")) {
            let mut factor = 1.0_f64;
            if has_vertical {
                factor -= 0.10;
                l.trade = l.trade.replace(", Stairs", "").replace("Stairs, ", "");
                if !l.trade.contains("Existing Stairs Retained") {
                    l.trade = format!("{} (Existing Stairs Retained)", l.trade);
                }
            }
            if has_openings {
                factor -= 0.12;
            }
            if has_mep {
                factor -= 0.06;
            }
            if factor < 0.99 {
                l.hours = round_dp((l.hours * factor).max(45.0), 1);
            }
        }
        if low.contains("plumb") || low.contains("electr") || low.contains("hvac") || low.contains("mechanical") {
            if has_mep {
                l.hours = round_dp((l.hours * 0.48).max(20.0), 1);
                if !low.contains("trim-out") && !low.contains("upgrade") {
                    l.trade = format!("{} (Existing Rough-In Trim-Out)", l.trade);
                }
            } else if has_foundation && has_site && has_frame {
                l.hours = round_dp((l.hours * 0.85).max(32.0), 1);
            }
        }
        if low.contains("debris") || low.contains("cleanout") {
            l.trade = "Selective Demolition, Dust Containment & Site Cleanout".to_string();
            l.hours = round_dp((l.hours * 1.45).max(32.0), 1);
        }
        out_labor.push(l);
    }

    if out_labor.is_empty() {
        out_labor.push(ExtractedLaborHint {
            trade: "General Renovation Carpentry & Interior Finishes".to_string(),
            hours: round_dp(cond * 0.06, 1).max(32.0),
        });
    }

    (out_comps, out_labor)
}

/// Apply a project scope change (`new_build` <-> `renovation` or updated `existing_structures`)
/// directly onto an already-priced estimate in milliseconds while preserving user edits and live pricing.
#[allow(clippy::too_many_arguments)]
pub fn apply_project_scope_to_priced_lines(
    existing_materials: &[PricedMaterial],
    existing_labor: &[PricedLabor],
    building_summary: &crate::schemas::BuildingSummary,
    location: &LocationResponse,
    target_spec: &BuildSpecOptions,
    permit_specs: Option<&PermitSpecsDetected>,
    mandatory_fire_sprinkler: bool,
    resolve_material_baseline_cents: impl Fn(&str, &str, &str) -> i64,
    resolve_labor_rate_cents: impl Fn(&str) -> i64,
) -> (Vec<PricedMaterial>, Vec<PricedLabor>, BuildSpecOptions, Vec<String>) {
    let mut resolved = resolve_build_spec(target_spec, location);
    let cond = building_summary.conditioned_sqft.max(100.0);
    let foot = building_summary.footprint_sqft.max(100.0);
    let stories = building_summary.stories.max(1);
    let keep_sprinkler_in_reno = scope_explicitly_requests_sprinkler(&resolved.scope_of_work);
    let include_sprinkler_new_build = mandatory_fire_sprinkler
        || permit_specs.is_some_and(|p| p.has_fire_sprinkler_nfpa13d)
        || keep_sprinkler_in_reno;

    let mut changes: Vec<String> = Vec::new();
    let existing_set: HashSet<&str> = resolved
        .existing_structures
        .iter()
        .map(String::as_str)
        .collect();

    let make_priced_mat = |spec: ExtractedComponentSpec| -> PricedMaterial {
        let base_c = resolve_material_baseline_cents(&spec.name, &spec.category, &spec.unit).max(100);
        PricedMaterial {
            name: spec.name,
            category: spec.category,
            specification: spec.specification,
            quantity: spec.quantity.max(0.01),
            unit: spec.unit,
            base_unit_cost_cents: base_c,
            pricing_source: PricingSource::RegionalBaselineFallback,
            source_name: "Regional Baseline (Scope Update)".to_string(),
            source_url: None,
            fallback_reason: Some("Synthesized for project scope update".to_string()),
            low_unit_cost_cents: None,
            high_unit_cost_cents: None,
            retailer_quotes: Vec::new(),
            search_model_used: None,
            static_baseline_cents: base_c,
        }
    };

    let make_priced_lab = |hint: ExtractedLaborHint| -> PricedLabor {
        let rate_c = resolve_labor_rate_cents(&hint.trade).max(2000);
        PricedLabor {
            trade: hint.trade,
            hours: hint.hours.max(1.0),
            base_hourly_rate_cents: rate_c,
            pricing_source: PricingSource::RegionalBaselineFallback,
            source_name: "Regional Wage Baseline (Scope Update)".to_string(),
            source_url: None,
            fallback_reason: Some("Synthesized for project scope update".to_string()),
        }
    };

    // Step 1: Canonicalize existing priced lines back to full-scope baseline quantities & names
    // (stripping prior renovation-only synthetic offset items so repeated toggles between
    // New Build / Light Remodel / Major Structures / Structural Gut are 100% idempotent!).
    let existing_ceiling_count = existing_materials
        .iter()
        .filter(|m| m.category == "ceiling" && m.unit.eq_ignore_ascii_case("sq_ft"))
        .count();
    let mut base_mats: Vec<PricedMaterial> = Vec::with_capacity(existing_materials.len() + 12);
    let mut prior_non_canonical_dropped = 0usize;
    for mut pm in existing_materials.iter().cloned() {
        let low = pm.name.to_ascii_lowercase();
        let unit_low = pm.unit.to_ascii_lowercase();
        if low.contains("interior non-structural partition")
            || low.contains("selective interior demolition")
            || low.contains("patch-and-blend")
            || low.contains("interior renovation finish & general repair allowance")
        {
            prior_non_canonical_dropped += 1;
            continue;
        }
        if low.contains("(existing rough-in") || low.contains("(core trunks retained") {
            pm.name = pm
                .name
                .replace(" (Existing Rough-In — Fixture & Trim Upgrade)", "")
                .replace(" (Core Trunks Retained — Branch Tie-Ins & Fixture Swaps)", "");
            match pm.category.as_str() {
                "plumbing" if unit_low == "fixture_assembly" => {
                    pm.quantity = round_dp(cond / 250.0, 0).max(7.0);
                }
                "electrical" if unit_low == "elec_sqft" => {
                    pm.quantity = round_dp(cond, 0);
                }
                "hvac" if unit_low == "hvac_ton" => {
                    pm.quantity = round_dp(cond / 600.0, 1).max(2.0);
                }
                _ => {}
            }
        }
        if pm.category == "permits_approvals" && low.contains("renovation / alteration") {
            pm.name = "County Building & Grading Permits, Architectural Plan Review & DPIE Fees".to_string();
            pm.specification = "Municipal/county plan check, structural stamping, zoning clearance & building/grading permits".to_string();
            pm.quantity = round_dp(cond / 2000.0, 2).max(1.0);
        }
        if pm.category == "insulation"
            && (low.contains("existing exterior envelope retained") || low.contains("retained envelope adjusted"))
        {
            pm.name = "Thermal & Sound Insulation Package (R-49 Attic / R-20 Walls / R-15–19 Basement)".to_string();
            pm.specification = "Blown-in attic insulation, fiberglass wall batts, basement wall insulation & air-sealing per IECC".to_string();
            pm.quantity = round_dp(cond, 0);
        }
        if pm.category == "ceiling" && pm.unit.eq_ignore_ascii_case("sq_ft") {
            let share = ceiling_share_for_item(&low, existing_ceiling_count);
            pm.quantity = round_dp((cond * 0.96).max(150.0) * share, 0).max(50.0);
        }
        if pm.category == "interior_finishes" && unit_low == "interior_sqft" {
            if low.contains("existing stairs retained") {
                pm.name = "Interior Drywall Walls, Hardwood / LVP Flooring, Stairs, Baseboard Trim & Paint".to_string();
                pm.specification = "1/2-in gypsum wallboard across all levels, finish taping, flooring, interior stairs, trim casings & 2-coat paint".to_string();
            }
            pm.quantity = round_dp(cond, 0);
        }
        base_mats.push(pm);
    }
    let _ = prior_non_canonical_dropped;

    // Step 2: Restore any missing canonical ground-up categories onto the canonical baseline set
    // (preserving untouched live-priced / developer-edited lines & custom Scope/Chat add-ons!).
    let present_cats: HashSet<String> = base_mats.iter().map(|m| m.category.clone()).collect();
    let has_primary_structural_frame = base_mats.iter().any(|m| {
        m.category == "framing"
            && is_structural_frame_material(&m.category, &m.name.to_ascii_lowercase())
    });
    let has_primary_sitework = base_mats.iter().any(|m| {
        m.category == "sitework" && {
            let nl = m.name.to_ascii_lowercase();
            m.unit.eq_ignore_ascii_case("sitework_sqft")
                || (!nl.contains("patio")
                    && !nl.contains("fence")
                    && !nl.contains("landscaping")
                    && !nl.contains("per scope"))
        }
    });
    let mut restored_count: usize = 0;

    if !present_cats.contains("foundation")
        || !has_primary_structural_frame
        || !present_cats.contains("masonry_concrete")
    {
        for s in build_structure_items(&resolved, cond, foot, stories) {
            let need_item = match s.category.as_str() {
                "framing" => !has_primary_structural_frame,
                other => !present_cats.contains(other),
            };
            if need_item {
                base_mats.push(make_priced_mat(s));
                restored_count += 1;
            }
        }
    }
    if !present_cats.contains("roofing") {
        for s in build_roofing_items(&resolved, foot) {
            base_mats.push(make_priced_mat(s));
            restored_count += 1;
        }
    }
    if !present_cats.contains("exterior") {
        let ext_wall_total = round_dp(cond * 1.02, 0).max(500.0);
        if permit_specs.is_some_and(|p| p.has_brick_veneer) {
            let brick_area = round_dp(ext_wall_total * 0.24, 0).max(250.0);
            let siding_area = round_dp(ext_wall_total - brick_area, 0).max(300.0);
            base_mats.push(make_priced_mat(ExtractedComponentSpec {
                name: "Front Brick Veneer Facade on 4-in Concrete Ledge & Steel Lintels".to_string(),
                category: "exterior".to_string(),
                specification: "Clay face brick veneer, mortar, brick ties, flashing, weep holes & galvanized steel lintels".to_string(),
                quantity: brick_area,
                unit: "brick_veneer_sqft".to_string(),
            }));
            base_mats.push(make_priced_mat(ExtractedComponentSpec {
                name: "Exterior Vinyl / Fiber-Cement Siding (Sides & Rear), Fascia, Soffit & Shutters".to_string(),
                category: "exterior".to_string(),
                specification: "Housewrap WRB, vinyl/fiber-cement lap siding, aluminum-wrapped fascia/rakes, shutters & exterior trim".to_string(),
                quantity: siding_area,
                unit: "exterior_sqft".to_string(),
            }));
            restored_count += 2;
        } else {
            base_mats.push(make_priced_mat(ExtractedComponentSpec {
                name: "Exterior Siding / Cladding, Weather Barrier, Soffit, Fascia & Exterior Trim".to_string(),
                category: "exterior".to_string(),
                specification: "Insulated fiber-cement/vinyl siding or stucco render, Tyvek housewrap, flashing & porch trim".to_string(),
                quantity: ext_wall_total,
                unit: "exterior_sqft".to_string(),
            }));
            restored_count += 1;
        }
    }
    if !has_primary_sitework {
        let disturbed_qty = if let Some(dist) = permit_specs.and_then(|p| p.disturbed_area_sqft) {
            round_dp(dist * 0.28, 0).max(800.0)
        } else {
            round_dp(foot * 1.05, 0).max(600.0)
        };
        base_mats.push(make_priced_mat(ExtractedComponentSpec {
            name: "Site Clearing, Fine Grading, Silt Fence, Stabilized Entrance & Concrete Driveway".to_string(),
            category: "sitework".to_string(),
            specification: "Lot clearing, basement excavation, backfill, sediment/silt control, concrete driveway & front steps/railing".to_string(),
            quantity: disturbed_qty,
            unit: "sitework_sqft".to_string(),
        }));
        restored_count += 1;
    }
    if !present_cats.contains("windows_doors") {
        for s in build_openings_items(&resolved, cond) {
            base_mats.push(make_priced_mat(s));
            restored_count += 1;
        }
    }
    if !present_cats.contains("plumbing") {
        for s in build_plumbing_items(&resolved, cond, include_sprinkler_new_build) {
            base_mats.push(make_priced_mat(s));
            restored_count += 1;
        }
    } else if include_sprinkler_new_build
        && !base_mats
            .iter()
            .any(|m| is_fire_sprinkler_material(&m.name.to_ascii_lowercase(), &m.unit.to_ascii_lowercase()))
    {
        base_mats.push(make_priced_mat(ExtractedComponentSpec {
            name: "Mandatory NFPA 13D Automatic Residential Fire Sprinkler System".to_string(),
            category: "plumbing".to_string(),
            specification: "CPVC/PEX fire sprinkler piping, recessed concealed heads, riser valve, backflow preventer & hydraulic calc".to_string(),
            quantity: round_dp(cond, 0),
            unit: "sprinkler_sqft".to_string(),
        }));
        restored_count += 1;
    }
    if !present_cats.contains("electrical") {
        for s in build_electrical_items(&resolved, cond) {
            base_mats.push(make_priced_mat(s));
            restored_count += 1;
        }
    }
    if resolved.permit_scope != "none" {
        let has_tap = base_mats.iter().any(|m| m.unit == "utility_tap_pkg");
        let has_geo = base_mats.iter().any(|m| m.unit == "geotech_pkg");
        for s in build_permit_items(&resolved, cond, permit_specs) {
            if (s.unit == "utility_tap_pkg" && !has_tap)
                || (s.unit == "geotech_pkg" && !has_geo)
                || (s.unit == "permit_pkg" && !present_cats.contains("permits_approvals"))
            {
                base_mats.push(make_priced_mat(s));
                restored_count += 1;
            }
        }
    }
    if resolved.debris_scope != "none" && !present_cats.contains("debris_waste") {
        for s in build_debris_items(&resolved, cond, foot) {
            base_mats.push(make_priced_mat(s));
            restored_count += 1;
        }
    }

    // Step 3: Build canonical new-build labor trades while preserving existing hourly rates & custom chat trades.
    let canonical_hints = reconcile_labor_trades(&[], &resolved, cond, include_sprinkler_new_build);
    let mut base_labs: Vec<PricedLabor> = Vec::with_capacity(canonical_hints.len() + 2);
    let mut matched_existing_indices: HashSet<usize> = HashSet::new();

    for hint in canonical_hints {
        let h_low = hint.trade.to_ascii_lowercase();
        let matched = existing_labor.iter().enumerate().find(|(idx, pl)| {
            if matched_existing_indices.contains(idx) {
                return false;
            }
            let p_low = pl.trade.to_ascii_lowercase();
            (h_low.contains("plumb") && p_low.contains("plumb"))
                || (h_low.contains("electr") && p_low.contains("electr"))
                || (h_low.contains("hvac") && p_low.contains("hvac"))
                || (h_low.contains("sprinkler") && p_low.contains("sprinkler"))
                || ((h_low.contains("drywall") || h_low.contains("ceiling"))
                    && (p_low.contains("drywall") || p_low.contains("ceiling") || p_low.contains("insulation")))
                || (h_low.contains("cabinet")
                    && (p_low.contains("cabinet")
                        || (p_low.contains("interior")
                            && !p_low.contains("partition")
                            && !p_low.contains("drywall"))))
                || (h_low.contains("excavat") && p_low.contains("excavat"))
                || (h_low.contains("foundation") && p_low.contains("foundation"))
                || (h_low.contains("framing") && (p_low.contains("framing") || p_low.contains("carpentry")))
                || (h_low.contains("roof")
                    && !p_low.contains("interior")
                    && !p_low.contains("drywall")
                    && (p_low.contains("roof") || p_low.contains("siding") || p_low.contains("exterior")))
                || ((h_low.contains("debris") || h_low.contains("cleanout"))
                    && (p_low.contains("debris") || p_low.contains("cleanout") || p_low.contains("demolition")))
        });
        if let Some((idx, m)) = matched {
            matched_existing_indices.insert(idx);
            let mut copy = m.clone();
            copy.trade = hint.trade;
            copy.hours = hint.hours;
            base_labs.push(copy);
        } else {
            base_labs.push(make_priced_lab(hint));
        }
    }
    // Retain custom user-added labor trades (e.g. Deck, Bathroom, Solar added via chat)
    for (idx, pl) in existing_labor.iter().enumerate() {
        if matched_existing_indices.contains(&idx) {
            continue;
        }
        let p_low = pl.trade.to_ascii_lowercase();
        if !p_low.contains("general renovation carpentry") && !p_low.contains("general renovation labor") {
            base_labs.push(pl.clone());
        }
    }

    if resolved.project_scope == "renovation" {
        let has_foundation = existing_set.contains("foundation");
        let has_frame = existing_set.contains("structural_frame");
        let has_roof = existing_set.contains("roof_structure");
        let has_exterior = existing_set.contains("exterior_shell");
        let has_site = existing_set.contains("site_utilities");
        let has_vertical = existing_set.contains("vertical_hardscape");
        let has_openings = existing_set.contains("windows_doors");
        let has_mep = existing_set.contains("mep_roughin");

        let base_ceiling_count = base_mats
            .iter()
            .filter(|m| m.category == "ceiling" && m.unit.eq_ignore_ascii_case("sq_ft"))
            .count();
        let mut out_mats: Vec<PricedMaterial> = Vec::with_capacity(base_mats.len() + 4);
        let mut removed_count: usize = 0;

        for mut pm in base_mats {
            let cat = pm.category.as_str();
            let name_low = pm.name.to_ascii_lowercase();
            let unit_low = pm.unit.to_ascii_lowercase();

            if has_foundation && is_foundation_material(cat, &name_low) {
                removed_count += 1;
                continue;
            }
            if has_foundation && has_frame && cat == "masonry_concrete" {
                removed_count += 1;
                continue;
            }
            if has_frame && is_structural_frame_material(cat, &name_low) {
                removed_count += 1;
                continue;
            }
            if has_roof && cat == "roofing" {
                removed_count += 1;
                continue;
            }
            if has_exterior && cat == "exterior" {
                removed_count += 1;
                continue;
            }
            if (has_site || has_vertical)
                && cat == "sitework"
                && !name_low.contains("patio")
                && !name_low.contains("per scope")
            {
                removed_count += 1;
                continue;
            }
            if has_site && is_offsite_utility_material(cat, &name_low, &unit_low) {
                removed_count += 1;
                continue;
            }
            if has_openings && cat == "windows_doors" {
                removed_count += 1;
                continue;
            }
            if (has_foundation || has_frame || has_mep)
                && !keep_sprinkler_in_reno
                && is_fire_sprinkler_material(&name_low, &unit_low)
            {
                removed_count += 1;
                continue;
            }
            let (is_tap, is_geotech) = is_utility_tap_or_geotech_permit(cat, &name_low, &unit_low);
            if (has_site && is_tap) || (has_foundation && is_geotech) {
                removed_count += 1;
                continue;
            }
            // Replace greenfield dumpsters with single Renovation Offset selective demolition line
            if cat == "debris_waste"
                && !name_low.contains("selective interior demolition")
                && !name_low.contains("renovation offset")
            {
                removed_count += 1;
                continue;
            }

            if cat == "permits_approvals" && !is_tap && !is_geotech {
                pm.name = "Renovation / Alteration Building Permit, Trade Permits & Inspections".to_string();
                pm.specification = "Municipal renovation permit review (greenfield impact fees & civil/geotech excluded), interior alteration check & trade inspections".to_string();
                pm.quantity = round_dp((cond / 2000.0).max(1.0) * 0.50, 2).max(0.5);
            }
            if cat == "insulation" {
                if has_roof && has_exterior {
                    pm.name = "Selective Interior Acoustic & Thermal Top-Up Insulation (Existing Exterior Envelope Retained)".to_string();
                    pm.specification = "Existing attic & exterior wall thermal envelope retained; selective interior partition sound batts & localized thermal patching only".to_string();
                    pm.quantity = round_dp((cond * 0.25).max(120.0), 0);
                } else if has_roof || has_exterior {
                    pm.name = "Partial Envelope Thermal & Interior Acoustic Insulation (Retained Envelope Adjusted)".to_string();
                    pm.specification = "Adjusted for retained roof or exterior wall assembly; localized thermal/sound batt replacement".to_string();
                    pm.quantity = round_dp((cond * 0.55).max(150.0), 0);
                }
            }
            if cat == "ceiling" && pm.unit.eq_ignore_ascii_case("sq_ft") {
                let share = ceiling_share_for_item(&name_low, base_ceiling_count);
                if has_roof && has_mep {
                    pm.quantity = round_dp((cond * 0.45 * share).max(60.0), 0);
                } else if has_roof && has_exterior {
                    pm.quantity = round_dp((cond * 0.65 * share).max(75.0), 0);
                }
            }
            if cat == "interior_finishes" && unit_low == "interior_sqft" {
                let area_factor = if has_mep && has_openings {
                    0.72
                } else if has_vertical {
                    0.92
                } else {
                    1.0
                };
                if has_vertical && name_low.contains("stairs") {
                    pm.name = "Interior Drywall, Hardwood / LVP Flooring, Baseboard Trim & Paint (Existing Stairs Retained)".to_string();
                }
                if area_factor < 0.99 {
                    pm.quantity = round_dp((cond * area_factor).max(100.0), 0);
                }
            }
            if has_mep && is_core_whole_house_mep_material(cat, &unit_low) {
                pm.name = format!("{} (Core Trunks Retained — Branch Tie-Ins & Fixture Swaps)", pm.name);
                pm.quantity = round_dp((pm.quantity * 0.42).max(1.0), 2);
            }
            out_mats.push(pm);
        }

        if has_frame {
            out_mats.insert(
                0,
                make_priced_mat(ExtractedComponentSpec {
                    name: "Interior Non-Structural Partition Framing & Structural Patching".to_string(),
                    category: "framing".to_string(),
                    specification: "Existing primary structural shell retained; selective 2x4 interior partition framing, headers & blocking repairs".to_string(),
                    quantity: round_dp(cond * 0.22, 0).max(120.0),
                    unit: "partition_sqft".to_string(),
                }),
            );
        }
        out_mats.push(make_priced_mat(ExtractedComponentSpec {
            name: "Renovation Offset: Patch-and-Blend Finishes (Feathering New Drywall, Trim & Flooring Into Existing)".to_string(),
            category: "interior_finishes".to_string(),
            specification: "Skim-coating, Level-4 drywall feathering, subfloor transitions, trim matching & tie-in blending at existing-to-new boundaries".to_string(),
            quantity: round_dp(cond * 0.18, 0).max(120.0),
            unit: "patch_blend_sqft".to_string(),
        }));
        if resolved.debris_scope != "none" {
            let demo_loads = (cond / 480.0).ceil().max(2.0);
            out_mats.push(make_priced_mat(ExtractedComponentSpec {
                name: "Renovation Offset: Selective Interior Demolition, Dust Containment & Debris Haul-Off".to_string(),
                category: "debris_waste".to_string(),
                specification: "Selective interior tear-out, ZipWall dust barriers, Ram Board floor/stair protection, HEPA negative-air scrubbing & roll-off haul-off".to_string(),
                quantity: demo_loads,
                unit: "debris_load".to_string(),
            }));
        }
        if out_mats.is_empty() {
            out_mats.push(make_priced_mat(ExtractedComponentSpec {
                name: "Interior Renovation Finish & General Repair Allowance".to_string(),
                category: "interior_finishes".to_string(),
                specification: "General interior renovation surfaces, patching, trim & finish paint allowance".to_string(),
                quantity: round_dp(cond * 0.25, 0).max(100.0),
                unit: "interior_sqft".to_string(),
            }));
        }

        let mut out_labs: Vec<PricedLabor> = Vec::with_capacity(base_labs.len() + 1);
        for mut pl in base_labs {
            let low = pl.trade.to_ascii_lowercase();
            if has_site && (low.contains("excavat") || low.contains("grading") || low.contains("silt")) {
                continue;
            }
            if has_foundation
                && (low.contains("foundation") || low.contains("footing") || low.contains("basement"))
                && (has_frame || !low.contains("masonry"))
            {
                continue;
            }
            if has_foundation && has_frame && (low.contains("masonry") || low.contains("blockwork") || low.contains("rebar")) {
                continue;
            }
            if (has_foundation || has_frame || has_mep)
                && !keep_sprinkler_in_reno
                && is_fire_sprinkler_labor(&low)
            {
                continue;
            }
            if has_frame && (low.contains("framing") || low.contains("formwork") || low.contains("rough carpentry")) {
                pl.trade = "Interior Partition Framing & Structural Repair Carpentry".to_string();
                pl.hours = round_dp((pl.hours * 0.35).max(24.0), 1);
            }
            if (low.contains("roof") || low.contains("siding") || low.contains("exterior") || low.contains("brick"))
                && !low.contains("interior")
            {
                if has_roof && has_exterior {
                    continue;
                } else if has_roof {
                    pl.trade = "Exterior Envelope, Siding & Flashing Renovation".to_string();
                    pl.hours = round_dp((pl.hours * 0.55).max(24.0), 1);
                } else if has_exterior {
                    pl.trade = "Roofing Replacement & Exterior Flashing".to_string();
                    pl.hours = round_dp((pl.hours * 0.55).max(24.0), 1);
                }
            }
            if low.contains("insulation") || low.contains("drywall") || low.contains("ceiling") || low.contains("pop") {
                if has_mep && has_roof && has_exterior {
                    pl.trade = "Selective Drywall Patching, Acoustic Insulation & Ceiling Finish".to_string();
                    pl.hours = round_dp((pl.hours * 0.42).max(32.0), 1);
                } else if has_roof && has_exterior {
                    pl.trade = "Interior Drywall, Selective Insulation & Ceiling Finish (Exterior Envelope Retained)".to_string();
                    pl.hours = round_dp((pl.hours * 0.58).max(40.0), 1);
                } else if has_roof || has_exterior {
                    pl.hours = round_dp((pl.hours * 0.78).max(48.0), 1);
                }
            }
            if low.contains("interior")
                && (low.contains("cabinet") || low.contains("floor") || low.contains("trim") || low.contains("paint") || low.contains("stairs"))
            {
                let mut factor = 1.0_f64;
                if has_vertical {
                    factor -= 0.10;
                    pl.trade = pl.trade.replace(", Stairs", "").replace("Stairs, ", "");
                    if !pl.trade.contains("Existing Stairs Retained") {
                        pl.trade = format!("{} (Existing Stairs Retained)", pl.trade);
                    }
                }
                if has_openings {
                    factor -= 0.12;
                }
                if has_mep {
                    factor -= 0.06;
                }
                if factor < 0.99 {
                    pl.hours = round_dp((pl.hours * factor).max(45.0), 1);
                }
            }
            if low.contains("plumb") || low.contains("electr") || low.contains("hvac") || low.contains("mechanical") {
                if has_mep {
                    pl.hours = round_dp((pl.hours * 0.48).max(20.0), 1);
                    pl.trade = format!("{} (Existing Rough-In Trim-Out)", pl.trade);
                } else if has_foundation && has_site && has_frame {
                    pl.hours = round_dp((pl.hours * 0.85).max(32.0), 1);
                }
            }
            if low.contains("debris") || low.contains("cleanout") {
                pl.trade = "Selective Demolition, Dust Containment & Site Cleanout".to_string();
                pl.hours = round_dp((pl.hours * 1.45).max(32.0), 1);
            }
            out_labs.push(pl);
        }

        if out_labs.is_empty() {
            out_labs.push(make_priced_lab(ExtractedLaborHint {
                trade: "General Renovation Carpentry & Interior Finishes".to_string(),
                hours: round_dp(cond * 0.06, 1).max(32.0),
            }));
        }

        // Reconcile existing_structures against final categories so Lean 4 zero-leakage holds
        let final_cats: HashSet<&str> = out_mats.iter().map(|m| m.category.as_str()).collect();
        reconcile_existing_structures_for_lean_categories(&mut resolved, &final_cats);

        let labels: Vec<&str> = resolved
            .existing_structures
            .iter()
            .map(|k| existing_structure_label(k))
            .collect();
        changes.push(format!(
            "Renovation Mode active ({} existing structure(s) in place: {})",
            labels.len(),
            labels.join(", ")
        ));
        if removed_count > 0 {
            changes.push(format!("Excluded {removed_count} new-construction structural item(s)"));
        }
        return (out_mats, out_labs, resolved, changes);
    }

    changes.push("Switched to New Construction (all major structures included)".to_string());
    if restored_count > 0 {
        changes.push(format!("Restored {restored_count} ground-up structural/site line item(s)"));
    }

    let _ = DEFAULT_RENOVATION_EXISTING_STRUCTURES;
    (base_mats, base_labs, resolved, changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schemas::ExtractedBuildingSummary;

    fn austin_loc() -> LocationResponse {
        LocationResponse {
            query: "Austin, TX".into(),
            display_name: "Austin, Texas, United States".into(),
            country_code: "US".into(),
            latitude: 30.2672,
            longitude: -97.7431,
            geocode_source: "local_gazetteer".into(),
            material_multiplier: 0.98,
            material_multiplier_bps: 9800,
            labor_multiplier: 0.95,
            labor_multiplier_bps: 9500,
            currency_code: "USD".into(),
            native_currency_code: "USD".into(),
            fx_rate_from_usd: 1.0,
            fx_source: "base_usd".into(),
        }
    }

    #[test]
    fn reconcile_full_takeoff_and_overrides_produce_all_divisions() {
        let raw = ExtractedDiagramData {
            building_summary: ExtractedBuildingSummary::default(),
            components: vec![ExtractedComponentSpec {
                name: "Wall Studs".into(),
                category: "framing".into(),
                specification: "2x4".into(),
                quantity: 100.0,
                unit: "stud".into(),
            }],
            labor_hints: vec![],
        };
        let spec = BuildSpecOptions {
            override_area: Some(200.0),
            override_area_unit: "sq_m".into(),
            override_stories: Some(2),
            permit_scope: "full_permits".into(),
            debris_scope: "full_debris_haul".into(),
            ..Default::default()
        };

        let (out, resolved) =
            apply_build_spec_to_extraction(&raw, Some(&spec), &austin_loc(), true, None, true);
        let res = resolved.unwrap();
        assert_eq!(res.structure_type, "wood_frame");
        assert_eq!(out.building_summary.stories, 2);
        assert!((out.building_summary.conditioned_sqft - 2152.78).abs() < 0.05);
        assert!(out.components.iter().any(|c| c.category == "plumbing" && c.unit == "sprinkler_sqft"));
        assert!(out.components.iter().any(|c| c.category == "permits_approvals"));
        assert!(out.components.iter().any(|c| c.category == "debris_waste"));
        assert_eq!(out.labor_hints.len(), 11);
    }

    #[test]
    fn renovation_mode_auto_detects_from_plan_and_scope_excludes_existing_and_roundtrips() {
        use crate::diagram_loader::analyze_plan_and_scope_of_work;
        use crate::pricing_engine::{baseline_for_trade, resolve_static_baseline_cents};
        use crate::schemas::BuildingSummary;

        let raw = ExtractedDiagramData {
            building_summary: ExtractedBuildingSummary {
                conditioned_sqft: 2200.0,
                footprint_sqft: 1200.0,
                stories: 2,
                ..Default::default()
            },
            components: vec![ExtractedComponentSpec {
                name: "Wall Studs".into(),
                category: "framing".into(),
                specification: "2x4".into(),
                quantity: 100.0,
                unit: "stud".into(),
            }],
            labor_hints: vec![],
        };

        let sa = analyze_plan_and_scope_of_work(
            "INTERIOR RENOVATION — EXISTING FOUNDATION, FRAMING, ROOF AND EXTERIOR TO REMAIN",
            "Add 260 sqft composite deck and Level 2 EV charger. Replace interior kitchen and baths.",
            "",
        );
        let auto_spec = BuildSpecOptions {
            project_scope: "auto".into(),
            scope_of_work: sa.user_scope_of_work_text.clone(),
            ..Default::default()
        };

        let (reno_out, resolved_opt) = apply_build_spec_to_extraction_with_scope(
            &raw,
            Some(&auto_spec),
            &austin_loc(),
            true,
            None,
            Some(&sa),
            false,
        );
        let res = resolved_opt.unwrap();
        assert_eq!(res.project_scope, "renovation");
        assert!(!reno_out.components.is_empty());
        assert!(!reno_out.labor_hints.is_empty());
        // Foundation, roof, exterior excluded; interior partition patching + selective demo + deck + EV charger added!
        assert!(!reno_out.components.iter().any(|c| c.category == "foundation"));
        assert!(!reno_out.components.iter().any(|c| c.category == "roofing"));
        assert!(!reno_out.components.iter().any(|c| c.category == "exterior"));
        assert!(reno_out.components.iter().any(|c| c.name.to_ascii_lowercase().contains("selective interior demolition")));
        assert!(reno_out.components.iter().any(|c| c.name.to_ascii_lowercase().contains("deck")));
        assert!(reno_out.components.iter().any(|c| c.name.to_ascii_lowercase().contains("ev charger")));

        // Toggle already-priced lines back to new_build and verify ground-up structural items restore cleanly
        let priced_mats: Vec<PricedMaterial> = reno_out
            .components
            .iter()
            .map(|c| {
                let b = resolve_static_baseline_cents(&c.name, &c.category, &c.unit).max(100);
                PricedMaterial {
                    name: c.name.clone(),
                    category: c.category.clone(),
                    specification: c.specification.clone(),
                    quantity: c.quantity,
                    unit: c.unit.clone(),
                    base_unit_cost_cents: b,
                    pricing_source: PricingSource::RegionalBaselineFallback,
                    source_name: "baseline".into(),
                    source_url: None,
                    fallback_reason: None,
                    low_unit_cost_cents: None,
                    high_unit_cost_cents: None,
                    retailer_quotes: Vec::new(),
                    search_model_used: None,
                    static_baseline_cents: b,
                }
            })
            .collect();
        let priced_labs: Vec<PricedLabor> = reno_out
            .labor_hints
            .iter()
            .map(|l| PricedLabor {
                trade: l.trade.clone(),
                hours: l.hours,
                base_hourly_rate_cents: baseline_for_trade(&l.trade).0,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "baseline".into(),
                source_url: None,
                fallback_reason: None,
            })
            .collect();
        let bsum = BuildingSummary {
            building_type: "Single-Family Residential".into(),
            stories: 2,
            footprint_sqft: 1200.0,
            conditioned_sqft: 2200.0,
            dimensions_ft: "40 x 30".into(),
            rooms: vec!["Living".into(), "Kitchen".into()],
            vision_notes: String::new(),
            detected_address: None,
        };
        let mut nb_spec = res.clone();
        nb_spec.project_scope = "new_build".into();
        nb_spec.existing_structures.clear();
        let (nb_mats, nb_labs, nb_res, _) = apply_project_scope_to_priced_lines(
            &priced_mats,
            &priced_labs,
            &bsum,
            &austin_loc(),
            &nb_spec,
            None,
            false,
            resolve_static_baseline_cents,
            |t| baseline_for_trade(t).0,
        );
        assert_eq!(nb_res.project_scope, "new_build");
        assert!(nb_mats.iter().any(|m| m.category == "foundation"));
        assert!(nb_mats.iter().any(|m| m.category == "roofing"));
        assert!(nb_mats.iter().any(|m| m.category == "exterior"));
        assert!(nb_labs.len() >= 9);
    }

    #[test]
    fn lanham_md_renovation_aligns_with_benchmark_and_roundtrips_idempotently() {
        use crate::benchmarks::evaluate_benchmark_alignment_with_scope;
        use crate::estimator::build_tiered_estimates;
        use crate::pricing_engine::{baseline_for_trade, resolve_static_baseline_cents};
        use crate::schemas::{BuildingSummary, RENOVATION_OFFSET_CONTINGENCY_BPS};

        let lanham_loc = LocationResponse {
            query: "9114 Sheridan St, Lanham, MD 20706".into(),
            display_name:
                "9114 Sheridan Street, Lanham, Prince George's County, Maryland, 20706, United States"
                    .into(),
            country_code: "US".into(),
            latitude: 38.9759,
            longitude: -76.8533,
            geocode_source: "nominatim".into(),
            material_multiplier: 1.14,
            material_multiplier_bps: 11400,
            labor_multiplier: 1.20,
            labor_multiplier_bps: 12000,
            currency_code: "USD".into(),
            native_currency_code: "USD".into(),
            fx_rate_from_usd: 1.0,
            fx_source: "usd_base".into(),
        };
        let raw = ExtractedDiagramData {
            building_summary: ExtractedBuildingSummary {
                conditioned_sqft: 2291.0,
                footprint_sqft: 1211.0,
                stories: 2,
                ..Default::default()
            },
            components: vec![ExtractedComponentSpec {
                name: "Wall Studs".into(),
                category: "framing".into(),
                specification: "2x6".into(),
                quantity: 200.0,
                unit: "stud".into(),
            }],
            labor_hints: vec![],
        };
        let permit = PermitSpecsDetected {
            detected_sqft: Some(2291.0),
            upper_sqft: Some(1211.0),
            lower_sqft: Some(1080.0),
            has_fire_sprinkler_nfpa13d: true,
            has_wssc_or_public_utility_tap: true,
            has_geotech_certification: true,
            has_brick_veneer: true,
            has_finished_basement: true,
            ..Default::default()
        };
        let reno_spec = BuildSpecOptions {
            project_scope: "renovation".into(),
            existing_structures: DEFAULT_RENOVATION_EXISTING_STRUCTURES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            permit_scope: "full_permits".into(),
            debris_scope: "full_debris_haul".into(),
            ..Default::default()
        };

        let (reno_out, res_opt) = apply_build_spec_to_extraction_with_scope(
            &raw,
            Some(&reno_spec),
            &lanham_loc,
            true,
            Some(&permit),
            None,
            true,
        );
        let res = res_opt.unwrap();
        assert_eq!(res.project_scope, "renovation");
        // Zero duplicate dumpsters (only 1 debris_waste item: Selective Interior Demolition)
        let debris_items: Vec<_> = reno_out
            .components
            .iter()
            .filter(|c| c.category == "debris_waste")
            .collect();
        assert_eq!(debris_items.len(), 1);
        assert!(debris_items[0].name.contains("Selective Interior Demolition"));
        // No greenfield NFPA 13D sprinkler billed unless explicitly requested in Scope of Work
        assert!(!reno_out.components.iter().any(|c| c.unit == "sprinkler_sqft"));
        assert!(!reno_out.labor_hints.iter().any(|l| l.trade.contains("Sprinkler")));
        // Zero sitework or structural masonry leakage
        assert!(!reno_out.components.iter().any(|c| c.category == "sitework"));
        assert!(!reno_out.components.iter().any(|c| c.category == "masonry_concrete"));
        // Dedicated partition & patch-blend units
        assert!(reno_out.components.iter().any(|c| c.unit == "partition_sqft"));
        assert!(reno_out.components.iter().any(|c| c.unit == "patch_blend_sqft"));

        let priced_mats: Vec<PricedMaterial> = reno_out
            .components
            .iter()
            .map(|c| {
                let b = resolve_static_baseline_cents(&c.name, &c.category, &c.unit).max(100);
                PricedMaterial {
                    name: c.name.clone(),
                    category: c.category.clone(),
                    specification: c.specification.clone(),
                    quantity: c.quantity,
                    unit: c.unit.clone(),
                    base_unit_cost_cents: b,
                    pricing_source: PricingSource::RegionalBaselineFallback,
                    source_name: "baseline".into(),
                    source_url: None,
                    fallback_reason: None,
                    low_unit_cost_cents: None,
                    high_unit_cost_cents: None,
                    retailer_quotes: Vec::new(),
                    search_model_used: None,
                    static_baseline_cents: b,
                }
            })
            .collect();
        let priced_labs: Vec<PricedLabor> = reno_out
            .labor_hints
            .iter()
            .map(|l| PricedLabor {
                trade: l.trade.clone(),
                hours: l.hours,
                base_hourly_rate_cents: baseline_for_trade(&l.trade).0,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "baseline".into(),
                source_url: None,
                fallback_reason: None,
            })
            .collect();
        let bsum = BuildingSummary {
            building_type: "Single-Family Residential".into(),
            stories: 2,
            footprint_sqft: 1211.0,
            conditioned_sqft: 2291.0,
            dimensions_ft: "44 x 28".into(),
            rooms: vec!["Living".into(), "Kitchen".into()],
            vision_notes: String::new(),
            detected_address: Some("9114 SHERIDAN ST., LANHAM, MD 20706".into()),
        };

        let tiered = build_tiered_estimates(
            &bsum,
            &lanham_loc,
            &priced_mats,
            &priced_labs,
            RENOVATION_OFFSET_CONTINGENCY_BPS,
        );
        let bench = evaluate_benchmark_alignment_with_scope(
            &lanham_loc,
            2291.0,
            &tiered.low.totals,
            &tiered.medium.totals,
            &tiered.high.totals,
            &tiered.low.materials,
            &tiered.medium.materials,
            &tiered.high.materials,
            &tiered.low.labor,
            &tiered.medium.labor,
            &tiered.high.labor,
            None,
            Some(2026),
            "renovation",
            &res.existing_structures,
        );
        assert!(
            bench.in_benchmark_range,
            "Lanham MD 2,291 sf Renovation Medium (${:.2}) must align with regional Renovation benchmark (mid=${:.2}, var={:+.1}%)",
            tiered.medium.totals.grand_total_usd,
            bench.benchmark_total_mid_usd,
            bench.variance_vs_mid_pct
        );
        assert!(
            bench.variance_vs_mid_pct.abs() <= 15.0,
            "Expected Lanham Renovation variance within ±15% of mid, got {:+.1}% (${:.2} vs ${:.2})",
            bench.variance_vs_mid_pct,
            tiered.medium.totals.grand_total_usd,
            bench.benchmark_total_mid_usd
        );

        // Idempotent multi-preset round-trip: Major -> Light -> Gut -> New Build -> Major
        let mut light_spec = res.clone();
        light_spec.existing_structures = vec![
            "foundation", "structural_frame", "roof_structure", "exterior_shell",
            "site_utilities", "vertical_hardscape", "windows_doors", "mep_roughin",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let (light_m, light_l, _, _) = apply_project_scope_to_priced_lines(
            &priced_mats, &priced_labs, &bsum, &lanham_loc, &light_spec, Some(&permit), true,
            resolve_static_baseline_cents, |t| baseline_for_trade(t).0,
        );

        let mut gut_spec = res.clone();
        gut_spec.existing_structures = vec!["foundation".into(), "structural_frame".into(), "site_utilities".into()];
        let (gut_m, gut_l, _, _) = apply_project_scope_to_priced_lines(
            &light_m, &light_l, &bsum, &lanham_loc, &gut_spec, Some(&permit), true,
            resolve_static_baseline_cents, |t| baseline_for_trade(t).0,
        );
        // Structural Gut must restore roofing, exterior, windows_doors, and roofing/exterior labor!
        assert!(gut_m.iter().any(|m| m.category == "roofing"));
        assert!(gut_m.iter().any(|m| m.category == "exterior"));
        assert!(gut_m.iter().any(|m| m.category == "windows_doors"));
        assert!(gut_l.iter().any(|l| l.trade.to_ascii_lowercase().contains("roof")));

        let mut nb_spec = res.clone();
        nb_spec.project_scope = "new_build".into();
        nb_spec.existing_structures.clear();
        let (nb_m, nb_l, _, _) = apply_project_scope_to_priced_lines(
            &gut_m, &gut_l, &bsum, &lanham_loc, &nb_spec, Some(&permit), true,
            resolve_static_baseline_cents, |t| baseline_for_trade(t).0,
        );
        assert!(nb_m.iter().any(|m| m.unit == "sprinkler_sqft"));
        assert!(nb_m.iter().any(|m| m.category == "debris_waste"));
        assert!(nb_l.iter().any(|l| l.trade.contains("Sprinkler")));

        let (major2_m, major2_l, _, _) = apply_project_scope_to_priced_lines(
            &nb_m, &nb_l, &bsum, &lanham_loc, &res, Some(&permit), true,
            resolve_static_baseline_cents, |t| baseline_for_trade(t).0,
        );
        let t_major2 = build_tiered_estimates(
            &bsum, &lanham_loc, &major2_m, &major2_l, RENOVATION_OFFSET_CONTINGENCY_BPS,
        );
        // Round-trip back to Major Structures must produce identical grand total within $1!
        assert!(
            (t_major2.medium.totals.grand_total_usd - tiered.medium.totals.grand_total_usd).abs() < 1.0,
            "Round-trip Major Structures drifted: initial=${:.2}, after round-trip=${:.2}",
            tiered.medium.totals.grand_total_usd,
            t_major2.medium.totals.grand_total_usd
        );
        // Brick veneer permit spec must survive Structural Gut / New Build restoration!
        assert!(
            nb_m.iter().any(|m| m.unit == "brick_veneer_sqft"),
            "Brick veneer exterior item should restore on New Build when permit_specs.has_brick_veneer is true"
        );
    }

    #[test]
    fn scope_roundtrip_preserves_custom_addons_and_hybrid_ceiling_split_without_inflation() {
        use crate::pricing_engine::{baseline_for_trade, resolve_static_baseline_cents};
        use crate::schemas::BuildingSummary;

        let raw = ExtractedDiagramData {
            building_summary: ExtractedBuildingSummary {
                conditioned_sqft: 2000.0,
                footprint_sqft: 1000.0,
                stories: 2,
                ..Default::default()
            },
            components: vec![ExtractedComponentSpec {
                name: "Wall Studs".into(),
                category: "framing".into(),
                specification: "2x4".into(),
                quantity: 100.0,
                unit: "stud".into(),
            }],
            labor_hints: vec![],
        };
        let reno_spec = BuildSpecOptions {
            project_scope: "renovation".into(),
            existing_structures: DEFAULT_RENOVATION_EXISTING_STRUCTURES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            ceiling_type: "pop_and_suspended".into(),
            scope_of_work: "Add 260 sqft composite deck, concrete patio, and Level 2 EV charger.".into(),
            ..Default::default()
        };
        let (reno_out, res_opt) = apply_build_spec_to_extraction_with_scope(
            &raw,
            Some(&reno_spec),
            &austin_loc(),
            true,
            None,
            None,
            false,
        );
        let res = res_opt.unwrap();
        let priced_mats: Vec<PricedMaterial> = reno_out
            .components
            .iter()
            .map(|c| {
                let b = resolve_static_baseline_cents(&c.name, &c.category, &c.unit).max(100);
                PricedMaterial {
                    name: c.name.clone(),
                    category: c.category.clone(),
                    specification: c.specification.clone(),
                    quantity: c.quantity,
                    unit: c.unit.clone(),
                    base_unit_cost_cents: b,
                    pricing_source: PricingSource::RegionalBaselineFallback,
                    source_name: "baseline".into(),
                    source_url: None,
                    fallback_reason: None,
                    low_unit_cost_cents: None,
                    high_unit_cost_cents: None,
                    retailer_quotes: Vec::new(),
                    search_model_used: None,
                    static_baseline_cents: b,
                }
            })
            .collect();
        let priced_labs: Vec<PricedLabor> = reno_out
            .labor_hints
            .iter()
            .map(|l| PricedLabor {
                trade: l.trade.clone(),
                hours: l.hours,
                base_hourly_rate_cents: baseline_for_trade(&l.trade).0,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "baseline".into(),
                source_url: None,
                fallback_reason: None,
            })
            .collect();
        let bsum = BuildingSummary {
            building_type: "Single-Family Residential".into(),
            stories: 2,
            footprint_sqft: 1000.0,
            conditioned_sqft: 2000.0,
            dimensions_ft: "40 x 25".into(),
            rooms: vec!["Living".into(), "Kitchen".into()],
            vision_notes: String::new(),
            detected_address: None,
        };

        // 1. Switch to Light Remodel (mep_roughin retained) -> EV charger qty MUST stay 1.0 (not 2.38!)
        let mut light_spec = res.clone();
        light_spec.existing_structures = vec![
            "foundation", "structural_frame", "roof_structure", "exterior_shell",
            "site_utilities", "vertical_hardscape", "windows_doors", "mep_roughin",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let (light_m, light_l, _, _) = apply_project_scope_to_priced_lines(
            &priced_mats, &priced_labs, &bsum, &austin_loc(), &light_spec, None, false,
            resolve_static_baseline_cents, |t| baseline_for_trade(t).0,
        );
        let ev_light = light_m
            .iter()
            .find(|m| m.name.to_ascii_lowercase().contains("ev charger"))
            .expect("EV charger must remain in Light Remodel");
        assert!((ev_light.quantity - 1.0).abs() < 0.01, "EV charger qty mutated: {}", ev_light.quantity);
        assert!(
            !ev_light.name.contains("Core Trunks Retained"),
            "Specialty EV charger add-on must not be relabeled as Core Trunks Retained"
        );

        // 2. Switch from Light Remodel to New Build ->
        //    - EV charger MUST stay qty 1.0 (never 2.38!)
        //    - Primary structural framing (framing_sqft) AND primary sitework (sitework_sqft) MUST restore despite Deck & Patio!
        //    - Hybrid POP + Suspended ceiling total MUST sum to ~1920 sq ft (96% of 2000), NEVER 3840 sq ft!
        let mut nb_spec = res.clone();
        nb_spec.project_scope = "new_build".into();
        nb_spec.existing_structures.clear();
        let (nb_m, _, _, _) = apply_project_scope_to_priced_lines(
            &light_m, &light_l, &bsum, &austin_loc(), &nb_spec, None, false,
            resolve_static_baseline_cents, |t| baseline_for_trade(t).0,
        );
        let ev_nb = nb_m
            .iter()
            .find(|m| m.name.to_ascii_lowercase().contains("ev charger"))
            .expect("EV charger must survive toggle to New Build");
        assert!((ev_nb.quantity - 1.0).abs() < 0.01, "EV charger inflated to {}", ev_nb.quantity);
        assert!(
            nb_m.iter().any(|m| m.unit == "framing_sqft"),
            "Primary framing_sqft must restore even when a custom Deck is in framing category"
        );
        assert!(
            nb_m.iter().any(|m| m.unit == "sitework_sqft"),
            "Primary sitework_sqft must restore even when a custom Patio is in sitework category"
        );
        let ceil_sum: f64 = nb_m
            .iter()
            .filter(|m| m.category == "ceiling")
            .map(|m| m.quantity)
            .sum();
        assert!(
            (ceil_sum - 1920.0).abs() <= 5.0,
            "Hybrid POP+Suspended ceiling must total ~1920 sq ft (not double to 3840), got {ceil_sum}"
        );
    }
}
