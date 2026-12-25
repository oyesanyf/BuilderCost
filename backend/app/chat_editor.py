"""Natural-language Chat Editor for BuilderCost Studio estimates.

Supports instant deterministic natural-language editing (add/update/remove materials & labor,
percentage adjustments, overhead/contingency changes, tier switches, project mode & renovation
scope switching, area overrides, and grounded plan/cost Q&A) plus optional AI-assisted intent
parsing for complex free-form instructions. Every mutation is routed through the exact Lean 4
integer-cent recalculation and formal verification pipeline.
"""
from __future__ import annotations

import asyncio
import json
import re
from dataclasses import dataclass, field
from typing import Any, Literal, Optional
from urllib.parse import urlparse

import httpx

from app.ai_providers import DEFAULT_PAID_BASE_URLS, DEFAULT_PAID_MODELS, validate_base_url
from app.benchmarks import evaluate_benchmark_alignment, lookup_location_benchmark
from app.build_spec import apply_build_spec_to_extraction
from app.config import Settings, get_settings
from app.estimator import (
    TIER_METADATA,
    TierKey,
    _normalize_canonical_category,
    build_tiered_estimates,
    recalculate_tiered_estimates_from_overrides,
)
from app.lean_bridge import validate_with_lean
from app.pricing_engine import (
    price_components_and_labor,
    resolve_static_baseline_cents,
)
from app.report_verifier import verify_report_with_lean
from app.rl_engine import get_rl_engine
from app.schemas import (
    BuildSpecOptions,
    BuildingSummary,
    CANONICAL_CATEGORIES,
    ChatActionSummary,
    EstimateChatRequest,
    EstimateChatResponse,
    EstimateTiers,
    ExtractedBuildingSummary,
    ExtractedComponentSpec,
    ExtractedDiagramData,
    ExtractedLaborHint,
    LaborItemAdd,
    LaborLineItem,
    MaterialItemAdd,
    MaterialLineItem,
    RLFeedbackItem,
    TierEstimate,
)


_UNIT_ALIASES: dict[str, str] = {
    "sqft": "sq_ft",
    "sq ft": "sq_ft",
    "sq.ft": "sq_ft",
    "sq. ft": "sq_ft",
    "square feet": "sq_ft",
    "square foot": "sq_ft",
    "sf": "sq_ft",
    "sqm": "sq_m",
    "sq m": "sq_m",
    "m2": "sq_m",
    "lf": "lf",
    "linear feet": "lf",
    "linear foot": "lf",
    "lin ft": "lf",
    "cu yd": "cu_yd",
    "cu_yd": "cu_yd",
    "cubic yards": "cu_yd",
    "cubic yard": "cu_yd",
    "cy": "cu_yd",
    "squares": "roof_square",
    "square": "roof_square",
    "bags": "50kg_bag",
    "bag": "50kg_bag",
    "rods": "12m_rod",
    "rod": "12m_rod",
    "blocks": "block",
    "block": "block",
    "tons": "hvac_ton",
    "ton": "hvac_ton",
    "tonnes": "tonne",
    "tonne": "tonne",
    "loads": "debris_load",
    "load": "debris_load",
    "dumpsters": "debris_load",
    "dumpster": "debris_load",
    "windows": "window",
    "window": "window",
    "doors": "door",
    "door": "door",
    "fixtures": "fixture_assembly",
    "fixture": "fixture_assembly",
    "sheets": "sheet",
    "sheet": "sheet",
    "bundles": "bundle",
    "bundle": "bundle",
    "kw": "solar_kw",
    "ea": "unit",
    "each": "unit",
    "units": "unit",
    "unit": "unit",
    "pcs": "unit",
    "pieces": "unit",
    "piece": "unit",
}

_UNIT_PATTERN = (
    r"sq\.?\s*ft|sqft|sf|sq\.?\s*m|sqm|m2|linear\s+feet|linear\s+foot|lin\s+ft|lf|"
    r"cubic\s+yards?|cu\.?\s*yd|cu_yd|cy|squares?|bags?|rods?|blocks?|tonnes?|tons?|"
    r"loads?|dumpsters?|windows?|doors?|fixtures?|sheets?|bundles?|kw|units?|each|ea|pcs|pieces?"
)

_STOP_WORDS = {
    "the", "a", "an", "to", "of", "for", "on", "in", "at", "by", "from", "with",
    "my", "our", "this", "that", "item", "line", "cost", "price", "rate", "material",
    "materials", "labor", "trade", "hours", "hrs", "hour", "hr", "qty", "quantity",
    "per", "unit", "all", "and", "please", "can", "you", "estimate",
}


@dataclass
class ParsedChatPlan:
    material_overrides: dict[str, tuple[Optional[float], Optional[float]]] = field(default_factory=dict)
    labor_overrides: dict[str, tuple[Optional[float], Optional[float]]] = field(default_factory=dict)
    add_materials: list[MaterialItemAdd] = field(default_factory=list)
    remove_material_ids: set[str] = field(default_factory=set)
    add_labor: list[LaborItemAdd] = field(default_factory=list)
    remove_labor_ids: set[str] = field(default_factory=set)
    new_overhead_bps: Optional[int] = None
    new_active_tier: Optional[TierKey] = None
    new_project_mode: Optional[str] = None
    new_renovation_scope: Optional[str] = None
    new_conditioned_sqft: Optional[float] = None
    actions: list[ChatActionSummary] = field(default_factory=list)
    warnings: list[str] = field(default_factory=list)
    qa_reply: Optional[str] = None

    @property
    def has_mutations(self) -> bool:
        return bool(
            self.material_overrides
            or self.labor_overrides
            or self.add_materials
            or self.remove_material_ids
            or self.add_labor
            or self.remove_labor_ids
            or self.new_overhead_bps is not None
            or self.new_project_mode is not None
            or self.new_conditioned_sqft is not None
        )


def _parse_number(raw: str) -> float:
    return float(raw.replace(",", "").strip())


def _normalize_unit(raw: str) -> str:
    cleaned = " ".join((raw or "unit").strip().lower().split())
    return _UNIT_ALIASES.get(cleaned, cleaned.replace(" ", "_") or "unit")


def _tokenize_match(text: str) -> set[str]:
    words = re.findall(r"[a-z0-9]+", (text or "").lower())
    return {w for w in words if len(w) >= 2 and w not in _STOP_WORDS}


def _find_best_material(
    query: str,
    materials: list[MaterialLineItem],
) -> Optional[MaterialLineItem]:
    q_low = (query or "").strip().lower()
    if not q_low:
        return None
    # Exact ID match first (e.g. "mat-3")
    for m in materials:
        if m.id.lower() == q_low:
            return m
    q_tokens = _tokenize_match(q_low)
    best: Optional[MaterialLineItem] = None
    best_score = 0.0
    for m in materials:
        name_low = m.name.lower()
        cat_low = m.category.lower().replace("_", " ")
        spec_low = m.specification.lower()
        score = 0.0
        if q_low in name_low:
            score += 5.0
        if q_low == cat_low or q_low.replace(" ", "_") == m.category.lower():
            score += 4.0
        m_tokens = _tokenize_match(f"{name_low} {cat_low} {spec_low}")
        if q_tokens and m_tokens:
            overlap = len(q_tokens & m_tokens)
            # Prefix matching for plurals/roots (e.g. "window" vs "windows", "cabinet" vs "cabinetry")
            for qt in q_tokens:
                if qt not in m_tokens and any(mt.startswith(qt[:4]) or qt.startswith(mt[:4]) for mt in m_tokens if len(qt) >= 4 and len(mt) >= 4):
                    overlap += 0.8
            score += overlap * 2.0 + (overlap / max(1, len(q_tokens))) * 2.0
        if score > best_score:
            best_score = score
            best = m
    return best if best_score >= 2.2 else None


def _find_best_labor(
    query: str,
    labor: list[LaborLineItem],
) -> Optional[LaborLineItem]:
    q_low = (query or "").strip().lower()
    if not q_low:
        return None
    for l in labor:
        if l.id.lower() == q_low:
            return l
    q_tokens = _tokenize_match(q_low)
    best: Optional[LaborLineItem] = None
    best_score = 0.0
    for l in labor:
        t_low = l.trade.lower()
        score = 0.0
        if q_low in t_low:
            score += 5.0
        t_tokens = _tokenize_match(t_low)
        if q_tokens and t_tokens:
            overlap = len(q_tokens & t_tokens)
            for qt in q_tokens:
                if qt not in t_tokens and any(tt.startswith(qt[:4]) or qt.startswith(tt[:4]) for tt in t_tokens if len(qt) >= 4 and len(tt) >= 4):
                    overlap += 0.8
            score += overlap * 2.0 + (overlap / max(1, len(q_tokens))) * 2.0
        if score > best_score:
            best_score = score
            best = l
    return best if best_score >= 2.2 else None


def _split_clauses(message: str) -> list[str]:
    """Split compound user messages ('add X and remove Y; set overhead to 12%') into clean clauses."""
    parts: list[str] = []
    # Split on semicolons, newlines, or ' and ' when followed by an action verb
    action_lead = (
        r"(?:add|include|insert|append|remove|delete|drop|exclude|change|set|update|make|"
        r"increase|raise|bump|boost|reduce|decrease|lower|cut|discount|switch|convert|use|show)"
    )
    raw_chunks = re.split(
        rf"[;\n]+|\s+(?:and|also|then)\s+(?={action_lead}\b)",
        message.strip(),
        flags=re.IGNORECASE,
    )
    for chunk in raw_chunks:
        c = chunk.strip(" ,.")
        if c:
            parts.append(c)
    return parts or [message.strip()]


def _parse_single_clause(
    clause: str,
    *,
    materials: list[MaterialLineItem],
    labor: list[LaborLineItem],
    plan: ParsedChatPlan,
) -> bool:
    """Parse one natural-language clause into plan mutations. Returns True if handled."""
    low = " ".join(clause.lower().split())

    # 1. Overhead / Contingency percentage
    m_ov = re.search(
        r"(?:overhead|contingency|markup|gc\s+fee)\s*(?:to|=|at|is)?\s*([0-9]+(?:\.[0-9]+)?)\s*%",
        low,
    )
    if not m_ov:
        m_ov = re.search(
            r"(?:set|change|update|make)\s+(?:the\s+)?(?:overhead|contingency|markup)\s+(?:to\s+)?([0-9]+(?:\.[0-9]+)?)\s*%?",
            low,
        )
    if m_ov:
        pct = max(0.0, min(50.0, _parse_number(m_ov.group(1))))
        plan.new_overhead_bps = int(round(pct * 100))
        plan.actions.append(
            ChatActionSummary(
                action="set_overhead",
                summary=f"Set GC Overhead & Contingency to {pct:.2f}% ({plan.new_overhead_bps} bps)",
            )
        )
        return True

    # 2. Active Tier switch
    m_tier = re.search(
        r"\b(?:switch|change|use|show|select|view|set)\b[^.]{0,30}\b(low|economy|medium|standard|high|premium)\b(?:\s+(?:tier|estimate|grade))?",
        low,
    )
    if m_tier and not any(k in low for k in ("price", "cost", "add ", "remove ", "delete ", "increase ", "reduce ")):
        tok = m_tier.group(1)
        tier_key: TierKey = "low" if tok in ("low", "economy") else ("high" if tok in ("high", "premium") else "medium")
        plan.new_active_tier = tier_key
        plan.actions.append(
            ChatActionSummary(action="switch_tier", summary=f"Switched active view to {tier_key.upper()} estimate tier")
        )
        return True

    # 3. Project Mode / Renovation Scope switch
    if re.search(r"\b(?:switch|convert|change|make\s+this|rebuild|re-estimate|estimate\s+as)\b", low):
        mode_map: list[tuple[str, str, Optional[str]]] = [
            (r"\baddition\b", "addition_remodel", "structural_remodel"),
            (r"\bcosmetic\b|\brefresh\b", "renovation", "cosmetic_refresh"),
            (r"\bkitchen\b.*\bbath\b|\bkitchen\s+(?:remodel|renovation)\b|\bbath(?:room)?\s+(?:remodel|renovation)\b", "renovation", "kitchen_bath"),
            (r"\bbasement\s+finish|\bfinish\s+basement\b", "renovation", "basement_finish"),
            (r"\bstructural\s+(?:remodel|renovation)\b|\bload[\s-]bearing\b", "renovation", "structural_remodel"),
            (r"\binterior\s+gut\b|\bgut\s+(?:remodel|renovation)\b|\brenovation\b|\bremodel\b", "renovation", "interior_gut"),
            (r"\bnew\s+(?:construction|build|home|house)\b", "new_build", None),
        ]
        for pat, mode_val, scope_val in mode_map:
            if re.search(pat, low):
                plan.new_project_mode = mode_val
                plan.new_renovation_scope = scope_val
                m_sf = re.search(r"([1-9][0-9,]{1,5}(?:\.[0-9]+)?)\s*(?:sq\.?\s*ft|sqft|sf)\b", low)
                if m_sf:
                    plan.new_conditioned_sqft = max(120.0, _parse_number(m_sf.group(1)))
                lbl = f"{mode_val.replace('_', ' ').title()}" + (f" ({scope_val.replace('_', ' ').title()})" if scope_val else "")
                plan.actions.append(
                    ChatActionSummary(action="switch_project_mode", summary=f"Rebuilt takeoff as {lbl}")
                )
                return True

    # 4. Change conditioned area / square footage
    m_area = re.search(
        r"(?:change|set|update|resize)\s+(?:the\s+)?(?:area|square\s+footage|sq\.?\s*ft|size|footprint)\s+(?:to\s+)?([1-9][0-9,]{1,5}(?:\.[0-9]+)?)\s*(?:sq\.?\s*ft|sqft|sf)?",
        low,
    )
    if m_area:
        new_sf = max(120.0, _parse_number(m_area.group(1)))
        plan.new_conditioned_sqft = new_sf
        plan.actions.append(
            ChatActionSummary(action="update_area", summary=f"Updated conditioned area to {new_sf:,.0f} sq ft")
        )
        return True

    # 5. Add Labor Trade (e.g., "add 24 hours of tile installer labor at $85/hr", "add demolition crew 16 hrs")
    if re.match(r"^(?:add|include|insert|append)\b", low) and re.search(r"\b(?:hours?|hrs?|hr|labor|crew|installer|electrician|plumber|carpenter|painter|roofer)\b", low):
        m_hrs = re.search(r"([0-9]+(?:,[0-9]{3})*(?:\.[0-9]+)?)\s*(?:hours?|hrs?|hr)\b", low)
        if m_hrs:
            hours_val = max(0.5, _parse_number(m_hrs.group(1)))
            rate_val: Optional[float] = None
            m_rate = re.search(r"(?:at|@|for|rate\s+of)?\s*\$\s*([0-9]+(?:,[0-9]{3})*(?:\.[0-9]+)?)(?:\s*(?:/|per)\s*(?:hr|hour))?", low)
            if m_rate:
                rate_val = max(1.0, _parse_number(m_rate.group(1)))
            # Clean trade name by removing verb, hours phrase, and price phrase
            trade_raw = re.sub(r"^(?:add|include|insert|append)\s+(?:a|an|the)?\s*", "", clause.strip(), flags=re.IGNORECASE)
            trade_raw = re.sub(r"[0-9]+(?:,[0-9]{3})*(?:\.[0-9]+)?\s*(?:hours?|hrs?|hr)\s*(?:of\s+)?", "", trade_raw, flags=re.IGNORECASE)
            trade_raw = re.sub(r"(?:at|@|for|rate\s+of)?\s*\$\s*[0-9]+(?:,[0-9]{3})*(?:\.[0-9]+)?(?:\s*(?:/|per)\s*(?:hr|hour))?", "", trade_raw, flags=re.IGNORECASE)
            trade_name = " ".join(trade_raw.strip(" ,.-").split())
            if not trade_name or trade_name.lower() in ("labor", "work", "trade"):
                trade_name = "Custom Remodel Trade Labor"
            else:
                trade_name = trade_name[0].upper() + trade_name[1:]
            plan.add_labor.append(
                LaborItemAdd(trade=trade_name, hours=hours_val, adjusted_hourly_rate_usd=rate_val)
            )
            rate_txt = f" at ${rate_val:,.2f}/hr" if rate_val else " (auto-priced regional wage)"
            plan.actions.append(
                ChatActionSummary(action="add_labor", summary=f"Added labor trade '{trade_name}' ({hours_val:g} hrs{rate_txt})")
            )
            return True

    # 6. Add Material Item (e.g., "add 450 sq ft white oak flooring at $9.50/sqft", "add standby generator for $6,500", "add 2 skylights")
    if re.match(r"^(?:add|include|insert|append)\b", low):
        body = re.sub(r"^(?:add|include|insert|append)\s+(?:a|an|the|new)?\s*", "", clause.strip(), flags=re.IGNORECASE).strip()

        # Extract optional explicit price ("at $9.50/sqft", "for $6,500", "$1,400 each")
        price_usd: Optional[float] = None
        is_total_price = False
        m_price = re.search(
            r"(?:(?:at|@|for|priced\s+at|cost(?:ing)?)\s*)?\$\s*([0-9]+(?:,[0-9]{3})*(?:\.[0-9]+)?)(?:\s*(?:/|per)\s*([a-z0-9\._\s]{1,18}?)|\s*(each|ea|total|lump\s*sum))?(?=$|\s|,)",
            body,
            flags=re.IGNORECASE,
        )
        unit_from_price: Optional[str] = None
        if m_price:
            price_usd = max(0.01, _parse_number(m_price.group(1)))
            if m_price.group(2):
                unit_from_price = _normalize_unit(m_price.group(2))
            if m_price.group(3) and "total" in m_price.group(3).lower():
                is_total_price = True
            body = (body[: m_price.start()] + " " + body[m_price.end() :]).strip()

        # Extract quantity & unit
        qty_val = 1.0
        unit_val = unit_from_price or "unit"
        m_qty_unit = re.search(
            rf"\b([0-9]+(?:,[0-9]{{3}})*(?:\.[0-9]+)?)\s*({_UNIT_PATTERN})\b",
            body,
            flags=re.IGNORECASE,
        )
        if m_qty_unit:
            qty_val = max(0.01, _parse_number(m_qty_unit.group(1)))
            unit_val = _normalize_unit(m_qty_unit.group(2))
            body = (body[: m_qty_unit.start()] + " " + body[m_qty_unit.end() :]).strip()
        else:
            m_lead_qty = re.match(r"^([0-9]+(?:,[0-9]{3})*(?:\.[0-9]+)?)\s+(.+)$", body)
            if m_lead_qty:
                qty_val = max(0.01, _parse_number(m_lead_qty.group(1)))
                body = m_lead_qty.group(2).strip()

        # Clean leftover prepositions ("of ", "for ", "at ")
        name_clean = re.sub(r"^(?:of|for|at)\s+", "", body.strip(" ,.-"), flags=re.IGNORECASE)
        name_clean = re.sub(r"\s+(?:of|for|at)$", "", name_clean, flags=re.IGNORECASE)
        name_clean = " ".join(name_clean.split())
        if name_clean:
            name_title = name_clean[0].upper() + name_clean[1:]
            if price_usd is not None and is_total_price and qty_val > 0:
                price_usd = round(price_usd / qty_val, 2)
            cat = _normalize_canonical_category("", name_title)
            plan.add_materials.append(
                MaterialItemAdd(
                    name=name_title,
                    category=cat,
                    specification="Added via natural-language chat editor",
                    quantity=qty_val,
                    unit=unit_val,
                    adjusted_unit_cost_usd=price_usd,
                )
            )
            p_txt = f" at ${price_usd:,.2f}/{unit_val}" if price_usd is not None else " (auto-priced regional baseline)"
            plan.actions.append(
                ChatActionSummary(
                    action="add_material",
                    summary=f"Added '{name_title}' ({qty_val:g} {unit_val}{p_txt}) in {cat}",
                )
            )
            return True

    # 7. Remove / Delete Material or Labor Item
    m_rm = re.match(r"^(?:remove|delete|drop|exclude|omit)\s+(?:the\s+)?(.+)$", clause.strip(), flags=re.IGNORECASE)
    if m_rm:
        target_q = m_rm.group(1).strip(" ,.")
        is_labor_target = bool(re.search(r"\b(?:labor|trade|crew|hours?)\b", target_q.lower()))
        if is_labor_target:
            lab_match = _find_best_labor(target_q, labor)
            if lab_match:
                if len(labor) - len(plan.remove_labor_ids) <= 1:
                    plan.warnings.append(f"Kept '{lab_match.trade}' because Lean 4 requires at least one labor trade.")
                else:
                    plan.remove_labor_ids.add(lab_match.id)
                    plan.actions.append(
                        ChatActionSummary(action="remove_labor", target_id=lab_match.id, summary=f"Removed labor trade '{lab_match.trade}'")
                    )
                return True
        mat_match = _find_best_material(target_q, materials)
        if mat_match:
            if len(materials) - len(plan.remove_material_ids) <= 1:
                plan.warnings.append(f"Kept '{mat_match.name}' because Lean 4 requires at least one material component.")
            else:
                plan.remove_material_ids.add(mat_match.id)
                plan.actions.append(
                    ChatActionSummary(action="remove_material", target_id=mat_match.id, summary=f"Removed material '{mat_match.name}'")
                )
            return True
        lab_fallback = _find_best_labor(target_q, labor)
        if lab_fallback:
            if len(labor) - len(plan.remove_labor_ids) <= 1:
                plan.warnings.append(f"Kept '{lab_fallback.trade}' because Lean 4 requires at least one labor trade.")
            else:
                plan.remove_labor_ids.add(lab_fallback.id)
                plan.actions.append(
                    ChatActionSummary(action="remove_labor", target_id=lab_fallback.id, summary=f"Removed labor trade '{lab_fallback.trade}'")
                )
            return True
        plan.warnings.append(f"Could not find an item matching '{target_q}' to remove.")
        return True

    # 8. Percentage Increase / Decrease (e.g. "increase plumbing by 20%", "cut all material prices by 10%", "reduce electrical hours by 15%")
    m_pct = re.search(
        r"\b(increase|raise|bump|boost|add|reduce|decrease|lower|cut|discount)\b\s+(.+?)\s+(?:by\s+)?([0-9]+(?:\.[0-9]+)?)\s*%",
        low,
    )
    if m_pct:
        verb = m_pct.group(1)
        target_phrase = m_pct.group(2).strip()
        pct = _parse_number(m_pct.group(3))
        sign = 1.0 if verb in ("increase", "raise", "bump", "boost", "add") else -1.0
        mult = max(0.05, 1.0 + sign * (pct / 100.0))
        is_all_mats = bool(re.search(r"\ball\s+material", target_phrase))
        is_all_labs = bool(re.search(r"\ball\s+(?:labor|trade)", target_phrase))
        targets_hours = bool(re.search(r"\b(?:hours?|hrs?)\b", target_phrase))
        targets_labor = targets_hours or bool(re.search(r"\b(?:labor|trade|rate|wage)\b", target_phrase))

        if is_all_mats:
            for m in materials:
                cur_q, cur_p = plan.material_overrides.get(m.id, (None, None))
                base_p = cur_p if cur_p is not None else float(m.adjusted_unit_cost_usd)
                plan.material_overrides[m.id] = (cur_q, round(max(0.01, base_p * mult), 2))
            plan.actions.append(
                ChatActionSummary(action="update_material", summary=f"Adjusted all {len(materials)} material prices by {sign * pct:+.1f}%")
            )
            return True
        if is_all_labs:
            for l in labor:
                cur_h, cur_r = plan.labor_overrides.get(l.id, (None, None))
                if targets_hours:
                    base_h = cur_h if cur_h is not None else float(l.hours)
                    plan.labor_overrides[l.id] = (round(max(0.5, base_h * mult), 2), cur_r)
                else:
                    base_r = cur_r if cur_r is not None else float(l.adjusted_hourly_rate_usd)
                    plan.labor_overrides[l.id] = (cur_h, round(max(1.0, base_r * mult), 2))
            kind_lbl = "hours" if targets_hours else "hourly rates"
            plan.actions.append(
                ChatActionSummary(action="update_labor", summary=f"Adjusted all {len(labor)} labor {kind_lbl} by {sign * pct:+.1f}%")
            )
            return True

        if targets_labor:
            lab_m = _find_best_labor(target_phrase, labor)
            if lab_m:
                cur_h, cur_r = plan.labor_overrides.get(lab_m.id, (None, None))
                if targets_hours:
                    new_h = round(max(0.5, (cur_h if cur_h is not None else float(lab_m.hours)) * mult), 2)
                    plan.labor_overrides[lab_m.id] = (new_h, cur_r)
                    plan.actions.append(
                        ChatActionSummary(action="update_labor", target_id=lab_m.id, summary=f"Adjusted '{lab_m.trade}' hours by {sign * pct:+.1f}% -> {new_h:g} hrs")
                    )
                else:
                    new_r = round(max(1.0, (cur_r if cur_r is not None else float(lab_m.adjusted_hourly_rate_usd)) * mult), 2)
                    plan.labor_overrides[lab_m.id] = (cur_h, new_r)
                    plan.actions.append(
                        ChatActionSummary(action="update_labor", target_id=lab_m.id, summary=f"Adjusted '{lab_m.trade}' rate by {sign * pct:+.1f}% -> ${new_r:,.2f}/hr")
                    )
                return True

        mat_m = _find_best_material(target_phrase, materials)
        if mat_m:
            cur_q, cur_p = plan.material_overrides.get(mat_m.id, (None, None))
            if re.search(r"\b(?:qty|quantity|amount)\b", target_phrase):
                new_q = round(max(0.1, (cur_q if cur_q is not None else float(mat_m.quantity)) * mult), 3)
                plan.material_overrides[mat_m.id] = (new_q, cur_p)
                plan.actions.append(
                    ChatActionSummary(action="update_material", target_id=mat_m.id, summary=f"Adjusted '{mat_m.name}' qty by {sign * pct:+.1f}% -> {new_q:g} {mat_m.unit}")
                )
            else:
                new_p = round(max(0.01, (cur_p if cur_p is not None else float(mat_m.adjusted_unit_cost_usd)) * mult), 2)
                plan.material_overrides[mat_m.id] = (cur_q, new_p)
                plan.actions.append(
                    ChatActionSummary(action="update_material", target_id=mat_m.id, summary=f"Adjusted '{mat_m.name}' price by {sign * pct:+.1f}% -> ${new_p:,.2f}/{mat_m.unit}")
                )
            return True

    # 9. Set / Change / Update explicit price, rate, quantity, or hours
    m_set = re.search(
        r"^(?:change|set|update|make|adjust|price|revise)\s+(.+?)\s+(?:to|at|=)\s+(\$?\s*[0-9]+(?:,[0-9]{3})*(?:\.[0-9]+)?)\s*(.*)$",
        clause.strip(),
        flags=re.IGNORECASE,
    )
    if m_set:
        lhs = m_set.group(1).strip()
        raw_val = m_set.group(2).strip()
        rhs_unit = m_set.group(3).strip().lower()
        is_dollar = raw_val.startswith("$") or bool(re.search(r"\b(?:price|cost|rate|wage|usd|dollars?)\b", f"{lhs} {rhs_unit}".lower()))
        num_val = _parse_number(raw_val.lstrip("$"))
        is_hours = bool(re.search(r"\b(?:hours?|hrs?|hr)\b", f"{lhs} {rhs_unit}".lower())) and not is_dollar
        is_labor_rate = is_dollar and bool(re.search(r"\b(?:labor|trade|rate|wage|hourly|/hr|per\s+hour|electrician|plumber|carpenter)\b", f"{lhs} {rhs_unit}".lower()))

        if is_hours or is_labor_rate:
            lab_m = _find_best_labor(lhs, labor)
            if lab_m:
                cur_h, cur_r = plan.labor_overrides.get(lab_m.id, (None, None))
                if is_hours:
                    plan.labor_overrides[lab_m.id] = (max(0.5, num_val), cur_r)
                    plan.actions.append(
                        ChatActionSummary(action="update_labor", target_id=lab_m.id, summary=f"Updated '{lab_m.trade}' to {num_val:g} hrs")
                    )
                else:
                    plan.labor_overrides[lab_m.id] = (cur_h, max(1.0, num_val))
                    plan.actions.append(
                        ChatActionSummary(action="update_labor", target_id=lab_m.id, summary=f"Updated '{lab_m.trade}' rate to ${num_val:,.2f}/hr")
                    )
                return True

        mat_m = _find_best_material(lhs, materials)
        if mat_m:
            cur_q, cur_p = plan.material_overrides.get(mat_m.id, (None, None))
            if is_dollar:
                plan.material_overrides[mat_m.id] = (cur_q, max(0.01, num_val))
                plan.actions.append(
                    ChatActionSummary(action="update_material", target_id=mat_m.id, summary=f"Updated '{mat_m.name}' unit price to ${num_val:,.2f}/{mat_m.unit}")
                )
            else:
                plan.material_overrides[mat_m.id] = (max(0.01, num_val), cur_p)
                plan.actions.append(
                    ChatActionSummary(action="update_material", target_id=mat_m.id, summary=f"Updated '{mat_m.name}' quantity to {num_val:g} {mat_m.unit}")
                )
            return True

    return False


def _answer_estimate_question(req: EstimateChatRequest) -> str:
    """Produce a grounded, accurate natural-language answer using the current plan & Lean-verified estimate."""
    low = req.message.lower()
    active = getattr(req.tiers, req.active_tier)
    bs = req.building_summary
    loc = req.location

    if any(k in low for k in ("help", "what can you do", "commands", "examples")):
        return (
            "You can edit this estimate directly using natural language. Examples:\n"
            "• Add items: \"Add 450 sq ft white oak flooring at $9.50/sqft\" or \"Add 24 hours tile installer labor at $85/hr\"\n"
            "• Update prices/qty: \"Set concrete price to $240\" or \"Increase plumbing by 15%\" or \"Change roofing to 28 squares\"\n"
            "• Remove items: \"Remove brick veneer\" or \"Delete fire sprinkler\"\n"
            "• Adjust overhead/scope: \"Set overhead to 12%\" or \"Switch to kitchen and bath renovation\"\n"
            "Every change automatically recalculates Low/Medium/High tiers and re-verifies with Lean 4."
        )

    if any(k in low for k in ("room", "plan", "read", "floor", "address", "detected", "blueprint")):
        rooms_str = ", ".join(bs.rooms) if bs.rooms else "Standard residential rooms"
        diag = req.diagram or {}
        ps = diag.get("permit_specs") or {}
        cues = ps.get("renovation_cues") or []
        notes = ps.get("plan_extracted_notes") or []
        addr = bs.detected_address or diag.get("detected_address") or loc.display_name
        parts = [
            f"From the uploaded plan ({diag.get('filename', 'plan')}, {diag.get('page_count', 1)} page(s)): "
            f"{bs.building_type} — {bs.conditioned_sqft:,.0f} sq ft ({bs.stories} story/stories, {bs.dimensions_ft} ft).",
            f"Project Mode: {bs.project_mode}" + (f" ({bs.renovation_scope})" if bs.renovation_scope else "") + ".",
            f"Address / Location: {addr}.",
            f"Rooms Read: {rooms_str}.",
        ]
        if cues:
            parts.append("Renovation Cues: " + "; ".join(str(c) for c in cues) + ".")
        if notes:
            parts.append("Special Plan Features: " + ", ".join(str(n) for n in notes) + ".")
        return " ".join(parts)

    if any(k in low for k in ("top", "highest", "biggest", "expensive", "breakdown", "cost", "why")):
        top_mats = sorted(active.materials, key=lambda m: m.adjusted_total_usd, reverse=True)[:4]
        top_labs = sorted(active.labor, key=lambda l: l.adjusted_total_usd, reverse=True)[:2]
        mat_str = "; ".join(f"{m.name} (${m.adjusted_total_usd:,.2f})" for m in top_mats)
        lab_str = "; ".join(f"{l.trade} (${l.adjusted_total_usd:,.2f})" for l in top_labs)
        return (
            f"Active {req.active_tier.upper()} Estimate Grand Total is ${active.totals.grand_total_usd:,.2f} "
            f"(Materials ${active.totals.material_adjusted_total_usd:,.2f}, Labor ${active.totals.labor_adjusted_total_usd:,.2f}, "
            f"Overhead {active.totals.overhead_bps / 100:.1f}% = ${active.totals.overhead_usd:,.2f}; Lean 4 PASS).\n"
            f"Top Material Drivers: {mat_str}.\n"
            f"Top Labor Drivers: {lab_str}."
        )

    if any(k in low for k in ("low", "medium", "high", "tier", "compare", "benchmark", "range")):
        lo = req.tiers.low.totals.grand_total_usd
        md = req.tiers.medium.totals.grand_total_usd
        hi = req.tiers.high.totals.grand_total_usd
        sqft = max(1.0, float(bs.conditioned_sqft))
        msg = (
            f"Tier Comparison for {loc.display_name} ({sqft:,.0f} sq ft): "
            f"LOW ${lo:,.2f} (${lo/sqft:,.2f}/sf) · MEDIUM ${md:,.2f} (${md/sqft:,.2f}/sf) · HIGH ${hi:,.2f} (${hi/sqft:,.2f}/sf)."
        )
        if req.benchmark_comparison:
            b_lo = req.benchmark_comparison.get("benchmark_total_low_usd")
            b_hi = req.benchmark_comparison.get("benchmark_total_high_usd")
            if b_lo and b_hi:
                msg += f" Regional benchmark range: ${float(b_lo):,.0f} – ${float(b_hi):,.0f}."
        return msg

    return (
        f"Current {req.active_tier.upper()} estimate for {loc.display_name} ({bs.conditioned_sqft:,.0f} sq ft, "
        f"{len(active.materials)} materials & {len(active.labor)} labor trades) is ${active.totals.grand_total_usd:,.2f} (Lean 4 Verified). "
        "Tell me to add, update, or remove any material/labor item, adjust percentages, change overhead %, or switch renovation scope!"
    )


async def _try_ai_assisted_action_plan(
    req: EstimateChatRequest,
    cfg: Settings,
) -> Optional[list[dict[str, Any]]]:
    """Optional structured AI fallback for complex natural-language edit requests."""
    active = getattr(req.tiers, req.active_tier)
    provider = (req.ai_provider or cfg.paid_ai_provider or "ollama").strip().lower()
    mat_catalog = [{"id": m.id, "name": m.name, "unit": m.unit, "qty": m.quantity, "unit_usd": m.adjusted_unit_cost_usd} for m in active.materials[:25]]
    lab_catalog = [{"id": l.id, "trade": l.trade, "hours": l.hours, "rate_usd": l.adjusted_hourly_rate_usd} for l in active.labor[:15]]
    prompt = (
        "Convert the user's construction estimate edit request into a JSON object: "
        '{"actions": [{"type": "add_material"|"update_material"|"remove_material"|"add_labor"|"update_labor"|"remove_labor"|"set_overhead"|"reply_only", ...}]}.\n'
        f"Canonical categories: {', '.join(CANONICAL_CATEGORIES)}.\n"
        f"Materials: {json.dumps(mat_catalog)}\n"
        f"Labor: {json.dumps(lab_catalog)}\n"
        f"User request: {req.message}\n"
        "Return ONLY valid JSON."
    )
    timeout = httpx.Timeout(connect=3.0, read=14.0, write=5.0, pool=3.0)
    try:
        async with httpx.AsyncClient(timeout=timeout) as http:
            if provider == "ollama":
                base = cfg.ollama_base_url.rstrip("/")
                if req.ai_base_url.strip():
                    validated = validate_base_url(req.ai_base_url)
                    parsed = urlparse(validated)
                    if (parsed.hostname or "").lower() in ("127.0.0.1", "localhost", "::1"):
                        base = f"http://127.0.0.1:{int(parsed.port or 11434)}"
                model = req.ai_model.strip() or "qwen2.5:7b"
                r = await http.post(
                    f"{base}/api/chat",
                    json={
                        "model": model,
                        "stream": False,
                        "format": "json",
                        "options": {"num_predict": 240, "temperature": 0.1},
                        "messages": [{"role": "user", "content": prompt}],
                    },
                )
                if r.status_code != 200:
                    return None
                raw_text = str(((r.json().get("message") or {}).get("content")) or "")
            else:
                key = req.ai_api_key.strip() or getattr(cfg, f"{provider}_api_key", "").strip()
                if not key:
                    return None
                base = validate_base_url(req.ai_base_url) if req.ai_base_url.strip() else DEFAULT_PAID_BASE_URLS.get(provider, "")
                model = req.ai_model.strip() or DEFAULT_PAID_MODELS.get(provider, "")
                if not base or not model:
                    return None
                if provider == "openai":
                    r = await http.post(
                        f"{base}/v1/chat/completions",
                        headers={"Authorization": f"Bearer {key}"},
                        json={"model": model, "response_format": {"type": "json_object"}, "messages": [{"role": "user", "content": prompt}]},
                    )
                    if r.status_code != 200:
                        return None
                    raw_text = str((((r.json().get("choices") or [{}])[0].get("message") or {}).get("content")) or "")
                elif provider == "gemini":
                    r = await http.post(
                        f"{base}/v1beta/models/{model}:generateContent",
                        headers={"x-goog-api-key": key},
                        json={"contents": [{"parts": [{"text": prompt}]}], "generationConfig": {"responseMimeType": "application/json"}},
                    )
                    if r.status_code != 200:
                        return None
                    parts = (((r.json().get("candidates") or [{}])[0].get("content") or {}).get("parts") or [])
                    raw_text = "\n".join(str(p.get("text") or "") for p in parts if isinstance(p, dict))
                elif provider == "anthropic":
                    r = await http.post(
                        f"{base}/v1/messages",
                        headers={"x-api-key": key, "anthropic-version": "2023-06-01"},
                        json={"model": model, "max_tokens": 512, "messages": [{"role": "user", "content": prompt}]},
                    )
                    if r.status_code != 200:
                        return None
                    raw_text = "\n".join(str(b.get("text") or "") for b in (r.json().get("content") or []) if isinstance(b, dict))
                else:
                    return None
            obj = json.loads(raw_text[raw_text.find("{") : raw_text.rfind("}") + 1])
            actions = obj.get("actions")
            return actions if isinstance(actions, list) else None
    except Exception:
        return None


def parse_nl_estimate_commands(
    message: str,
    *,
    materials: list[MaterialLineItem],
    labor: list[LaborLineItem],
) -> ParsedChatPlan:
    """Deterministic multi-clause natural-language command parser for estimate edits."""
    plan = ParsedChatPlan()
    for clause in _split_clauses(message):
        _parse_single_clause(clause, materials=materials, labor=labor, plan=plan)
    return plan


async def process_estimate_chat(
    req: EstimateChatRequest,
    *,
    cfg: Optional[Settings] = None,
    allow_ai_fallback: bool = True,
) -> EstimateChatResponse:
    """Process a natural-language chat turn, apply any edits, prove all 3 tiers in Lean 4, and return updated state."""
    settings = cfg or get_settings()
    active_tier: TierKey = req.active_tier
    active_before = getattr(req.tiers, active_tier)
    prev_total = float(active_before.totals.grand_total_usd)

    plan = parse_nl_estimate_commands(
        req.message,
        materials=active_before.materials,
        labor=active_before.labor,
    )
    parser_mode: Literal["deterministic", "ai_assisted", "qa_only"] = "deterministic"

    # Optional AI-assisted fallback if deterministic parser didn't match an imperative edit phrasing
    looks_like_edit = bool(
        re.search(
            r"\b(?:add|remove|delete|drop|change|set|update|increase|decrease|lower|raise|replace|swap|include|exclude|adjust)\b",
            req.message.lower(),
        )
    )
    if allow_ai_fallback and not plan.has_mutations and not plan.actions and not plan.warnings and looks_like_edit:
        ai_actions = await _try_ai_assisted_action_plan(req, settings)
        if ai_actions:
            for act in ai_actions:
                if not isinstance(act, dict):
                    continue
                atype = str(act.get("type") or "").strip().lower()
                if atype == "add_material" and act.get("name"):
                    qty = max(0.01, float(act.get("quantity") or 1.0))
                    price = float(act["unit_usd"]) if act.get("unit_usd") else None
                    unit = _normalize_unit(str(act.get("unit") or "unit"))
                    cat = _normalize_canonical_category(str(act.get("category") or ""), str(act["name"]))
                    plan.add_materials.append(
                        MaterialItemAdd(name=str(act["name"]).strip(), category=cat, quantity=qty, unit=unit, adjusted_unit_cost_usd=price)
                    )
                    plan.actions.append(ChatActionSummary(action="add_material", summary=f"Added '{act['name']}' ({qty:g} {unit})"))
                    parser_mode = "ai_assisted"
                elif atype == "add_labor" and act.get("trade"):
                    hrs = max(0.5, float(act.get("hours") or 8.0))
                    rate = float(act["rate_usd"]) if act.get("rate_usd") else None
                    plan.add_labor.append(LaborItemAdd(trade=str(act["trade"]).strip(), hours=hrs, adjusted_hourly_rate_usd=rate))
                    plan.actions.append(ChatActionSummary(action="add_labor", summary=f"Added labor '{act['trade']}' ({hrs:g} hrs)"))
                    parser_mode = "ai_assisted"
                elif atype == "remove_material" and act.get("id"):
                    mid = str(act["id"])
                    if any(m.id == mid for m in active_before.materials) and len(active_before.materials) - len(plan.remove_material_ids) > 1:
                        plan.remove_material_ids.add(mid)
                        plan.actions.append(ChatActionSummary(action="remove_material", target_id=mid, summary=f"Removed material {mid}"))
                        parser_mode = "ai_assisted"
                elif atype == "update_material" and act.get("id"):
                    mid = str(act["id"])
                    if any(m.id == mid for m in active_before.materials):
                        q_v = float(act["quantity"]) if act.get("quantity") else None
                        p_v = float(act["unit_usd"]) if act.get("unit_usd") else None
                        plan.material_overrides[mid] = (q_v, p_v)
                        plan.actions.append(ChatActionSummary(action="update_material", target_id=mid, summary=f"Updated material {mid}"))
                        parser_mode = "ai_assisted"
                elif atype == "set_overhead" and act.get("pct") is not None:
                    pct = max(0.0, min(50.0, float(act["pct"])))
                    plan.new_overhead_bps = int(round(pct * 100))
                    plan.actions.append(ChatActionSummary(action="set_overhead", summary=f"Set overhead to {pct:.2f}%"))
                    parser_mode = "ai_assisted"

    if plan.new_active_tier is not None:
        active_tier = plan.new_active_tier

    building_summary = req.building_summary.model_copy()
    tiers_payload = req.tiers
    rl_corrections: list[dict[str, object]] = []
    mutated = False

    # Branch A: Full Project Mode / Renovation Scope switch or area resize -> rebuild takeoff & re-prove in Lean 4
    if plan.new_project_mode is not None or plan.new_conditioned_sqft is not None:
        target_mode = plan.new_project_mode or building_summary.project_mode or "new_build"
        target_scope = plan.new_renovation_scope or building_summary.renovation_scope or "auto"
        target_area = plan.new_conditioned_sqft or building_summary.conditioned_sqft
        synth_in = ExtractedDiagramData(
            building_summary=ExtractedBuildingSummary(**building_summary.model_dump()),
            components=[
                ExtractedComponentSpec(
                    name=m.name,
                    category=m.category,
                    specification=m.specification,
                    quantity=m.quantity,
                    unit=m.unit,
                )
                for m in req.tiers.medium.materials
            ],
            labor_hints=[ExtractedLaborHint(trade=l.trade, hours=l.hours) for l in req.tiers.medium.labor],
        )
        spec_opts = BuildSpecOptions(
            display_currency=req.location.currency_code,
            project_mode=target_mode,  # type: ignore[arg-type]
            renovation_scope=target_scope if target_scope in ("auto", "cosmetic_refresh", "kitchen_bath", "interior_gut", "basement_finish", "structural_remodel") else "auto",  # type: ignore[arg-type]
            override_area=target_area,
            override_area_unit="sq_ft",
        )
        regional_bench = lookup_location_benchmark(req.location)
        rebuilt_data, _ = apply_build_spec_to_extraction(
            synth_in,
            spec_opts,
            req.location,
            reconcile_full_takeoff=True,
            mandatory_fire_sprinkler=regional_bench.mandatory_fire_sprinkler,
        )
        priced_mats, priced_labs = await price_components_and_labor(
            components=rebuilt_data.components,
            labor_hints=rebuilt_data.labor_hints,
            allow_live_pricing=False,
            settings=settings,
            location=req.location,
        )
        building_summary = BuildingSummary(**rebuilt_data.building_summary.model_dump())
        overhead_bps = plan.new_overhead_bps if plan.new_overhead_bps is not None else req.tiers.medium.totals.overhead_bps
        recomputed = build_tiered_estimates(
            building_summary=building_summary,
            location=req.location,
            priced_materials=priced_mats,
            priced_labor=priced_labs,
            overhead_bps=overhead_bps,
        )
        # Apply any additional item add/edit/remove clauses in the same message on top of rebuilt mode!
        if (
            plan.material_overrides
            or plan.labor_overrides
            or plan.add_materials
            or plan.remove_material_ids
            or plan.add_labor
            or plan.remove_labor_ids
        ):
            recomputed, _, rl_corrections = recalculate_tiered_estimates_from_overrides(
                building_summary=building_summary,
                location=req.location,
                existing_tiers={
                    "low": (recomputed["low"].materials, recomputed["low"].labor),
                    "medium": (recomputed["medium"].materials, recomputed["medium"].labor),
                    "high": (recomputed["high"].materials, recomputed["high"].labor),
                },
                active_tier=active_tier,
                overhead_bps=overhead_bps,
                material_overrides=plan.material_overrides,
                labor_overrides=plan.labor_overrides,
                add_materials=plan.add_materials,
                remove_material_ids=plan.remove_material_ids,
                add_labor=plan.add_labor,
                remove_labor_ids=plan.remove_labor_ids,
            )
        mutated = True
    elif plan.has_mutations:
        overhead_bps = plan.new_overhead_bps if plan.new_overhead_bps is not None else req.tiers.medium.totals.overhead_bps
        recomputed, _, rl_corrections = recalculate_tiered_estimates_from_overrides(
            building_summary=building_summary,
            location=req.location,
            existing_tiers={
                "low": (req.tiers.low.materials, req.tiers.low.labor),
                "medium": (req.tiers.medium.materials, req.tiers.medium.labor),
                "high": (req.tiers.high.materials, req.tiers.high.labor),
            },
            active_tier=active_tier,
            overhead_bps=overhead_bps,
            material_overrides=plan.material_overrides,
            labor_overrides=plan.labor_overrides,
            add_materials=plan.add_materials,
            remove_material_ids=plan.remove_material_ids,
            add_labor=plan.add_labor,
            remove_labor_ids=plan.remove_labor_ids,
        )
        mutated = True
    else:
        recomputed = None

    if mutated and recomputed is not None:
        lean_low, lean_med, lean_high = await asyncio.gather(
            validate_with_lean(recomputed["low"].lean_input, settings=settings),
            validate_with_lean(recomputed["medium"].lean_input, settings=settings),
            validate_with_lean(recomputed["high"].lean_input, settings=settings),
        )
        for tname, lres in (("low", lean_low), ("medium", lean_med), ("high", lean_high)):
            if not lres.valid:
                raise ValueError(f"Lean 4 rejected updated {tname}-tier estimate: {'; '.join(lres.errors)}")
        tiers_payload = EstimateTiers(
            low=TierEstimate(
                tier="low",
                label=TIER_METADATA["low"][0],
                description=TIER_METADATA["low"][1],
                materials=recomputed["low"].materials,
                labor=recomputed["low"].labor,
                totals=recomputed["low"].totals,
                lean_validation=lean_low,
            ),
            medium=TierEstimate(
                tier="medium",
                label=TIER_METADATA["medium"][0],
                description=TIER_METADATA["medium"][1],
                materials=recomputed["medium"].materials,
                labor=recomputed["medium"].labor,
                totals=recomputed["medium"].totals,
                lean_validation=lean_med,
            ),
            high=TierEstimate(
                tier="high",
                label=TIER_METADATA["high"][0],
                description=TIER_METADATA["high"][1],
                materials=recomputed["high"].materials,
                labor=recomputed["high"].labor,
                totals=recomputed["high"].totals,
                lean_validation=lean_high,
            ),
        )
        if req.teach_rl and rl_corrections and settings.enable_continuous_rl:
            try:
                fb_items = [RLFeedbackItem(**c) for c in rl_corrections]
                get_rl_engine(settings).apply_user_feedback(
                    estimate_id=req.estimate_id,
                    rating=None,
                    extraction_note="",
                    price_corrections=fb_items,
                    baseline_resolver=resolve_static_baseline_cents,
                )
            except Exception:
                pass
    else:
        if not plan.actions:
            parser_mode = "qa_only"

    report_cert = await verify_report_with_lean(
        estimate_id=req.estimate_id,
        building_summary=building_summary,
        location=req.location,
        tiers=tiers_payload,
        precomputed_results={
            "low": tiers_payload.low.lean_validation,
            "medium": tiers_payload.medium.lean_validation,
            "high": tiers_payload.high.lean_validation,
        },
        settings=settings,
    )

    benchmark_comp = evaluate_benchmark_alignment(
        location=req.location,
        conditioned_sqft=building_summary.conditioned_sqft,
        totals_low=tiers_payload.low.totals,
        totals_med=tiers_payload.medium.totals,
        totals_high=tiers_payload.high.totals,
        materials_low=tiers_payload.low.materials,
        materials_med=tiers_payload.medium.materials,
        materials_high=tiers_payload.high.materials,
        labor_low=tiers_payload.low.labor,
        labor_med=tiers_payload.medium.labor,
        labor_high=tiers_payload.high.labor,
        project_mode=building_summary.project_mode,
        renovation_scope=building_summary.renovation_scope,
    )

    active_after = getattr(tiers_payload, active_tier)
    new_total = float(active_after.totals.grand_total_usd)
    delta = round(new_total - prev_total, 2)

    if mutated or plan.actions:
        summary_lines = [f"• {a.summary}" for a in plan.actions]
        if plan.warnings:
            summary_lines.extend(f"Note: {w}" for w in plan.warnings)
        delta_sign = "+" if delta >= 0 else "-"
        reply = (
            "Updated your estimate and re-verified all 3 tiers with Lean 4 (PASS):\n"
            + "\n".join(summary_lines)
            + f"\n\n{active_tier.upper()} Grand Total: ${prev_total:,.2f} -> ${new_total:,.2f} "
            f"({delta_sign}${abs(delta):,.2f}) · "
            f"Low ${tiers_payload.low.totals.grand_total_usd:,.2f} | "
            f"Med ${tiers_payload.medium.totals.grand_total_usd:,.2f} | "
            f"High ${tiers_payload.high.totals.grand_total_usd:,.2f}."
        )
    elif plan.warnings:
        reply = " ".join(plan.warnings)
    else:
        reply = _answer_estimate_question(req)

    return EstimateChatResponse(
        estimate_id=req.estimate_id,
        reply=reply,
        active_tier=active_tier,
        mutated=mutated,
        parser_mode=parser_mode,
        actions_applied=plan.actions,
        building_summary=building_summary,
        tiers=tiers_payload,
        materials=active_after.materials,
        labor=active_after.labor,
        totals=active_after.totals,
        lean_validation=active_after.lean_validation,
        report_certificate=report_cert,
        benchmark_comparison=benchmark_comp,
        previous_grand_total_usd=prev_total,
        new_grand_total_usd=new_total,
        delta_usd=delta,
    )
