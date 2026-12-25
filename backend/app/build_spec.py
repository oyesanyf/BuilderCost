from __future__ import annotations

import math
from typing import Optional

from app.schemas import (
    BuildSpecOptions,
    ExtractedBuildingSummary,
    ExtractedComponentSpec,
    ExtractedDiagramData,
    ExtractedLaborHint,
    LocationResponse,
    PermitSpecsDetected,
)

# Regions where reinforced concrete + cement/sandcrete block masonry is standard residential construction
_MASONRY_DOMINANT_COUNTRIES = {
    "NG", "GH", "KE", "ZA", "TZ", "UG", "RW", "EG", "MA", "SN", "CI", "CM",
    "IN", "PK", "BD", "PH", "VN", "TH", "ID", "MY", "CN",
    "MX", "BR", "CO", "AR", "CL", "JM", "TT",
    "AE", "SA", "IL", "TR", "ES", "IT", "PT", "DE", "FR", "NL", "BE", "PL", "GB", "IE",
}

_SQM_TO_SQFT = 10.7639


def has_explicit_spec_choices(spec: Optional[BuildSpecOptions]) -> bool:
    """Return True if the caller supplied any non-auto build spec or area/story override."""
    if spec is None:
        return False
    dropdown_fields = (
        spec.project_mode,
        spec.renovation_scope,
        spec.structure_type,
        spec.rebar_spec,
        spec.ceiling_type,
        spec.roofing_type,
        spec.doors_type,
        spec.windows_type,
        spec.plumbing_type,
        spec.electrical_type,
        spec.permit_scope,
        spec.debris_scope,
    )
    if any(val != "auto" for val in dropdown_fields):
        return True
    if spec.addition_sqft is not None and spec.addition_sqft > 0:
        return True
    if (spec.renovation_rooms or "").strip():
        return True
    if spec.override_area is not None and spec.override_area > 0:
        return True
    if spec.override_stories is not None and spec.override_stories >= 1:
        return True
    return False


def resolve_build_spec(
    spec: BuildSpecOptions,
    location: LocationResponse,
) -> BuildSpecOptions:
    """Resolve any 'auto' fields into concrete region-appropriate defaults for synthesis."""
    cc = (location.country_code or "US").upper()
    is_masonry_region = cc in _MASONRY_DOMINANT_COUNTRIES
    is_tropical_intl = cc in {"NG", "GH", "KE", "TZ", "UG", "RW", "SN", "CI", "CM", "JM", "TT", "PH", "IN"}

    structure = spec.structure_type
    if structure == "auto":
        structure = "cement_block_rc" if is_masonry_region else "wood_frame"

    rebar = spec.rebar_spec
    if rebar == "auto":
        rebar = "standard_rc_beams" if structure in ("cement_block_rc", "clay_brick_rc", "steel_frame") else "foundation_only"

    ceiling = spec.ceiling_type
    if ceiling == "auto":
        ceiling = "pop_ceiling" if is_tropical_intl else "drywall_ceiling"

    roofing = spec.roofing_type
    if roofing == "auto":
        roofing = "longspan_aluminum" if is_tropical_intl else ("clay_concrete_tile" if cc in {"GB", "DE", "FR", "ES", "IT"} else "asphalt_shingles")

    doors = spec.doors_type
    if doors == "auto":
        doors = "security_steel_flush" if is_tropical_intl else "standard_composite"

    windows = spec.windows_type
    if windows == "auto":
        windows = "aluminum_casement" if is_tropical_intl else "vinyl_double_pane"

    plumbing = spec.plumbing_type
    if plumbing == "auto":
        plumbing = "borehole_tank_septic" if cc in {"NG", "GH", "KE", "TZ", "UG", "RW"} else "standard_concealed"

    electrical = spec.electrical_type
    if electrical == "auto":
        electrical = "solar_inverter_ready" if cc in {"NG", "GH", "KE", "ZA"} else "standard_conduit"

    permit_scope = spec.permit_scope if spec.permit_scope != "auto" else "full_permits"
    debris_scope = spec.debris_scope if spec.debris_scope != "auto" else "full_debris_haul"

    return spec.model_copy(
        update={
            "display_currency": location.currency_code,
            "structure_type": structure,
            "rebar_spec": rebar,
            "ceiling_type": ceiling,
            "roofing_type": roofing,
            "doors_type": doors,
            "windows_type": windows,
            "plumbing_type": plumbing,
            "electrical_type": electrical,
            "permit_scope": permit_scope,
            "debris_scope": debris_scope,
        }
    )


def format_build_spec_prompt_notes(spec: Optional[BuildSpecOptions]) -> str:
    """Summarize explicit user dropdown selections so Stage 2 AI extraction matches them."""
    if not has_explicit_spec_choices(spec) or spec is None:
        return ""
    lines = ["Developer-Selected Construction Specifications (honor these materials/systems):"]
    if spec.project_mode != "auto":
        lines.append(f"- Project Mode: {spec.project_mode}")
    if spec.renovation_scope != "auto":
        lines.append(f"- Renovation / Remodel Scope: {spec.renovation_scope}")
    if spec.addition_sqft and spec.addition_sqft > 0:
        lines.append(f"- New Addition Area: {round(spec.addition_sqft, 1)} sq ft")
    if (spec.renovation_rooms or "").strip():
        lines.append(f"- Target Remodel Rooms: {spec.renovation_rooms.strip()}")
    if spec.structure_type != "auto":
        lines.append(f"- Wall / Structure System: {spec.structure_type}")
    if spec.rebar_spec != "auto":
        lines.append(f"- Beams, Columns & Slab Reinforcement Rods: {spec.rebar_spec}")
    if spec.ceiling_type != "auto":
        lines.append(f"- Ceiling System: {spec.ceiling_type}")
    if spec.roofing_type != "auto":
        lines.append(f"- Roofing System: {spec.roofing_type}")
    if spec.doors_type != "auto":
        lines.append(f"- Doors Spec: {spec.doors_type}")
    if spec.windows_type != "auto":
        lines.append(f"- Windows Spec: {spec.windows_type}")
    if spec.plumbing_type != "auto":
        lines.append(f"- Plumbing Scope: {spec.plumbing_type}")
    if spec.electrical_type != "auto":
        lines.append(f"- Electrical Scope: {spec.electrical_type}")
    if spec.permit_scope != "auto":
        lines.append(f"- Permits & Approvals: {spec.permit_scope}")
    if spec.debris_scope != "auto":
        lines.append(f"- Debris Collection & Waste Hauling: {spec.debris_scope}")
    if spec.override_area and spec.override_area > 0:
        sqft = spec.override_area * _SQM_TO_SQFT if spec.override_area_unit == "sq_m" else spec.override_area
        lines.append(f"- Target Conditioned Area: {round(sqft, 1)} sq ft ({spec.override_area} {spec.override_area_unit})")
    if spec.override_stories and spec.override_stories >= 1:
        lines.append(f"- Number of Floors / Stories: {spec.override_stories}")
    return "\n".join(lines)


def _replace_categories(
    comps: list[ExtractedComponentSpec],
    drop_categories: set[str],
    additions: list[ExtractedComponentSpec],
    drop_name_keywords: tuple[str, ...] = (),
    protected_categories: set[str] | None = None,
) -> list[ExtractedComponentSpec]:
    protected = protected_categories or set()
    kept: list[ExtractedComponentSpec] = []
    for c in comps:
        if c.category in drop_categories:
            continue
        if (
            c.category not in protected
            and drop_name_keywords
            and any(k in c.name.lower() for k in drop_name_keywords)
        ):
            continue
        kept.append(c)
    return kept + additions


def _build_structure_items(
    resolved: BuildSpecOptions,
    cond: float,
    foot: float,
    stories: int,
) -> list[ExtractedComponentSpec]:
    is_multi_deck = stories >= 2 or resolved.rebar_spec == "heavy_suspended_slab"

    if resolved.structure_type in ("cement_block_rc", "clay_brick_rc"):
        cement_bags = max(120.0, round(cond * (0.58 if is_multi_deck else 0.44), 0))
        wall_units = max(1200.0, round(cond * (3.1 if resolved.structure_type == "cement_block_rc" else 7.2), 0))
        wall_name = (
            "Sandcrete / Concrete Masonry Blocks (9-in & 6-in)"
            if resolved.structure_type == "cement_block_rc"
            else "Fired Clay Structural Bricks"
        )
        rebar_rods = max(
            70.0,
            round(
                cond * (0.19 if resolved.rebar_spec == "heavy_suspended_slab" else (0.145 if is_multi_deck else 0.095)),
                0,
            ),
        )
        gravel_tonnes = max(18.0, round(cond * (0.052 if is_multi_deck else 0.038), 1))
        sand_tonnes = max(24.0, round(cond * (0.072 if is_multi_deck else 0.055), 1))
        formwork_sqft = max(350.0, round(foot * (1.55 if is_multi_deck else 0.70), 0))

        return [
            ExtractedComponentSpec(
                name="Portland Cement (50kg Bags — Footings, RC Frame, Mortar & Plaster)",
                category="masonry_concrete",
                specification="Grade 42.5N Portland cement for foundation, columns, beams, blockwork & plastering",
                quantity=cement_bags,
                unit="50kg_bag",
            ),
            ExtractedComponentSpec(
                name=wall_name,
                category="masonry_concrete",
                specification="Load-bearing exterior & interior masonry partition walls",
                quantity=wall_units,
                unit="block",
            ),
            ExtractedComponentSpec(
                name="High-Tensile Steel Reinforcement Rods (Rebar for Beams, Columns & Slab)",
                category="masonry_concrete",
                specification=(
                    "16mm & 12mm high-tensile main bars + 10mm/8mm stirrups & binding wire (12m lengths)"
                    if resolved.rebar_spec != "foundation_only"
                    else "12mm foundation footing & ground-beam rebar rods (12m lengths)"
                ),
                quantity=rebar_rods,
                unit="12m_rod",
            ),
            ExtractedComponentSpec(
                name="Crushed Granite / Gravel Aggregate (3/4-in Concrete Stone)",
                category="masonry_concrete",
                specification="Washed granite chippings for footings, beams, columns & floor slabs",
                quantity=gravel_tonnes,
                unit="tonne",
            ),
            ExtractedComponentSpec(
                name="Sharp Concrete Sand & Fine Plastering Sand",
                category="masonry_concrete",
                specification="Washed sharp river sand for concrete/block mortar + soft plaster sand",
                quantity=sand_tonnes,
                unit="tonne",
            ),
            ExtractedComponentSpec(
                name="Timber Formwork, Shuttering Boards & Props (Beams & Decking)",
                category="framing",
                specification="Marine plywood / formwork planks & steel/bamboo props for RC beams and slabs",
                quantity=formwork_sqft,
                unit="sq_ft",
            ),
        ]

    if resolved.structure_type == "steel_frame":
        concrete_cy = max(28.0, round(foot * 0.044, 1))
        rebar_rods = max(65.0, round(cond * 0.095, 0))
        gravel_tonnes = max(18.0, round(foot * 0.036, 1))
        sand_tonnes = max(14.0, round(foot * 0.025, 1))
        steel_sqft = max(300.0, round(cond, 0))
        return [
            ExtractedComponentSpec(
                name="Ready-Mix Concrete Footings, Foundation Walls & Slab (4000 PSI)",
                category="foundation",
                specification="Reinforced foundation footings, stem walls, waterproofing & slab-on-grade",
                quantity=concrete_cy,
                unit="cu_yd",
            ),
            ExtractedComponentSpec(
                name="Steel Reinforcement Rods (Rebar for Footings, Beams & Anchor Bolts)",
                category="masonry_concrete",
                specification="16mm/12mm deformed rebar rods (12m lengths) & foundation anchors",
                quantity=rebar_rods,
                unit="12m_rod",
            ),
            ExtractedComponentSpec(
                name="Crushed Gravel Sub-Base & Bedding Sand",
                category="masonry_concrete",
                specification="Compacted crushed stone & sharp concrete sand",
                quantity=round(gravel_tonnes + sand_tonnes, 1),
                unit="tonne",
            ),
            ExtractedComponentSpec(
                name="Structural Steel I-Beams, Columns & Metal Decking",
                category="framing",
                specification="A992 structural steel frame members, bracing + galvanized floor/roof decking",
                quantity=steel_sqft,
                unit="sq_ft",
            ),
        ]

    # Wood Frame (US / North America residential standard — full NAHB/RSMeans assembly)
    # Footings + 8"-10" poured concrete basement/stem walls + slab (~0.058 cu_yd per footprint sf)
    concrete_cy = max(28.0, round(foot * (0.058 if stories >= 2 else 0.044), 1))
    rebar_rods = max(45.0, round(foot * (0.062 if stories >= 2 else 0.042), 0))
    gravel_tonnes = max(18.0, round(foot * 0.036, 1))
    sand_tonnes = max(12.0, round(foot * 0.020, 1))
    items = [
        ExtractedComponentSpec(
            name="Concrete Footings, 8-in/10-in Poured Foundation Walls & 4000 PSI Slab",
            category="foundation",
            specification="Excavated reinforced footings, poured concrete basement/stem walls, concrete ledge & slab",
            quantity=concrete_cy,
            unit="cu_yd",
        ),
        ExtractedComponentSpec(
            name="Foundation Waterproofing, Interior Perimeter Drain Tile & Sump Pump",
            category="foundation",
            specification="Exterior damp-proofing membrane, interior footing drain tile, gravel bed & sump crock/pump",
            quantity=1.0,
            unit="waterproof_pkg",
        ),
        ExtractedComponentSpec(
            name="Foundation & Grade-Beam Steel Rebar Rods (#4/#5 / 12mm–16mm)",
            category="masonry_concrete",
            specification="Deformed steel reinforcement bars for footings, foundation walls, piers & slab mesh",
            quantity=rebar_rods,
            unit="12m_rod",
        ),
        ExtractedComponentSpec(
            name="Crushed Gravel Sub-Base, Perimeter Drain Stone & Bedding Sand",
            category="masonry_concrete",
            specification="Washed #57 crushed stone drainage base under slab & foundation drains + concrete sand",
            quantity=round(gravel_tonnes + sand_tonnes, 1),
            unit="tonne",
        ),
        ExtractedComponentSpec(
            name="Complete 2x6 Wood Framing Lumber, Engineered Floor Joists, Roof Trusses & OSB Sheathing",
            category="framing",
            specification="Kiln-dried 2x6 exterior & 2x4 interior framing, engineered I-joists, prefabricated roof trusses & 7/16-in OSB sheathing",
            quantity=round(cond, 0),
            unit="framing_sqft",
        ),
    ]
    return items


def _build_ceiling_items(resolved: BuildSpecOptions, cond: float) -> list[ExtractedComponentSpec]:
    ceil_area = max(150.0, round(cond * 0.96, 0))
    if resolved.ceiling_type == "pop_ceiling":
        return [
            ExtractedComponentSpec(
                name="POP (Plaster of Paris) Decorative Cast Ceiling",
                category="ceiling",
                specification="Casting POP bags, hemp fiber, recessed cove moldings, cornices & wall screeding",
                quantity=ceil_area,
                unit="sq_ft",
            )
        ]
    if resolved.ceiling_type == "suspended_grid":
        return [
            ExtractedComponentSpec(
                name="Suspended Acoustic / Gypsum Grid Ceiling System",
                category="ceiling",
                specification="Galvanized T-bar suspension grid, hanger wires & moisture-resistant ceiling tiles",
                quantity=ceil_area,
                unit="sq_ft",
            )
        ]
    if resolved.ceiling_type == "pop_and_suspended":
        pop_area = round(ceil_area * 0.55, 0)
        susp_area = max(50.0, round(ceil_area - pop_area, 0))
        return [
            ExtractedComponentSpec(
                name="POP (Plaster of Paris) Ceiling — Living, Dining & Primary Suite",
                category="ceiling",
                specification="Custom cast POP recessed ceiling with LED cove trim & fiber reinforcement",
                quantity=pop_area,
                unit="sq_ft",
            ),
            ExtractedComponentSpec(
                name="Suspended Grid Ceiling — Bedrooms, Baths & Corridors",
                category="ceiling",
                specification="Suspended gypsum/acoustic ceiling grid tiles with galvanized runners",
                quantity=susp_area,
                unit="sq_ft",
            ),
        ]
    if resolved.ceiling_type == "pvc_ceiling":
        return [
            ExtractedComponentSpec(
                name="PVC Interlocking Ceiling Panels & Timber Battens",
                category="ceiling",
                specification="Waterproof PVC ceiling boards, edge trims & treated wood noggins",
                quantity=ceil_area,
                unit="sq_ft",
            )
        ]
    return [
        ExtractedComponentSpec(
            name="Gypsum Plasterboard / Drywall Ceiling Assembly (5/8-in Fire-Rated)",
            category="ceiling",
            specification="5/8-in ceiling drywall, corner bead, tape, Level-4 joint compound & primer",
            quantity=ceil_area,
            unit="sq_ft",
        )
    ]


def _build_roofing_items(resolved: BuildSpecOptions, foot: float) -> list[ExtractedComponentSpec]:
    roof_sqft = max(250.0, round(foot * 1.30, 0))
    roof_squares = max(5.0, round(roof_sqft / 100.0, 1))
    if resolved.roofing_type == "longspan_aluminum":
        return [
            ExtractedComponentSpec(
                name="Long-Span Aluminum / Stone-Coated Steel Roofing & Trusses",
                category="roofing",
                specification="0.55mm oven-baked aluminum / Gerard stone-coated sheets, ridge caps & hardwood/steel trusses",
                quantity=roof_sqft,
                unit="sq_ft",
            )
        ]
    if resolved.roofing_type == "standing_seam_metal":
        return [
            ExtractedComponentSpec(
                name="Standing Seam Architectural Metal Roof System",
                category="roofing",
                specification="24-gauge Kynar-coated standing seam panels, synthetic underlayment & flashing",
                quantity=roof_sqft,
                unit="sq_ft",
            )
        ]
    if resolved.roofing_type == "clay_concrete_tile":
        return [
            ExtractedComponentSpec(
                name="Interlocking Clay / Concrete Roof Tiles & Battens",
                category="roofing",
                specification="Heavy-duty clay/concrete roof tiles, waterproof membrane & treated battens",
                quantity=roof_sqft,
                unit="sq_ft",
            )
        ]
    if resolved.roofing_type == "flat_concrete_roof":
        return [
            ExtractedComponentSpec(
                name="Flat Reinforced Concrete Roof Slab & Bitumen Waterproofing",
                category="roofing",
                specification="Screed-to-fall roof deck, torch-on waterproofing membrane, parapet flashing & roof drains",
                quantity=roof_sqft,
                unit="sq_ft",
            )
        ]
    return [
        ExtractedComponentSpec(
            name="Architectural Asphalt Shingle Roof System (30-Yr Laminated, Underlayment & Gutters)",
            category="roofing",
            specification="Class-A laminated shingles, ice & water shield, synthetic underlayment, drip edge, ridge vent & seamless gutters",
            quantity=roof_squares,
            unit="roof_square",
        )
    ]


def _build_openings_items(resolved: BuildSpecOptions, cond: float) -> list[ExtractedComponentSpec]:
    est_windows = max(8.0, float(round(cond / 145.0)))
    est_doors = max(8.0, float(round(cond / 155.0)))
    ext_doors = max(2.0, min(4.0, round(est_doors * 0.22)))
    int_doors = max(5.0, est_doors - ext_doors)

    door_map = {
        "security_steel_flush": (
            "Armored Steel Security Exterior & Veneered Flush Interior Doors",
            "Multi-point lock armored steel entry doors + veneered flush interior doors, frames & hardware",
        ),
        "hardwood_panel": (
            "Solid Hardwood / Mahogany Panel Doors & Frames",
            "Seasoned solid hardwood paneled doors, frames, mortise locks & architectural hardware",
        ),
        "aluminum_glass": (
            "Architectural Aluminum & Tempered Glass Doors",
            "Powder-coated thermal aluminum sliding/pivot doors with laminated safety glass",
        ),
        "standard_composite": (
            "Insulated Entry, Patio/Garage & Solid-Core Interior Doors + Hardware",
            "Pre-hung insulated fiberglass entry, sliding patio/garage door + solid-core interior doors & locksets",
        ),
    }
    win_map = {
        "aluminum_casement": (
            "Powder-Coated Aluminum Casement / Sliding Windows",
            "Anodized/powder-coated aluminum frames, tinted reflective glass, fly screens & security bars",
        ),
        "thermal_clad_wood": (
            "Thermal-Break Aluminum / Clad Wood Architectural Windows",
            "Low-E argon-filled architectural casement & picture windows",
        ),
        "vinyl_double_pane": (
            "Energy Star Double-Pane Low-E Vinyl (uPVC) Windows",
            "Double-glazed argon-filled Low-E insulated windows with flashing & exterior trim",
        ),
    }
    d_name, d_spec = door_map.get(resolved.doors_type, door_map["standard_composite"])
    w_name, w_spec = win_map.get(resolved.windows_type, win_map["vinyl_double_pane"])

    return [
        ExtractedComponentSpec(
            name=w_name,
            category="windows_doors",
            specification=w_spec,
            quantity=est_windows,
            unit="window",
        ),
        ExtractedComponentSpec(
            name=d_name,
            category="windows_doors",
            specification=f"{int(ext_doors)} exterior + {int(int_doors)} interior — {d_spec}",
            quantity=est_doors,
            unit="door",
        ),
    ]


def _build_plumbing_items(
    resolved: BuildSpecOptions,
    cond: float,
    *,
    include_fire_sprinkler: bool = False,
) -> list[ExtractedComponentSpec]:
    fixture_assemblies = max(7.0, float(round(cond / 250.0)))
    items: list[ExtractedComponentSpec]
    if resolved.plumbing_type == "borehole_tank_septic":
        items = [
            ExtractedComponentSpec(
                name="Concealed PPR/PVC Plumbing Rough-In, Sanitary Fixtures & Water Heaters",
                category="plumbing",
                specification="Pressure PPR hot/cold supply, PVC waste/soil pipes, WC suites, mixers, vanities & heaters",
                quantity=fixture_assemblies,
                unit="fixture_assembly",
            ),
            ExtractedComponentSpec(
                name="Borehole Drilling, Submersible Pump, Overhead Tank & Septic/Soakaway",
                category="plumbing",
                specification="Complete independent water supply (borehole, stanchion, tank, pump) + septic tank & soakaway pit",
                quantity=1.0,
                unit="borehole_system",
            ),
        ]
    elif resolved.plumbing_type == "premium_copper_tankless":
        items = [
            ExtractedComponentSpec(
                name="Premium Copper / PEX-A Plumbing, Tankless Heater & Designer Bath/Kitchen Fixtures",
                category="plumbing",
                specification="Manifold PEX-A/copper supply, DWV piping, tankless water heater, tiled showers & architectural fixtures",
                quantity=fixture_assemblies,
                unit="fixture_assembly",
            )
        ]
    else:
        items = [
            ExtractedComponentSpec(
                name="Complete PEX / PVC Plumbing Rough-In, Water Heater, Bath & Kitchen Fixtures",
                category="plumbing",
                specification="Whole-house supply manifold, DWV vent/waste piping, water heater, 3-bath/kitchen/laundry rough-in & trim",
                quantity=fixture_assemblies,
                unit="fixture_assembly",
            )
        ]

    if include_fire_sprinkler:
        items.append(
            ExtractedComponentSpec(
                name="Mandatory NFPA 13D Automatic Residential Fire Sprinkler System",
                category="plumbing",
                specification="CPVC/PEX fire sprinkler piping, recessed concealed heads, riser valve, backflow preventer & hydraulic calc",
                quantity=round(cond, 0),
                unit="sprinkler_sqft",
            )
        )
    return items


def _build_electrical_items(resolved: BuildSpecOptions, cond: float) -> list[ExtractedComponentSpec]:
    if resolved.electrical_type == "solar_inverter_ready":
        return [
            ExtractedComponentSpec(
                name="Concealed Conduit Wiring, Distribution Board & Recessed LED Lighting Package",
                category="electrical",
                specification="PVC conduit, copper armored cable, MCB distribution panel, earthing, switches, sockets & fixtures",
                quantity=round(cond, 0),
                unit="elec_sqft",
            ),
            ExtractedComponentSpec(
                name="Solar / Hybrid Inverter Backup Pre-Wire, Changeover & Surge Protection",
                category="electrical",
                specification="Dedicated inverter sub-circuit, automatic changeover switch, solar roof conduit & earthing rod",
                quantity=1.0,
                unit="solar_prewire",
            ),
        ]
    if resolved.electrical_type == "smart_three_phase":
        return [
            ExtractedComponentSpec(
                name="3-Phase 200A Panel, Copper Conduit Wiring, Smart Switches & LED Lighting Package",
                category="electrical",
                specification="3-phase load center, whole-house surge arrestor, CAT6/smart dimmers & architectural LED fixtures",
                quantity=round(cond, 0),
                unit="elec_sqft",
            )
        ]
    return [
        ExtractedComponentSpec(
            name="Complete Electrical Package — 200A Main Panel, Copper Wiring, Breakers & Lighting",
            category="electrical",
            specification="200A service entrance & panel, copper NM-B/conduit rough-in, AFCI/GFCI breakers, smoke alarms & LED fixtures",
            quantity=round(cond, 0),
            unit="elec_sqft",
        )
    ]


def _build_permit_items(
    resolved: BuildSpecOptions,
    cond: float,
    *,
    permit_specs: Optional[PermitSpecsDetected] = None,
) -> list[ExtractedComponentSpec]:
    if resolved.permit_scope == "none":
        return []
    size_factor = max(1.0, round(cond / 2000.0, 2))
    items = [
        ExtractedComponentSpec(
            name="County Building & Grading Permits, Architectural Plan Review & DPIE Fees",
            category="permits_approvals",
            specification="Municipal/county plan check, structural stamping, zoning clearance & building/grading permits",
            quantity=size_factor,
            unit="permit_pkg",
        )
    ]
    if resolved.permit_scope == "full_permits":
        has_wssc = bool(permit_specs and permit_specs.has_wssc_or_public_utility_tap)
        has_geo = bool(permit_specs and permit_specs.has_geotech_certification)
        items.append(
            ExtractedComponentSpec(
                name=(
                    "Public Water & Sewer Connection Charges (WSSC Utility Tap & Hookup)"
                    if has_wssc
                    else "Municipal Water, Sewer & Utility Connection Tap Fees"
                ),
                category="permits_approvals",
                specification="System development / water & sewer connection tap charges, meter set & utility hookup permits",
                quantity=size_factor,
                unit="utility_tap_pkg",
            )
        )
        items.append(
            ExtractedComponentSpec(
                name=(
                    "Licensed Geotechnical Engineer Soil Testing, Footing Certification & Stage Inspections"
                    if has_geo
                    else "Stage Code Inspections, Soil Bearing / Geotech Testing & Stormwater Review"
                ),
                category="permits_approvals",
                specification="Licensed soils engineer bearing-capacity testing/certification letter, SWM & MEP/structural inspections",
                quantity=size_factor,
                unit="geotech_pkg",
            )
        )
    return items


def _build_debris_items(resolved: BuildSpecOptions, cond: float, foot: float) -> list[ExtractedComponentSpec]:
    if resolved.debris_scope == "none":
        return []
    debris_loads = max(3.0, float(math.ceil(cond / 550.0)))
    items = [
        ExtractedComponentSpec(
            name="Construction Debris Collection, Roll-Off Dumpster / Skip Hire & Waste Hauling",
            category="debris_waste",
            specification="30-yard roll-off dumpster rentals, timber/masonry rubble hauling & approved landfill tipping fees",
            quantity=debris_loads,
            unit="debris_load",
        )
    ]
    if resolved.debris_scope == "full_debris_haul":
        clear_loads = max(2.0, float(math.ceil(foot / 800.0)))
        items.append(
            ExtractedComponentSpec(
                name="Site Clearing, Excavation Spoil Haulage & Final Post-Build Cleanout",
                category="debris_waste",
                specification="Lot clearing, excess footing/basement spoil tipper haulage & broom-clean handover cleanup",
                quantity=clear_loads,
                unit="debris_load",
            )
        )
    return items


def _reconcile_labor_trades(
    existing_labor: list[ExtractedLaborHint],
    resolved: BuildSpecOptions,
    cond: float,
    *,
    include_fire_sprinkler: bool = False,
) -> list[ExtractedLaborHint]:
    """Ensure realistic full-house residential crew hours (~1.05-1.15 hrs/sq ft across all major trades)."""
    is_masonry = resolved.structure_type in ("cement_block_rc", "clay_brick_rc")
    is_special_ceiling = resolved.ceiling_type in ("pop_ceiling", "suspended_grid", "pop_and_suspended")

    canonical_trades: list[tuple[str, tuple[str, ...], float]] = [
        ("Site Excavation, Grading & Silt/Sediment Control", ("excavat", "site", "grading"), max(48.0, round(cond * 0.068, 1))),
        (
            "Masonry, Blockwork, Concrete Foundation & Steel Rebar Fixing" if is_masonry else "Concrete Foundation, Basement Walls, Footings & Rebar",
            ("concrete", "foundation", "masonry", "blockwork", "rebar"),
            max(90.0, round(cond * (0.22 if is_masonry else 0.120), 1)),
        ),
        (
            "Formwork Carpentry, Roof Trusses & Timber Framing" if is_masonry else "Rough Carpentry, Structural Framing, Trusses & Sheathing",
            ("framing", "carpentry", "framer", "formwork"),
            max(105.0, round(cond * (0.13 if is_masonry else 0.235), 1)),
        ),
        ("Roofing, Brick Veneer / Siding & Exterior Envelope", ("roof", "siding", "exterior", "brick"), max(72.0, round(cond * 0.112, 1))),
        ("Plumbing Rough-In, DWV & 3-Bath / Kitchen Trim-Out", ("plumb",), max(60.0, round(cond * 0.088, 1))),
        ("Electrical Rough-In, 200A Service Panel & Lighting Trim", ("electr",), max(65.0, round(cond * 0.092, 1))),
        ("HVAC Ductwork & Climate-Zone Equipment Installation", ("hvac", "mechanical"), max(48.0, round(cond * 0.060, 1))),
        (
            "POP / Suspended Ceiling, Insulation & Wall Plastering" if is_special_ceiling else "Insulation, Drywall Hanging, Taping & Ceiling Finish",
            ("ceiling", "pop", "drywall", "insulation", "plaster"),
            max(80.0, round(cond * 0.120, 1)),
        ),
        ("Interior Cabinetry, Flooring, Doors, Trim, Stairs & Painting", ("interior", "trim", "cabinet", "floor", "paint", "finish"), max(90.0, round(cond * 0.132, 1))),
        ("Debris Hauling, Site Safety & Final Cleanout", ("debris", "cleanout", "waste"), max(26.0, round(cond * 0.032, 1))),
    ]
    if include_fire_sprinkler:
        canonical_trades.insert(
            5,
            ("NFPA 13D Fire Sprinkler Piping & Head Installation", ("sprinkler", "fire"), max(32.0, round(cond * 0.028, 1))),
        )

    reconciled: list[ExtractedLaborHint] = []
    for trade_name, keywords, baseline_hours in canonical_trades:
        matched_hours = 0.0
        for h in existing_labor:
            low = h.trade.lower()
            if any(k in low for k in keywords):
                matched_hours += float(h.hours)
        if matched_hours >= baseline_hours * 0.85:
            final_hours = round(min(matched_hours, baseline_hours * 1.75), 1)
        else:
            final_hours = baseline_hours
        reconciled.append(ExtractedLaborHint(trade=trade_name, hours=final_hours))

    return reconciled


_SPECIALTY_PLAN_ITEMS: dict[str, tuple[str, str, str, float, str]] = {
    "Direct-Vent Gas Fireplace": (
        "Direct-Vent Gas Fireplace Insert, Surround & Flue (Plan Callout)",
        "interior_finishes",
        "Plan-specified direct-vent gas fireplace, mantel/stone surround & exterior vent cap",
        1.0,
        "fireplace_ea",
    ),
    "Exterior Composite / Timber Deck": (
        "Exterior Composite / Timber Deck & Guardrail (Plan Callout)",
        "exterior",
        "Plan-specified composite decking, pressure-treated framing, piers & code guardrail",
        220.0,
        "deck_sqft",
    ),
    "Architectural Skylight Assembly": (
        "Architectural Roof Skylight Assembly & Curb Flashing (Plan Callout)",
        "windows_doors",
        "Plan-specified insulated Low-E architectural skylight with step-flashing kit",
        2.0,
        "skylight_ea",
    ),
    "Radiant Heated Bath Flooring": (
        "Electric Radiant Heated Bath Floor Mat & Programmable Thermostat (Plan Callout)",
        "electrical",
        "Plan-specified under-tile radiant heating mat, floor sensor & GFCI thermostat",
        95.0,
        "radiant_sqft",
    ),
    "Rooftop Solar PV Array": (
        "Rooftop Solar PV Array, Inverter & Disconnect (Plan Callout)",
        "electrical",
        "Plan-specified residential solar PV array, racking, inverter & grid-tie disconnect",
        6.0,
        "solar_kw",
    ),
    "240V EV Charger Dedicated Circuit": (
        "240V Level-2 EV Charger Dedicated 50A Circuit & Wall Connector (Plan Callout)",
        "electrical",
        "Plan-specified 50A 240V breaker, #6 copper feed & NEMA 14-50 / EVSE wall unit",
        1.0,
        "ev_charger_ea",
    ),
    "Whole-House Standby Generator": (
        "Whole-House Standby Generator & Automatic Transfer Switch (Plan Callout)",
        "electrical",
        "Plan-specified standby generator, concrete pad, gas tie-in & 200A ATS",
        1.0,
        "generator_ea",
    ),
}


def _extract_plan_specialty_components(
    raw_ai_components: list[ExtractedComponentSpec],
    permit_specs: Optional[PermitSpecsDetected],
    existing_names_lower: set[str],
) -> list[ExtractedComponentSpec]:
    """Preserve unique specialty features read from the blueprint (PDF text or AI vision)."""
    extras: list[ExtractedComponentSpec] = []
    seen = set(existing_names_lower)

    if permit_specs and permit_specs.plan_extracted_notes:
        for note in permit_specs.plan_extracted_notes:
            spec_tuple = _SPECIALTY_PLAN_ITEMS.get(note)
            if spec_tuple:
                nm, cat, desc, qty, unit = spec_tuple
                key = nm.lower()
                if key not in seen:
                    seen.add(key)
                    extras.append(
                        ExtractedComponentSpec(
                            name=nm,
                            category=cat,
                            specification=desc,
                            quantity=qty,
                            unit=unit,
                        )
                    )

    specialty_keywords = (
        "fireplace", "skylight", "deck", "porch", "pergola", "pool", "sauna",
        "generator", "ev charger", "solar", "elevator", "wine cellar",
        "outdoor kitchen", "radiant", "heated floor", "custom island",
    )
    for comp in raw_ai_components:
        low = comp.name.lower()
        if any(kw in low for kw in specialty_keywords) and low not in seen:
            seen.add(low)
            extras.append(comp)

    return extras


def _resolve_project_mode_and_scope(
    spec: BuildSpecOptions,
    permit_specs: Optional[PermitSpecsDetected],
    summary: ExtractedBuildingSummary,
) -> tuple[str, Optional[str]]:
    if spec.project_mode != "auto":
        mode = spec.project_mode
    elif permit_specs and permit_specs.detected_project_mode != "new_build":
        mode = permit_specs.detected_project_mode
    elif summary.project_mode in ("renovation", "addition_remodel"):
        mode = summary.project_mode
    else:
        mode = "new_build"

    if mode == "new_build":
        return "new_build", None

    if spec.renovation_scope != "auto":
        scope = spec.renovation_scope
    elif mode == "addition_remodel":
        scope = "structural_remodel"
    elif permit_specs and permit_specs.detected_renovation_scope:
        scope = permit_specs.detected_renovation_scope
    elif summary.renovation_scope:
        scope = summary.renovation_scope
    else:
        rooms_blob = f"{spec.renovation_rooms} {' '.join(summary.rooms)}".lower()
        if "basement" in rooms_blob and "kitchen" not in rooms_blob:
            scope = "basement_finish"
        elif any(k in rooms_blob for k in ("kitchen", "bath")) and len(summary.rooms) <= 3:
            scope = "kitchen_bath"
        else:
            scope = "interior_gut"
    return mode, scope


def _reconcile_renovation_labor_trades(
    resolved: BuildSpecOptions,
    mode: str,
    scope: str,
    cond: float,
    add_sqft: float = 0.0,
    include_sprinkler: bool = False,
) -> list[ExtractedLaborHint]:
    """Build realistic trade labor hours tailored specifically to each renovation or addition+remodel scope."""
    trades: list[ExtractedLaborHint] = []

    if mode == "addition_remodel":
        remod_sf = max(120.0, cond - add_sqft)
        trades = [
            ExtractedLaborHint(trade="Selective Demolition, Protection & Tie-In Prep", hours=max(24.0, round(remod_sf * 0.075, 1))),
            ExtractedLaborHint(trade="Addition Excavation, Footings & Concrete Foundation", hours=max(36.0, round(add_sqft * 0.14, 1))),
            ExtractedLaborHint(trade="Addition Framing, Roof Tie-In & Structural LVL Beam", hours=max(64.0, round(add_sqft * 0.25 + remod_sf * 0.04, 1))),
            ExtractedLaborHint(trade="Roofing, Siding & Exterior Envelope Match", hours=max(36.0, round(add_sqft * 0.13 + remod_sf * 0.02, 1))),
            ExtractedLaborHint(trade="Plumbing Extension, Relocation & Fixture Trim", hours=max(36.0, round(cond * 0.078, 1))),
            ExtractedLaborHint(trade="Electrical Panel Tie-In, Wiring & Lighting", hours=max(40.0, round(cond * 0.082, 1))),
            ExtractedLaborHint(trade="HVAC Duct Extension / Zone Equipment", hours=max(26.0, round(cond * 0.052, 1))),
            ExtractedLaborHint(trade="Insulation, Drywall, Ceiling & Finish Patch", hours=max(52.0, round(cond * 0.115, 1))),
            ExtractedLaborHint(trade="Kitchen/Bath Cabinetry, Tile, Flooring, Trim & Paint", hours=max(64.0, round(cond * 0.135, 1))),
            ExtractedLaborHint(trade="Debris Hauling & Final Remodel Cleanout", hours=max(18.0, round(cond * 0.028, 1))),
        ]
    elif scope == "cosmetic_refresh":
        trades = [
            ExtractedLaborHint(trade="Selective Prep, Floor Protection & Dust Containment", hours=max(12.0, round(cond * 0.028, 1))),
            ExtractedLaborHint(trade="Drywall Patching, Skim Coat & 2-Coat Interior Painting", hours=max(32.0, round(cond * 0.095, 1))),
            ExtractedLaborHint(trade="Flooring Replacement, Baseboards & Interior Door Hardware", hours=max(34.0, round(cond * 0.105, 1))),
            ExtractedLaborHint(trade="Electrical Trim Swap (LED Fixtures, Switches & GFCI)", hours=max(14.0, round(cond * 0.032, 1))),
            ExtractedLaborHint(trade="Plumbing Trim Fixture Swap (Faucets, Toilets & Valves)", hours=max(10.0, round(cond * 0.022, 1))),
            ExtractedLaborHint(trade="Debris Haul-Off & Final Turnover Cleanout", hours=max(8.0, round(cond * 0.015, 1))),
        ]
    elif scope == "kitchen_bath":
        trades = [
            ExtractedLaborHint(trade="Selective Kitchen & Bath Demolition + Containment", hours=max(24.0, round(cond * 0.085, 1))),
            ExtractedLaborHint(trade="Remodel Plumbing Rough-In Relocation & Fixture Trim", hours=max(36.0, round(cond * 0.115, 1))),
            ExtractedLaborHint(trade="Remodel Electrical Dedicated Circuits, GFCI & Recessed LEDs", hours=max(32.0, round(cond * 0.098, 1))),
            ExtractedLaborHint(trade="Drywall Patch, Ceiling Finish & Waterproof Shower Prep", hours=max(30.0, round(cond * 0.095, 1))),
            ExtractedLaborHint(trade="Kitchen Cabinetry, Countertop Setting, Backsplash & Bath Tile", hours=max(64.0, round(cond * 0.210, 1))),
            ExtractedLaborHint(trade="Finish Carpentry, Flooring Tie-In & Painting", hours=max(32.0, round(cond * 0.098, 1))),
            ExtractedLaborHint(trade="Debris Haul-Off & Final Cleanout", hours=max(12.0, round(cond * 0.025, 1))),
        ]
    elif scope == "basement_finish":
        trades = [
            ExtractedLaborHint(trade="Basement Prep, Moisture Barrier & Framing Layout", hours=max(16.0, round(cond * 0.035, 1))),
            ExtractedLaborHint(trade="Interior Partition Wall Framing, Bulkheads & Egress Cut", hours=max(40.0, round(cond * 0.115, 1))),
            ExtractedLaborHint(trade="Basement Electrical Sub-Circuits & Recessed Lighting", hours=max(28.0, round(cond * 0.072, 1))),
            ExtractedLaborHint(trade="Basement Plumbing Bath / Wet-Bar Rough-In & Trim", hours=max(24.0, round(cond * 0.058, 1))),
            ExtractedLaborHint(trade="HVAC Duct Trunk Extension & Dampers", hours=max(18.0, round(cond * 0.042, 1))),
            ExtractedLaborHint(trade="R-15/19 Wall Insulation, Drywall Hanging & Ceiling Finish", hours=max(46.0, round(cond * 0.125, 1))),
            ExtractedLaborHint(trade="Waterproof Flooring, Interior Doors, Trim & Paint", hours=max(42.0, round(cond * 0.115, 1))),
            ExtractedLaborHint(trade="Debris Hauling & Cleanout", hours=max(10.0, round(cond * 0.020, 1))),
        ]
    elif scope == "structural_remodel":
        trades = [
            ExtractedLaborHint(trade="Selective Gut Demolition, Shoring & Dust Containment", hours=max(42.0, round(cond * 0.105, 1))),
            ExtractedLaborHint(trade="Structural Load-Bearing Wall Removal, LVL/Steel Beam & Framing", hours=max(72.0, round(cond * 0.165, 1))),
            ExtractedLaborHint(trade="Exterior Opening Tie-In, Siding & Roof Patch", hours=max(34.0, round(cond * 0.068, 1))),
            ExtractedLaborHint(trade="Full Remodel Plumbing Re-Pipe & Fixture Trim", hours=max(48.0, round(cond * 0.088, 1))),
            ExtractedLaborHint(trade="Full Electrical Rewire, 200A Panel Upgrade & LEDs", hours=max(52.0, round(cond * 0.094, 1))),
            ExtractedLaborHint(trade="HVAC Equipment Upgrade & Duct Reconfiguration", hours=max(36.0, round(cond * 0.062, 1))),
            ExtractedLaborHint(trade="Insulation Retrofit, Drywall, Ceiling & Plaster Finish", hours=max(64.0, round(cond * 0.125, 1))),
            ExtractedLaborHint(trade="Kitchen/Bath Millwork, Tile, Flooring, Trim & Paint", hours=max(76.0, round(cond * 0.145, 1))),
            ExtractedLaborHint(trade="Debris Haul-Off & Final Post-Remodel Cleanout", hours=max(20.0, round(cond * 0.032, 1))),
        ]
    else:  # interior_gut
        trades = [
            ExtractedLaborHint(trade="Full Interior Gut Demolition & Dust Containment", hours=max(36.0, round(cond * 0.095, 1))),
            ExtractedLaborHint(trade="Interior Partition Reconfiguration & Subfloor Repair", hours=max(42.0, round(cond * 0.105, 1))),
            ExtractedLaborHint(trade="Full Remodel Plumbing Re-Pipe & Bath/Kitchen Trim", hours=max(44.0, round(cond * 0.085, 1))),
            ExtractedLaborHint(trade="Full Electrical Rewire, Panel Upgrade & Lighting", hours=max(48.0, round(cond * 0.090, 1))),
            ExtractedLaborHint(trade="HVAC System Upgrade & Ductwork Modification", hours=max(32.0, round(cond * 0.056, 1))),
            ExtractedLaborHint(trade="Insulation Retrofit, Drywall & Ceiling Assembly", hours=max(60.0, round(cond * 0.118, 1))),
            ExtractedLaborHint(trade="Kitchen Cabinetry, Bath Tile, Flooring, Doors & Paint", hours=max(72.0, round(cond * 0.142, 1))),
            ExtractedLaborHint(trade="Multi-Load Debris Haul-Off & Final Cleanout", hours=max(18.0, round(cond * 0.030, 1))),
        ]

    if include_sprinkler and scope in ("interior_gut", "structural_remodel") or (include_sprinkler and mode == "addition_remodel"):
        trades.insert(
            4,
            ExtractedLaborHint(
                trade="NFPA 13D Fire Sprinkler Modification / Tie-In",
                hours=max(20.0, round(cond * 0.022, 1)),
            ),
        )
    return trades


def _apply_renovation_build_spec(
    *,
    data: ExtractedDiagramData,
    summary: ExtractedBuildingSummary,
    resolved: BuildSpecOptions,
    mode: str,
    scope: str,
    permit_specs: Optional[PermitSpecsDetected],
    include_sprinkler: bool,
) -> tuple[ExtractedDiagramData, BuildSpecOptions]:
    """Build a strictly renovation-accurate or addition+remodel CSI takeoff without phantom new-build shells."""
    cond = float(summary.conditioned_sqft)
    foot = float(summary.footprint_sqft)
    stories = int(summary.stories)

    # Honor explicit target rooms entered by user or read directly from plan text
    if (resolved.renovation_rooms or "").strip():
        summary.rooms = [r.strip() for r in resolved.renovation_rooms.split(",") if r.strip()]
    elif permit_specs and permit_specs.detected_rooms and len(permit_specs.detected_rooms) >= 2:
        summary.rooms = list(permit_specs.detected_rooms)

    summary.project_mode = mode
    summary.renovation_scope = scope
    scope_title = scope.replace("_", " ").title()
    summary.building_type = (
        f"Residential Addition + Remodel ({scope_title})"
        if mode == "addition_remodel"
        else f"Residential Renovation — {scope_title}"
    )

    comps: list[ExtractedComponentSpec] = []
    add_sqft = 0.0

    if mode == "addition_remodel":
        raw_add = resolved.addition_sqft or (permit_specs.addition_detected_sqft if permit_specs else None)
        add_sqft = float(raw_add) if (raw_add and raw_add >= 80.0) else round(cond * 0.38, 0)
        add_sqft = max(120.0, min(round(cond * 0.85, 0), round(add_sqft, 0)))
        remod_sqft = max(120.0, round(cond - add_sqft, 0))
        add_foot = max(100.0, round(add_sqft / max(1, stories), 0))

        # 1. Addition shell (strictly sized to new addition area)
        comps.extend(_build_structure_items(resolved, add_sqft, add_foot, stories))
        comps.extend(_build_roofing_items(resolved, add_foot))
        comps.append(
            ExtractedComponentSpec(
                name="Addition Site Excavation, Footing Backfill & Tie-In Grading",
                category="sitework",
                specification="Excavation for new addition foundation, tie-in drainage & fine grading",
                quantity=max(200.0, round(add_foot * 1.15, 0)),
                unit="sitework_sqft",
            )
        )
        comps.append(
            ExtractedComponentSpec(
                name="Addition Exterior Siding / Cladding & Existing Facade Tie-In",
                category="exterior",
                specification="Weather barrier, matching exterior siding/brick veneer, flashing & roof-to-wall tie-in",
                quantity=max(250.0, round(add_sqft * 1.15 + remod_sqft * 0.15, 0)),
                unit="exterior_sqft",
            )
        )
        # 2. Structural wall opening tie-in + selective demo for existing home
        comps.append(
            ExtractedComponentSpec(
                name="Structural Tie-In LVL / Steel Flush Beam & Temporary Shoring",
                category="framing",
                specification="Engineered LVL/steel beam opening existing exterior wall into new addition",
                quantity=max(16.0, round((add_foot ** 0.5) * 1.1, 0)),
                unit="lvl_beam_lf",
            )
        )
        comps.append(
            ExtractedComponentSpec(
                name="Selective Tie-In Demolition & Remodel Tear-Out",
                category="debris_waste",
                specification="Selective removal of existing exterior wall tie-in & remodeled interior rooms",
                quantity=remod_sqft,
                unit="demo_sqft",
            )
        )
        comps.append(
            ExtractedComponentSpec(
                name="Existing Home Floor Protection & Dust Containment Barriers",
                category="debris_waste",
                specification="Ram Board floor protection, ZipWall dust barriers & HEPA air scrubber",
                quantity=remod_sqft,
                unit="protection_sqft",
            )
        )
        # 3. Combined Envelope, Finishes & MEP
        comps.extend(_build_openings_items(resolved, round(add_sqft + remod_sqft * 0.55, 0)))
        comps.extend(_build_ceiling_items(resolved, cond))
        comps.append(
            ExtractedComponentSpec(
                name="Thermal & Acoustic Insulation (Addition Envelope + Remodel Cavities)",
                category="insulation",
                specification="Code-compliant attic/wall insulation across addition & open remodel walls",
                quantity=round(cond, 0),
                unit="sq_ft",
            )
        )
        comps.append(
            ExtractedComponentSpec(
                name="Drywall, Flooring, Interior Trim & 2-Coat Painting (Addition + Remodel)",
                category="interior_finishes",
                specification="New drywall in addition, seamless feather-patch into existing rooms, flooring & paint",
                quantity=round(cond, 0),
                unit="interior_sqft",
            )
        )
        comps.append(
            ExtractedComponentSpec(
                name="Kitchen & Bath Cabinetry, Quartz Countertops & Tile Upgrades",
                category="interior_finishes",
                specification="Remodeled cabinetry, stone countertops, bath vanities & tile work",
                quantity=round(cond * 0.72, 0),
                unit="millwork_sqft",
            )
        )
        comps.append(
            ExtractedComponentSpec(
                name="Plumbing Extension, Relocation & New Fixtures (Addition + Remodel)",
                category="plumbing",
                specification="Supply/DWV extension from existing stacks + remodeled bath/kitchen fixtures",
                quantity=max(5.0, float(round(cond / 260.0))),
                unit="remodel_plumb_fixture",
            )
        )
        if include_sprinkler:
            comps.append(
                ExtractedComponentSpec(
                    name="NFPA 13D Fire Sprinkler Extension (Addition + Remodel Zone)",
                    category="plumbing",
                    specification="Extended CPVC sprinkler loop, concealed heads & flow test",
                    quantity=round(cond, 0),
                    unit="sprinkler_sqft",
                )
            )
        comps.append(
            ExtractedComponentSpec(
                name="Electrical Service Tie-In, New Addition Circuits & Recessed LEDs",
                category="electrical",
                specification="Panel load upgrade/sub-panel, copper wiring, AFCI/GFCI & LED fixtures",
                quantity=round(cond, 0),
                unit="remodel_elec_sqft",
            )
        )
        comps.append(
            ExtractedComponentSpec(
                name="HVAC Zone Extension / Mini-Split or Ducted Heat Pump Upgrade",
                category="hvac",
                specification="Load-sized HVAC extension & balanced supply/return trunks for addition + remodel",
                quantity=max(1.5, round(cond / 680.0, 1)),
                unit="hvac_ton",
            )
        )
        if resolved.debris_scope != "none":
            comps.append(
                ExtractedComponentSpec(
                    name="Addition & Demolition Roll-Off Dumpster Haul-Off",
                    category="debris_waste",
                    specification="30-yd roll-off dumpsters for demolition rubble, framing scrap & cleanout",
                    quantity=max(3.0, float(math.ceil(cond / 500.0))),
                    unit="debris_load",
                )
            )
        if resolved.permit_scope != "none":
            comps.append(
                ExtractedComponentSpec(
                    name="Addition & Structural Alteration Permits, PE Beam Stamp & Inspections",
                    category="permits_approvals",
                    specification="Building addition permit, structural engineering review, MEP permits & stage inspections",
                    quantity=max(1.0, round(cond / 1500.0, 2)),
                    unit="structural_alteration_permit_ls",
                )
            )

    elif scope == "cosmetic_refresh":
        comps.extend(
            [
                ExtractedComponentSpec(
                    name="Floor Protection, Masking & Dust Containment Prep",
                    category="debris_waste",
                    specification="Ram Board floor protection, cabinet masking & clean work-zone containment",
                    quantity=round(cond, 0),
                    unit="protection_sqft",
                ),
                ExtractedComponentSpec(
                    name="Drywall Patching, Skim Coat, Primer & 2-Coat Interior Paint",
                    category="interior_finishes",
                    specification="Wall & ceiling drywall repair, caulking, primer & 2 coats low-VOC interior paint",
                    quantity=round(cond, 0),
                    unit="patch_drywall_sqft",
                ),
                ExtractedComponentSpec(
                    name="Replacement LVP / Engineered Hardwood Flooring & Baseboard Trim",
                    category="interior_finishes",
                    specification="Underlayment, floating/glue-down LVP or hardwood flooring, transitions & shoe molding",
                    quantity=round(cond * 0.92, 0),
                    unit="remodel_flooring_sqft",
                ),
                ExtractedComponentSpec(
                    name="Interior Doors, Hinges & Lever Hardware Refresh",
                    category="windows_doors",
                    specification="Pre-hung solid-core interior doors & architectural lever hardware (scoped rooms)",
                    quantity=max(3.0, float(round(cond / 260.0))),
                    unit="door",
                ),
                ExtractedComponentSpec(
                    name="LED Recessed Lighting, Switches, Dimmers & GFCI Trim Swap",
                    category="electrical",
                    specification="Direct swap to LED wafers/fixtures, Decora switches, smart dimmers & GFCI receptacles",
                    quantity=round(cond * 0.55, 0),
                    unit="remodel_elec_sqft",
                ),
                ExtractedComponentSpec(
                    name="Plumbing Trim Fixture Refresh (Faucets, Shower Trim & Toilets)",
                    category="plumbing",
                    specification="Direct fixture upgrades using existing rough-in plumbing locations",
                    quantity=max(2.0, float(round(cond / 450.0))),
                    unit="remodel_plumb_fixture",
                ),
            ]
        )
        if resolved.debris_scope != "none":
            comps.append(
                ExtractedComponentSpec(
                    name="Cosmetic Remodel Debris Haul-Off & Disposal",
                    category="debris_waste",
                    specification="Removed old flooring, trim & packaging haul-off",
                    quantity=max(1.0, float(math.ceil(cond / 1000.0))),
                    unit="debris_load",
                )
            )
        if resolved.permit_scope != "none":
            comps.append(
                ExtractedComponentSpec(
                    name="Minor Interior Refresh / Trade Permit Allowance",
                    category="permits_approvals",
                    specification="Over-the-counter trade permit allowance & EPA RRP lead-safe compliance",
                    quantity=0.5,
                    unit="alteration_permit_ls",
                )
            )

    elif scope == "kitchen_bath":
        kitchen_sf = max(120.0, round(cond * 0.55, 0))
        bath_sf = max(80.0, round(cond * 0.45, 0))
        comps.extend(
            [
                ExtractedComponentSpec(
                    name="Selective Kitchen & Bath Demolition (Cabinets, Tile, Fixtures & Drywall)",
                    category="debris_waste",
                    specification="Controlled tear-out of existing cabinets, countertops, tub/shower tile & wet-wall drywall",
                    quantity=round(cond, 0),
                    unit="demo_sqft",
                ),
                ExtractedComponentSpec(
                    name="Adjoining Room Floor Protection & ZipWall Dust Containment",
                    category="debris_waste",
                    specification="Ram Board floor runners, zippered dust barriers & negative-air HEPA filtration",
                    quantity=round(cond * 1.25, 0),
                    unit="protection_sqft",
                ),
                ExtractedComponentSpec(
                    name="Kitchen Cabinetry, Quartz Countertops, Tile Backsplash & Appliance Package",
                    category="interior_finishes",
                    specification="Plywood-box soft-close cabinets, quartz slabs, undermount sink, tile backsplash & appliances",
                    quantity=kitchen_sf,
                    unit="remodel_kitchen_sqft",
                ),
                ExtractedComponentSpec(
                    name="Bathroom Vanities, Waterproof Tiled Shower System, Glass & Porcelain Flooring",
                    category="interior_finishes",
                    specification="Schluter/Kerdi waterproof membrane, porcelain shower/floor tile, vanity, stone top & glass door",
                    quantity=bath_sf,
                    unit="remodel_bath_sqft",
                ),
                ExtractedComponentSpec(
                    name="Moisture-Resistant Drywall Patch, Trim & Satin/Semi-Gloss Paint",
                    category="interior_finishes",
                    specification="Mold-resistant greenboard/cement backer, Level-4 skim, trim & washable kitchen/bath paint",
                    quantity=round(cond, 0),
                    unit="patch_drywall_sqft",
                ),
                ExtractedComponentSpec(
                    name="Kitchen & Bath Ceiling Patch, Recessed Can Cutouts & Finish",
                    category="ceiling",
                    specification="Ceiling repair, recessed lighting cutouts, skim coat & flat ceiling paint",
                    quantity=round(cond * 0.95, 0),
                    unit="remodel_ceiling_sqft",
                ),
                ExtractedComponentSpec(
                    name="Kitchen & Bath Plumbing Rough-In Relocation, Valves & Fixtures",
                    category="plumbing",
                    specification="PEX supply & PVC drain relocation, pressure-balance shower valves, sink/disposal, dishwasher & toilets",
                    quantity=max(4.0, float(round(cond / 110.0))),
                    unit="remodel_plumb_fixture",
                ),
                ExtractedComponentSpec(
                    name="Kitchen & Bath Dedicated Circuits, GFCI Outlets, Exhaust Fans & LED Lighting",
                    category="electrical",
                    specification="20A countertop GFCI circuits, range/microwave feeds, under-cabinet LEDs & vented bath fans",
                    quantity=round(cond, 0),
                    unit="remodel_elec_sqft",
                ),
            ]
        )
        if resolved.debris_scope != "none":
            comps.append(
                ExtractedComponentSpec(
                    name="Kitchen & Bath Demolition Dumpster Rental & Haul-Off",
                    category="debris_waste",
                    specification="15–20 yd roll-off dumpsters for old cabinetry, tile, cast-iron tub & drywall debris",
                    quantity=max(2.0, float(math.ceil(cond / 400.0))),
                    unit="debris_load",
                )
            )
        if resolved.permit_scope != "none":
            comps.append(
                ExtractedComponentSpec(
                    name="Residential Alteration, Plumbing & Electrical Permits + Lead/Asbestos Screening",
                    category="permits_approvals",
                    specification="Municipal interior alteration + trade permits, rough/final inspections & EPA RRP testing",
                    quantity=max(1.0, round(cond / 700.0, 2)),
                    unit="alteration_permit_ls",
                )
            )

    elif scope == "basement_finish":
        comps.extend(
            [
                ExtractedComponentSpec(
                    name="Basement Prep, Subfloor Moisture Barrier & Work-Zone Protection",
                    category="debris_waste",
                    specification="Slab cleaning, vapor barrier / dimple mat underlayment & stair protection",
                    quantity=round(cond, 0),
                    unit="protection_sqft",
                ),
                ExtractedComponentSpec(
                    name="Basement Interior Partition Wall Framing, Treated Plates & Duct Bulkheads",
                    category="framing",
                    specification="Pressure-treated bottom plates, 2x4 partition walls, soffit bulkheads & framing fasteners",
                    quantity=round(cond, 0),
                    unit="remodel_framing_sqft",
                ),
                ExtractedComponentSpec(
                    name="Basement Exterior Wall R-15/19 Insulation & Rim-Joist Air Sealing",
                    category="insulation",
                    specification="Rigid foam / mineral wool foundation wall insulation & spray-foam rim-joist sealing",
                    quantity=round(cond, 0),
                    unit="sq_ft",
                ),
                ExtractedComponentSpec(
                    name="Code-Compliant Basement Egress Window & Interior Doors",
                    category="windows_doors",
                    specification="IRC egress window & corrugated well (1–2 units) + pre-hung interior doors",
                    quantity=max(4.0, float(round(cond / 220.0))),
                    unit="door",
                ),
                ExtractedComponentSpec(
                    name="Basement Drywall Walls, Stair Finish, Baseboard Trim & Paint",
                    category="interior_finishes",
                    specification="1/2-in gypsum wallboard, taped & sanded Level-4, casing/baseboards & 2-coat paint",
                    quantity=round(cond, 0),
                    unit="patch_drywall_sqft",
                ),
                ExtractedComponentSpec(
                    name="Waterproof Basement LVP / Carpet Tile Flooring",
                    category="interior_finishes",
                    specification="Waterproof rigid-core LVP flooring & acoustic pad designed for below-grade slabs",
                    quantity=round(cond * 0.94, 0),
                    unit="remodel_flooring_sqft",
                ),
                ExtractedComponentSpec(
                    name="Basement Electrical Circuits, Recessed LEDs & Interconnected Smoke/CO Alarms",
                    category="electrical",
                    specification="New branch circuits from main panel, recessed LED wafers, egress outlets & safety alarms",
                    quantity=round(cond, 0),
                    unit="remodel_elec_sqft",
                ),
                ExtractedComponentSpec(
                    name="Basement HVAC Supply/Return Duct Branch Extension & Balancing",
                    category="hvac",
                    specification="Extended insulated supply/return trunks, ceiling/wall registers & dampers off existing unit",
                    quantity=round(cond, 0),
                    unit="remodel_hvac_sqft",
                ),
                ExtractedComponentSpec(
                    name="Basement Bathroom / Wet-Bar Plumbing Rough-In & Trim Fixtures",
                    category="plumbing",
                    specification="Tie-in to existing rough-in or ejector pump, vanity, shower/toilet & supply/vent lines",
                    quantity=max(3.0, float(round(cond / 320.0))),
                    unit="remodel_plumb_fixture",
                ),
            ]
        )
        comps.extend(_build_ceiling_items(resolved, cond))
        if resolved.debris_scope != "none":
            comps.append(
                ExtractedComponentSpec(
                    name="Basement Construction Waste Dumpster & Final Cleanout",
                    category="debris_waste",
                    specification="Roll-off dumpster for framing cutoffs, drywall scrap & packaging",
                    quantity=max(1.0, float(math.ceil(cond / 650.0))),
                    unit="debris_load",
                )
            )
        if resolved.permit_scope != "none":
            comps.append(
                ExtractedComponentSpec(
                    name="Basement Finishing Alteration, Egress & MEP Trade Permits",
                    category="permits_approvals",
                    specification="Municipal basement finishing permit, framing/egress/MEP rough & final inspections",
                    quantity=max(1.0, round(cond / 1000.0, 2)),
                    unit="alteration_permit_ls",
                )
            )

    else:  # interior_gut or structural_remodel
        is_structural = scope == "structural_remodel"
        comps.extend(
            [
                ExtractedComponentSpec(
                    name="Full Interior Gut Demolition & Selective Strip-Out to Studs",
                    category="debris_waste",
                    specification="Complete interior tear-out of drywall, flooring, cabinets, trim & obsolete MEP",
                    quantity=round(cond, 0),
                    unit="demo_sqft",
                ),
                ExtractedComponentSpec(
                    name="Existing Shell Protection, Dust Containment & Negative-Air Scrubbing",
                    category="debris_waste",
                    specification="Protection of existing exterior shell/stairs, dust walls & HEPA air filtration",
                    quantity=round(cond, 0),
                    unit="protection_sqft",
                ),
                ExtractedComponentSpec(
                    name="Interior Partition Framing Reconfiguration & Subfloor Structural Repair",
                    category="framing",
                    specification="New interior partition walls, closet framing, blocking & leveled subfloor sheathing",
                    quantity=round(cond, 0),
                    unit="remodel_framing_sqft",
                ),
                ExtractedComponentSpec(
                    name="Open-Cavity Thermal & Sound Insulation Retrofit",
                    category="insulation",
                    specification="Updated R-20/R-21 wall batts, attic top-up & acoustic bath/bedroom insulation",
                    quantity=round(cond, 0),
                    unit="sq_ft",
                ),
                ExtractedComponentSpec(
                    name="Replacement Drywall, Hardwood/LVP Flooring, Stairs, Trim & 2-Coat Paint",
                    category="interior_finishes",
                    specification="Complete new 1/2-in gypsum wallboard, flooring throughout, baseboards, casing & paint",
                    quantity=round(cond, 0),
                    unit="interior_sqft",
                ),
                ExtractedComponentSpec(
                    name="Full Kitchen Cabinetry, Quartz Countertops, Appliances & Bathroom Vanities/Tile",
                    category="interior_finishes",
                    specification="Complete kitchen remodel millwork + waterproof tiled baths, vanities & mirrors",
                    quantity=round(cond * 0.85, 0),
                    unit="millwork_sqft",
                ),
                ExtractedComponentSpec(
                    name="Full Remodel Electrical Rewire, 200A Panel Upgrade & Recessed LEDs",
                    category="electrical",
                    specification="Upgraded 200A load center, new copper branch wiring, AFCI/GFCI & LED lighting package",
                    quantity=round(cond, 0),
                    unit="remodel_elec_sqft",
                ),
                ExtractedComponentSpec(
                    name="Full PEX / PVC Plumbing Re-Pipe, Water Heater & New Bath/Kitchen Fixtures",
                    category="plumbing",
                    specification="Replacement supply/DWV risers, water heater & complete bath/kitchen/laundry fixtures",
                    quantity=max(6.0, float(round(cond / 250.0))),
                    unit="remodel_plumb_fixture",
                ),
                ExtractedComponentSpec(
                    name="Replacement High-Efficiency HVAC Heat Pump / Furnace & Ductwork Retrofit",
                    category="hvac",
                    specification="New load-sized heat pump/condenser, air handler, modified trunks & smart thermostat",
                    quantity=max(2.0, round(cond / 620.0, 1)),
                    unit="hvac_ton",
                ),
            ]
        )
        if include_sprinkler:
            comps.append(
                ExtractedComponentSpec(
                    name="NFPA 13D Residential Fire Sprinkler Retrofit / Upgrade",
                    category="plumbing",
                    specification="CPVC sprinkler mains, concealed heads & backflow assembly for major interior gut",
                    quantity=round(cond, 0),
                    unit="sprinkler_sqft",
                )
            )
        comps.extend(_build_ceiling_items(resolved, cond))
        comps.extend(_build_openings_items(resolved, round(cond * 0.85, 0)))

        if is_structural:
            beam_lf = max(18.0, round((foot ** 0.5) * 0.85, 0))
            comps.extend(
                [
                    ExtractedComponentSpec(
                        name="Load-Bearing Wall Removal, Temporary Shoring & Engineered LVL / Steel Flush Beams",
                        category="framing",
                        specification="Engineered multi-ply LVL or W-section steel beams, jack studs, hangers & shoring",
                        quantity=beam_lf,
                        unit="lvl_beam_lf",
                    ),
                    ExtractedComponentSpec(
                        name="Structural Point-Load Concrete Pier Footings & Slab Patch",
                        category="masonry_concrete",
                        specification="Saw-cut slab footings & rebar pads supporting new structural beam columns",
                        quantity=max(2.5, round(beam_lf * 0.14, 1)),
                        unit="cu_yd",
                    ),
                    ExtractedComponentSpec(
                        name="Selective Exterior Envelope Tie-In, New Opening Framing & Siding/Trim Patch",
                        category="exterior",
                        specification="Reframed exterior window/patio door openings, WRB flashing & matching siding patch",
                        quantity=max(200.0, round(cond * 0.32, 0)),
                        unit="exterior_sqft",
                    ),
                    ExtractedComponentSpec(
                        name="Selective Roof Tie-In, Structural Flashing & Shingle/Metal Patch",
                        category="roofing",
                        specification="Roof deck tie-in, ice/water shield, step flashing & matched roofing patch",
                        quantity=max(2.5, round((foot * 0.35) / 100.0, 1)),
                        unit="roof_square",
                    ),
                ]
            )

        if resolved.debris_scope != "none":
            comps.append(
                ExtractedComponentSpec(
                    name="Interior Gut Roll-Off Dumpsters & Heavy Rubble Haul-Off",
                    category="debris_waste",
                    specification="30-yd roll-off dumpsters for demolished drywall, plaster, flooring, cabinets & lumber",
                    quantity=max(3.0, float(math.ceil(cond / 480.0))),
                    unit="debris_load",
                )
            )
        if resolved.permit_scope != "none":
            comps.append(
                ExtractedComponentSpec(
                    name=(
                        "Structural Alteration Permits, Licensed PE Beam Stamp & Lead/Asbestos Testing"
                        if is_structural
                        else "Major Interior Alteration Permits, MEP Plan Check & Lead/Asbestos Screening"
                    ),
                    category="permits_approvals",
                    specification="Municipal alteration permit, code inspections & EPA RRP lead/asbestos testing allowance",
                    quantity=max(1.0, round(cond / 1400.0, 2)),
                    unit="structural_alteration_permit_ls" if is_structural else "alteration_permit_ls",
                )
            )

    # Preserve specialty items actually read from the blueprint (fireplace, deck, skylights, solar, EV charger, etc.)
    existing_names = {c.name.lower() for c in comps}
    specialty_extras = _extract_plan_specialty_components(list(data.components), permit_specs, existing_names)
    comps.extend(specialty_extras)

    labor = _reconcile_renovation_labor_trades(
        resolved,
        mode=mode,
        scope=scope,
        cond=cond,
        add_sqft=add_sqft,
        include_sprinkler=include_sprinkler,
    )

    final_resolved = resolved.model_copy(
        update={
            "project_mode": mode,
            "renovation_scope": scope,
            "addition_sqft": add_sqft if mode == "addition_remodel" else resolved.addition_sqft,
        }
    )
    updated = ExtractedDiagramData(
        building_summary=summary,
        components=comps,
        labor_hints=labor,
    )
    return updated, final_resolved


def apply_build_spec_to_extraction(
    data: ExtractedDiagramData,
    spec: Optional[BuildSpecOptions],
    location: LocationResponse,
    *,
    reconcile_full_takeoff: bool = True,
    permit_specs: Optional[PermitSpecsDetected] = None,
    mandatory_fire_sprinkler: bool = False,
) -> tuple[ExtractedDiagramData, Optional[BuildSpecOptions]]:
    """Apply user BuildSpecOptions & reconcile complete RSMeans/NAHB CSI building divisions."""
    explicit = has_explicit_spec_choices(spec)
    if not explicit and not reconcile_full_takeoff:
        return data, None

    effective_spec = spec or BuildSpecOptions(display_currency=location.currency_code)
    summary = data.building_summary.model_copy()

    effective_mode, effective_scope = _resolve_project_mode_and_scope(effective_spec, permit_specs, summary)

    # 1. Apply optional Size & Layout overrides (or exact printed permit/affected sq ft if user left override blank)
    if effective_spec.override_stories is not None and 1 <= effective_spec.override_stories <= 20:
        summary.stories = int(effective_spec.override_stories)

    if effective_spec.override_area is not None and effective_spec.override_area > 0:
        target_sqft = float(effective_spec.override_area) * (
            _SQM_TO_SQFT if effective_spec.override_area_unit == "sq_m" else 1.0
        )
        target_sqft = max(120.0, round(target_sqft, 2))
        summary.conditioned_sqft = target_sqft
        summary.footprint_sqft = max(100.0, round(target_sqft / max(1, summary.stories), 2))
    elif effective_mode == "renovation" and permit_specs and permit_specs.affected_sqft and permit_specs.affected_sqft >= 100.0:
        summary.conditioned_sqft = round(float(permit_specs.affected_sqft), 2)
        summary.footprint_sqft = max(100.0, round(summary.conditioned_sqft / max(1, summary.stories), 2))
    elif permit_specs and permit_specs.detected_sqft and permit_specs.detected_sqft >= 400.0:
        summary.conditioned_sqft = round(float(permit_specs.detected_sqft), 2)
        if permit_specs.upper_sqft and permit_specs.upper_sqft >= 200.0:
            summary.footprint_sqft = round(float(permit_specs.upper_sqft), 2)
            if permit_specs.lower_sqft and summary.stories < 2:
                summary.stories = 2
        else:
            summary.footprint_sqft = max(100.0, round(summary.conditioned_sqft / max(1, summary.stories), 2))
    else:
        max_cond = summary.footprint_sqft * summary.stories * 1.10
        if summary.conditioned_sqft > max_cond:
            summary.conditioned_sqft = round(summary.footprint_sqft * summary.stories, 2)

    resolved = resolve_build_spec(effective_spec, location)
    include_sprinkler = bool(
        mandatory_fire_sprinkler or (permit_specs and permit_specs.has_fire_sprinkler_nfpa13d)
    )

    if effective_mode in ("renovation", "addition_remodel") and effective_scope is not None:
        return _apply_renovation_build_spec(
            data=data,
            summary=summary,
            resolved=resolved,
            mode=effective_mode,
            scope=effective_scope,
            permit_specs=permit_specs,
            include_sprinkler=include_sprinkler,
        )

    summary.project_mode = "new_build"
    summary.renovation_scope = None
    if permit_specs and permit_specs.detected_rooms and len(permit_specs.detected_rooms) >= 3 and len(summary.rooms) < 3:
        summary.rooms = list(permit_specs.detected_rooms)

    cond = float(summary.conditioned_sqft)
    foot = float(summary.footprint_sqft)
    stories = int(summary.stories)
    has_brick_front = bool(permit_specs and permit_specs.has_brick_veneer)

    raw_ai_components = list(data.components)
    comps = list(data.components)
    existing_cats = {c.category for c in comps}
    synthesized_cats: set[str] = set()

    # 2. Structural Shell (Foundation + Waterproofing/Drain Tile + Rebar + Gravel/Sand + Framing/Masonry)
    if explicit or reconcile_full_takeoff:
        structure_items = _build_structure_items(resolved, cond, foot, stories)
        comps = _replace_categories(
            comps,
            {"foundation", "framing", "masonry_concrete"},
            structure_items,
            drop_name_keywords=("wall/structure", "structure system", "framing lumber", "concrete slab", "2x4", "stud"),
            protected_categories=synthesized_cats,
        )
        synthesized_cats.update({"foundation", "framing", "masonry_concrete"})

    # 3. Ceiling System
    if effective_spec.ceiling_type != "auto" or reconcile_full_takeoff:
        comps = _replace_categories(
            comps,
            {"ceiling"},
            _build_ceiling_items(resolved, cond),
            drop_name_keywords=("ceiling", "pop "),
            protected_categories=synthesized_cats,
        )
        synthesized_cats.add("ceiling")

    # 4. Roofing System
    if effective_spec.roofing_type != "auto" or reconcile_full_takeoff:
        comps = _replace_categories(
            comps,
            {"roofing"},
            _build_roofing_items(resolved, foot),
            drop_name_keywords=("roof", "shingle"),
            protected_categories=synthesized_cats,
        )
        synthesized_cats.add("roofing")

    # 5. Windows & Doors
    if effective_spec.doors_type != "auto" or effective_spec.windows_type != "auto" or reconcile_full_takeoff:
        comps = _replace_categories(
            comps,
            {"windows_doors"},
            _build_openings_items(resolved, cond),
            drop_name_keywords=("window", "door"),
            protected_categories=synthesized_cats,
        )
        synthesized_cats.add("windows_doors")

    # 6. Plumbing Scope (+ Mandatory NFPA 13D Fire Sprinkler when mandated by jurisdiction or permit notes)
    if effective_spec.plumbing_type != "auto" or reconcile_full_takeoff or include_sprinkler:
        comps = _replace_categories(
            comps,
            {"plumbing"},
            _build_plumbing_items(resolved, cond, include_fire_sprinkler=include_sprinkler),
            drop_name_keywords=("plumb", "sanitary", "water heater", "sprinkler"),
            protected_categories=synthesized_cats,
        )
        synthesized_cats.add("plumbing")

    # 7. Electrical Scope
    if effective_spec.electrical_type != "auto" or reconcile_full_takeoff:
        comps = _replace_categories(
            comps,
            {"electrical"},
            _build_electrical_items(resolved, cond),
            drop_name_keywords=("electr", "panel", "wiring", "romex"),
            protected_categories=synthesized_cats,
        )
        synthesized_cats.add("electrical")

    # 8. Envelope (+ Brick Veneer Front when present), Insulation, HVAC, Sitework & Interior Finishes
    if reconcile_full_takeoff:
        disturbed_qty = (
            max(800.0, round(float(permit_specs.disturbed_area_sqft) * 0.28, 0))
            if (permit_specs and permit_specs.disturbed_area_sqft)
            else max(600.0, round(foot * 1.05, 0))
        )
        comps = _replace_categories(
            comps,
            {"sitework"},
            [
                ExtractedComponentSpec(
                    name="Site Clearing, Fine Grading, Silt Fence, Stabilized Entrance & Concrete Driveway",
                    category="sitework",
                    specification="Lot clearing, basement excavation, backfill, sediment/silt control, concrete driveway & front steps/railing",
                    quantity=disturbed_qty,
                    unit="sitework_sqft",
                )
            ],
            drop_name_keywords=("driveway", "grading", "sitework"),
            protected_categories=synthesized_cats,
        )
        synthesized_cats.add("sitework")

        ext_wall_total = max(500.0, round(cond * 1.02, 0))
        exterior_items: list[ExtractedComponentSpec] = []
        if has_brick_front:
            brick_area = max(250.0, round(ext_wall_total * 0.24, 0))
            siding_area = max(300.0, round(ext_wall_total - brick_area, 0))
            exterior_items.append(
                ExtractedComponentSpec(
                    name="Front Brick Veneer Facade on 4-in Concrete Ledge & Steel Lintels",
                    category="exterior",
                    specification="Clay face brick veneer, mortar, brick ties, flashing, weep holes & galvanized steel lintels",
                    quantity=brick_area,
                    unit="brick_veneer_sqft",
                )
            )
            exterior_items.append(
                ExtractedComponentSpec(
                    name="Exterior Vinyl / Fiber-Cement Siding (Sides & Rear), Fascia, Soffit & Shutters",
                    category="exterior",
                    specification="Housewrap WRB, vinyl/fiber-cement lap siding, aluminum-wrapped fascia/rakes, shutters & exterior trim",
                    quantity=siding_area,
                    unit="exterior_sqft",
                )
            )
        else:
            exterior_items.append(
                ExtractedComponentSpec(
                    name="Exterior Siding / Cladding, Weather Barrier, Soffit, Fascia & Exterior Trim",
                    category="exterior",
                    specification="Insulated fiber-cement/vinyl siding or stucco render, Tyvek housewrap, flashing & porch trim",
                    quantity=ext_wall_total,
                    unit="exterior_sqft",
                )
            )
        comps = _replace_categories(
            comps,
            {"exterior"},
            exterior_items,
            drop_name_keywords=("siding", "cladding", "exterior wall", "brick veneer"),
            protected_categories=synthesized_cats,
        )
        synthesized_cats.add("exterior")

        comps = _replace_categories(
            comps,
            {"insulation"},
            [
                ExtractedComponentSpec(
                    name="Thermal & Sound Insulation Package (R-49 Attic / R-20 Walls / R-15–19 Basement)",
                    category="insulation",
                    specification="Blown-in attic insulation, fiberglass wall batts, basement wall insulation & air-sealing per IECC",
                    quantity=round(cond, 0),
                    unit="sq_ft",
                )
            ],
            drop_name_keywords=("insulation", "r-19", "r-20", "r-21", "r-38", "r-49"),
            protected_categories=synthesized_cats,
        )
        synthesized_cats.add("insulation")

        hvac_tons = max(2.0, round(cond / 600.0, 1))
        comps = _replace_categories(
            comps,
            {"hvac"},
            [
                ExtractedComponentSpec(
                    name=f"Central Heat Pump / AC HVAC Equipment, Ductwork & Controls ({hvac_tons}-Ton)",
                    category="hvac",
                    specification="Climate-zone sized heat pump / furnace & condenser, air handler, insulated supply/return trunks & thermostat",
                    quantity=hvac_tons,
                    unit="hvac_ton",
                )
            ],
            drop_name_keywords=("hvac", "heat pump", "air condition", "furnace", "duct"),
            protected_categories=synthesized_cats,
        )
        synthesized_cats.add("hvac")

        comps = _replace_categories(
            comps,
            {"interior_finishes"},
            [
                ExtractedComponentSpec(
                    name="Interior Drywall Walls, Hardwood / LVP Flooring, Stairs, Baseboard Trim & Paint",
                    category="interior_finishes",
                    specification="1/2-in gypsum wallboard across all levels, finish taping, flooring, interior stairs, trim casings & 2-coat paint",
                    quantity=round(cond, 0),
                    unit="interior_sqft",
                ),
                ExtractedComponentSpec(
                    name="Kitchen Cabinetry, Quartz / Stone Countertops, Appliances & Bath Vanities / Tile",
                    category="interior_finishes",
                    specification="Kitchen cabinets, countertops, appliance package, bath vanities, ceramic tile surrounds & mirrors",
                    quantity=round(cond, 0),
                    unit="millwork_sqft",
                ),
            ],
            drop_name_keywords=("drywall", "flooring", "paint", "cabinet", "countertop", "interior finish"),
            protected_categories=synthesized_cats,
        )
        synthesized_cats.add("interior_finishes")

    # 9. Municipal Permits, County DPIE, WSSC Utility Tap & Licensed Geotechnical Certification
    if resolved.permit_scope == "none":
        comps = _replace_categories(comps, {"permits_approvals"}, [], protected_categories=synthesized_cats)
    elif effective_spec.permit_scope != "auto" or reconcile_full_takeoff or "permits_approvals" not in existing_cats:
        comps = _replace_categories(
            comps,
            {"permits_approvals"},
            _build_permit_items(resolved, cond, permit_specs=permit_specs),
            drop_name_keywords=("permit", "plan approval", "inspection", "wssc", "geotech"),
            protected_categories=synthesized_cats,
        )
        synthesized_cats.add("permits_approvals")

    # 10. Construction Debris Collection, Skip/Dumpster Hire & Site Waste Hauling
    if resolved.debris_scope == "none":
        comps = _replace_categories(comps, {"debris_waste"}, [], protected_categories=synthesized_cats)
    elif effective_spec.debris_scope != "auto" or reconcile_full_takeoff or "debris_waste" not in existing_cats:
        comps = _replace_categories(
            comps,
            {"debris_waste"},
            _build_debris_items(resolved, cond, foot),
            drop_name_keywords=("debris", "dumpster", "skip hire", "cleanout"),
            protected_categories=synthesized_cats,
        )
        synthesized_cats.add("debris_waste")

    # 10b. Preserve any unique plan-read specialty items (fireplace, deck, skylight, solar, EV charger, etc.)
    existing_names_new = {c.name.lower() for c in comps}
    comps.extend(_extract_plan_specialty_components(raw_ai_components, permit_specs, existing_names_new))

    # 11. Reconcile full multi-trade construction labor hours
    labor = (
        _reconcile_labor_trades(list(data.labor_hints), resolved, cond, include_fire_sprinkler=include_sprinkler)
        if reconcile_full_takeoff
        else list(data.labor_hints)
    )

    updated = ExtractedDiagramData(
        building_summary=summary,
        components=comps,
        labor_hints=labor,
    )
    return updated, resolved.model_copy(update={"project_mode": "new_build", "renovation_scope": "auto"})
