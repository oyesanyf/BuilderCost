"""Multi-sheet Lean 4 Certified Microsoft Excel (.xlsx) report generator.

Generates a 9-sheet executive workbook with live Excel formulas (=SUM, ROUND,
cross-sheet reconciliation), currency number formatting, frozen headers, landscape
print setup, embedded room-coded floor plan image, and CWE-1236 formula-injection
protection on all untrusted text fields.

Sheets ("pages"):
  1. Executive Summary      — Lean 4 certificate, KPIs, live Low/Med/High tier links & reconciliation
  2. LOW Estimate           — Complete transparent Low (Economy) itemized materials, labor & math inputs
  3. MEDIUM Estimate        — Complete transparent Medium (Standard) itemized materials, labor & math inputs
  4. HIGH Estimate          — Complete transparent High (Premium) itemized materials, labor & math inputs
  5. 5-Phase & Benchmark    — Regional current-year benchmark & 5-phase cost rollup with =SUM
  6. Materials & Permits    — Active-tier itemized materials, systems, permits & debris with =SUM
  7. Trade Labor            — Active-tier itemized burdened trade labor with =SUM hours & cost
  8. Room Code Schedule     — RM-101..RM-2xx room table with =SUM area + embedded floor plan
  9. Lean 4 & Audit Trail   — Integer-cent proofs, SHA-256 digest, RL telemetry & retailer quotes
"""

from __future__ import annotations

import base64
import io
import re
from decimal import Decimal, ROUND_HALF_UP
from typing import Any, Optional

from openpyxl import Workbook
from openpyxl.drawing.image import Image as XLImage
from openpyxl.styles import Alignment, Border, Font, PatternFill, Side
from openpyxl.utils import get_column_letter
from PIL import Image as PILImage

from app.schemas import ReportCertificate

# Safe Excel cell text prefixes that trigger formula evaluation if unescaped (CWE-1236)
_FORMULA_PREFIXES = ("=", "+", "-", "@", "\t", "\r")

# Consistent executive palette matching BuilderCost Studio UI
NAVY_DARK = "1E3A8A"
NAVY_MID = "1D4ED8"
SLATE_HDR = "F1F5F9"
BLUE_TINT = "EFF6FF"
GREEN_BG = "ECFDF5"
GREEN_TXT = "047857"
RED_BG = "FEF2F2"
RED_TXT = "B91C1C"
BORDER_HEX = "CBD5E1"
WHITE = "FFFFFF"
INK_DARK = "0F172A"
INK_MUTED = "475569"

_THIN_SIDE = Side(style="thin", color=BORDER_HEX)
_NAVY_MED = Side(style="medium", color=NAVY_DARK)
_CELL_BORDER = Border(left=_THIN_SIDE, right=_THIN_SIDE, top=_THIN_SIDE, bottom=_THIN_SIDE)
_TOTAL_BORDER = Border(left=_THIN_SIDE, right=_THIN_SIDE, top=_NAVY_MED, bottom=_NAVY_MED)

_CURRENCY_SYMBOLS: dict[str, str] = {
    "USD": "$",
    "CAD": "CA$",
    "AUD": "A$",
    "NZD": "NZ$",
    "SGD": "S$",
    "HKD": "HK$",
    "GBP": "£",
    "EUR": "€",
    "NGN": "₦",
    "GHS": "GH₵",
    "KES": "KSh ",
    "ZAR": "R ",
    "INR": "₹",
    "JPY": "¥",
    "CNY": "¥",
    "KRW": "₩",
    "AED": "AED ",
    "SAR": "SAR ",
    "MXN": "MX$",
    "BRL": "R$",
    "CHF": "CHF ",
    "PHP": "₱",
}


def _safe_text(val: Any) -> str:
    """Neutralize untrusted text that could be interpreted as an Excel formula (CWE-1236)."""
    s = str(val if val is not None else "")
    if s and s[0] in _FORMULA_PREFIXES:
        return "'" + s
    return s


def _currency_format(currency_code: str) -> str:
    code = (currency_code or "USD").upper()
    sym = _CURRENCY_SYMBOLS.get(code, f"{code} ")
    escaped = sym.replace('"', "")
    if code in ("JPY", "KRW"):
        return f'"{escaped}"#,##0'
    return f'"{escaped}"#,##0.00'


def _excel_float_round_2(val: float) -> float:
    """Simulate Microsoft Excel's IEEE-754 ROUND(val, 2) (half-up on binary float)."""
    return float(Decimal(str(val)).quantize(Decimal("0.01"), rounding=ROUND_HALF_UP))


def _adj_unit_excel_formula(
    row: int,
    base_usd: float,
    mult: float,
    mult_bps: int,
    adj_usd: float,
    fx_rate_ref: str,
) -> str:
    """Return a live Excel formula for Adj. Unit/Rate guaranteed to match Lean 4 integer-cent arithmetic."""
    expected_cents = (int(round(base_usd * 100)) * mult_bps + 5000) // 10000
    if abs((expected_cents / 100.0) - adj_usd) >= 0.005:
        # Developer manual override sitting between integer-cent grid steps
        return f"=ROUND({adj_usd:.2f}*{fx_rate_ref},2)"
    if abs(_excel_float_round_2(base_usd * mult) - adj_usd) < 0.005:
        return f"=ROUND(ROUND(G{row}*H{row},2)*{fx_rate_ref},2)"
    # Exact Lean 4 integer-cent half-up formula immune to IEEE-754 .xx4999999999999 tie drift
    return f"=ROUND(INT((ROUND(G{row}*100,0)*ROUND(H{row}*10000,0)+5000)/10000)/100*{fx_rate_ref},2)"
def _to_display(usd_amount: Any, fx_rate: float) -> float:
    try:
        return round(float(usd_amount or 0.0) * fx_rate, 2)
    except Exception:
        return 0.0


def _style_banner(ws, row: int, max_col: int, title: str, subtitle: str = "") -> int:
    ws.merge_cells(start_row=row, start_column=1, end_row=row, end_column=max_col)
    cell = ws.cell(row=row, column=1, value=_safe_text(title))
    cell.font = Font(name="Calibri", size=14, bold=True, color=WHITE)
    cell.fill = PatternFill("solid", fgColor=NAVY_DARK)
    cell.alignment = Alignment(horizontal="left", vertical="center", indent=1)
    ws.row_dimensions[row].height = 28
    next_row = row + 1
    if subtitle:
        ws.merge_cells(start_row=next_row, start_column=1, end_row=next_row, end_column=max_col)
        sc = ws.cell(row=next_row, column=1, value=_safe_text(subtitle))
        sc.font = Font(name="Calibri", size=10, italic=True, color=INK_MUTED)
        sc.fill = PatternFill("solid", fgColor=SLATE_HDR)
        sc.alignment = Alignment(horizontal="left", vertical="center", indent=1)
        ws.row_dimensions[next_row].height = 20
        next_row += 1
    return next_row


def _style_section_header(ws, row: int, max_col: int, text: str) -> int:
    ws.merge_cells(start_row=row, start_column=1, end_row=row, end_column=max_col)
    c = ws.cell(row=row, column=1, value=_safe_text(text))
    c.font = Font(name="Calibri", size=11, bold=True, color=NAVY_DARK)
    c.fill = PatternFill("solid", fgColor=BLUE_TINT)
    c.alignment = Alignment(horizontal="left", vertical="center", indent=1)
    ws.row_dimensions[row].height = 22
    for col in range(1, max_col + 1):
        ws.cell(row=row, column=col).border = Border(bottom=_NAVY_MED)
    return row + 1


def _style_table_headers(ws, row: int, headers: list[str], right_cols: set[int] | None = None) -> int:
    right = right_cols or set()
    ws.row_dimensions[row].height = 22
    for idx, label in enumerate(headers, start=1):
        c = ws.cell(row=row, column=idx, value=_safe_text(label))
        c.font = Font(name="Calibri", size=10, bold=True, color=WHITE)
        c.fill = PatternFill("solid", fgColor=NAVY_MID)
        c.alignment = Alignment(
            horizontal="right" if idx in right else "left",
            vertical="center",
            wrap_text=True,
        )
        c.border = _CELL_BORDER
    return row + 1


def _configure_sheet_print(ws, *, freeze_cell: str = "A2", col_widths: dict[int, float] | None = None) -> None:
    ws.views.sheetView[0].showGridLines = True
    ws.freeze_panes = freeze_cell
    ws.page_setup.orientation = ws.ORIENTATION_LANDSCAPE
    ws.page_setup.paperSize = ws.PAPERSIZE_LETTER
    ws.sheet_properties.pageSetUpPr.fitToPage = True
    ws.page_setup.fitToWidth = 1
    ws.page_setup.fitToHeight = 0
    if col_widths:
        for col_idx, width in col_widths.items():
            ws.column_dimensions[get_column_letter(col_idx)].width = width


def _decode_data_url_image(data_url: str, max_width: int = 760) -> Optional[XLImage]:
    if not data_url or not isinstance(data_url, str):
        return None
    m = re.match(r"^data:image/[a-zA-Z0-9.+-]+;base64,(.+)$", data_url.strip(), re.DOTALL)
    if not m:
        return None
    try:
        raw = base64.b64decode(m.group(1), validate=True)
        pil_img = PILImage.open(io.BytesIO(raw)).convert("RGB")
        if pil_img.width > max_width:
            ratio = max_width / float(pil_img.width)
            pil_img = pil_img.resize(
                (max_width, max(1, int(pil_img.height * ratio))),
                PILImage.Resampling.LANCZOS,
            )
        buf = io.BytesIO()
        pil_img.save(buf, format="PNG")
        buf.seek(0)
        xl_img = XLImage(buf)
        xl_img.width = pil_img.width
        xl_img.height = pil_img.height
        return xl_img
    except Exception:
        return None


_TIER_SHEET_NAMES: dict[str, str] = {
    "low": "LOW Estimate",
    "medium": "MEDIUM Estimate",
    "high": "HIGH Estimate",
}

_TIER_TAB_COLORS: dict[str, str] = {
    "low": "059669",
    "medium": "1D4ED8",
    "high": "7C3AED",
}

_TIER_METHODOLOGY_NOTES: dict[str, str] = {
    "low": "Economy / builder-grade material unit pricing; finish-trade labor scaled 0.94x; exact regional bps multipliers + overhead applied.",
    "medium": "Standard retail mid-range baseline (Home Depot / Lowe's / regional benchmarks); 1.00x base labor hours; exact regional bps multipliers.",
    "high": "Premium / custom architectural material unit pricing; finish-trade labor scaled 1.12x, MEP & roofing scaled 1.05x; exact regional bps multipliers.",
}


def _format_material_source_basis(m: dict[str, Any]) -> str:
    """Build a concise, transparent source & pricing-basis note showing how the base unit price was obtained."""
    src_name = str(m.get("source_name") or m.get("pricing_source") or "Regional Baseline").strip()
    quotes = m.get("retailer_quotes") or []
    parts: list[str] = [src_name]
    if isinstance(quotes, list) and quotes:
        top_q = quotes[0] if isinstance(quotes[0], dict) else None
        if top_q:
            q_ret = str(top_q.get("retailer") or "").strip()
            q_price = top_q.get("unit_price_usd")
            if q_ret and isinstance(q_price, (int, float)) and q_price > 0:
                parts.append(f"Quote: {q_ret} ${float(q_price):,.2f}")
    fb = str(m.get("fallback_reason") or "").strip()
    if fb and fb.lower() not in src_name.lower():
        parts.append(fb)
    return " · ".join(p for p in parts if p)


def _labor_tier_basis_note(trade: str, tier_key: str) -> str:
    if tier_key == "medium":
        return "1.00x standard hrs"
    low = (trade or "").lower()
    is_finish = any(k in low for k in ("drywall", "paint", "finish", "trim", "interior", "floor", "tile"))
    is_mep_or_roof = any(k in low for k in ("electrical", "plumbing", "hvac", "mechanical", "roof", "siding", "exterior"))
    if tier_key == "low":
        return "0.94x economy finish hrs" if is_finish else "1.00x base hrs"
    if is_finish:
        return "1.12x custom finish hrs"
    if is_mep_or_roof:
        return "1.05x upgraded MEP/roof hrs"
    return "1.00x base hrs"


def _populate_tier_itemized_sheet(
    ws,
    *,
    tier_key: str,
    tier_data: dict[str, Any],
    building_summary: dict[str, Any],
    location: dict[str, Any],
    prop_name: str,
    plan_name: str,
    ccy: str,
    fx_rate: float,
    money_fmt: str,
    usd_fmt: str,
) -> dict[str, Any]:
    """Populate a dedicated LOW / MEDIUM / HIGH itemized sheet with full calculation inputs & formulas."""
    ws.sheet_properties.tabColor = _TIER_TAB_COLORS.get(tier_key, NAVY_MID)

    totals: dict[str, Any] = tier_data.get("totals") or {}
    mat_items: list[dict[str, Any]] = tier_data.get("materials") or []
    lab_items: list[dict[str, Any]] = tier_data.get("labor") or []
    lv: dict[str, Any] = tier_data.get("lean_validation") or {}
    tier_label = str(tier_data.get("label") or tier_key.upper())

    mat_bps = int(location.get("material_multiplier_bps") or round(float(location.get("material_multiplier") or 1.0) * 10000))
    lab_bps = int(location.get("labor_multiplier_bps") or round(float(location.get("labor_multiplier") or 1.0) * 10000))
    mat_mult = mat_bps / 10000.0
    lab_mult = lab_bps / 10000.0

    if totals.get("overhead_bps") is not None:
        ovh_bps = int(totals.get("overhead_bps") or 0)
        ovh_rate = ovh_bps / 10000.0
    elif totals.get("overhead_percent") is not None:
        ovh_rate = float(totals.get("overhead_percent") or 0.0) / 100.0
        ovh_bps = int(round(ovh_rate * 10000))
    else:
        direct_base = float(totals.get("material_adjusted_total_usd") or 0.0) + float(
            totals.get("labor_adjusted_total_usd") or 0.0
        )
        ovh_rate = (float(totals.get("overhead_usd") or 0.0) / direct_base) if direct_base > 0 else 0.0
        ovh_bps = int(round(ovh_rate * 10000))
    ovh_pct = ovh_rate * 100.0

    sqft = float(building_summary.get("conditioned_sqft") or 0.0)
    footprint = float(building_summary.get("footprint_sqft") or 0.0)
    lean_valid = bool(lv.get("valid"))
    grand_cents = int(totals.get("grand_total_cents") or 0)
    grand_usd = float(totals.get("grand_total_usd") or 0.0)
    mat_cents = int(totals.get("material_adjusted_total_cents") or 0)
    mat_usd = float(totals.get("material_adjusted_total_usd") or 0.0)
    lab_cents = int(totals.get("labor_adjusted_total_cents") or 0)
    lab_usd = float(totals.get("labor_adjusted_total_usd") or 0.0)

    pmode = str(building_summary.get("project_mode") or "new_build").replace("_", " ").title()
    pscope = str(building_summary.get("renovation_scope") or "").replace("_", " ").title()
    mode_tag = f"{pmode} ({pscope})" if pscope else pmode
    r = _style_banner(
        ws,
        1,
        12,
        f"BuilderCost Studio — Fully Itemized {tier_key.upper()} Estimate ({tier_label})",
        f"Property: {prop_name}  |  Mode: {mode_tag}  |  Plan: {plan_name}  |  Currency: {ccy} (1 USD = {fx_rate:.4f} {ccy})  |  Lean 4: {'PASS' if lean_valid else 'FAIL'}",
    )
    r += 1

    # Section 1: Explicit Calculation Inputs & Multipliers (referenced live by every row formula below!)
    r = _style_section_header(ws, r, 12, "1. Numbers, Multipliers & Formula Inputs Used to Arrive at This Estimate")
    param_row_1 = r
    param_row_2 = r + 1
    mat_mult_ref = f"$B${param_row_1}"
    lab_mult_ref = f"$E${param_row_1}"
    ovh_rate_ref = f"$H${param_row_1}"
    fx_rate_ref = f"$K${param_row_1}"
    sqft_ref = f"$B${param_row_2}"

    p1_entries = [
        (1, "Material Regional Mult.", True, None),
        (2, mat_mult, False, '0.0000"x"'),
        (3, f"{mat_bps:,} bps", False, None),
        (4, "Labor Regional Mult.", True, None),
        (5, lab_mult, False, '0.0000"x"'),
        (6, f"{lab_bps:,} bps", False, None),
        (7, "Overhead & Contingency", True, None),
        (8, ovh_rate, False, "0.00%"),
        (9, f"{ovh_bps:,} bps", False, None),
        (10, f"FX Rate (USD -> {ccy})", True, None),
        (11, fx_rate, False, "0.0000"),
        (12, f"Display: {ccy}", False, None),
    ]
    ws.row_dimensions[param_row_1].height = 22
    for col_i, val, is_lbl, num_fmt in p1_entries:
        c = ws.cell(row=param_row_1, column=col_i, value=val if isinstance(val, (int, float)) else _safe_text(val))
        c.font = Font(
            name="Calibri",
            size=10,
            bold=(is_lbl or isinstance(val, (int, float))),
            color=INK_MUTED if is_lbl else NAVY_DARK,
        )
        c.border = _CELL_BORDER
        if num_fmt:
            c.number_format = num_fmt
            c.alignment = Alignment(horizontal="right", vertical="center")
            c.fill = PatternFill("solid", fgColor=BLUE_TINT)
        else:
            c.alignment = Alignment(horizontal="left", vertical="center")

    ws.row_dimensions[param_row_2].height = 24
    ws.cell(row=param_row_2, column=1, value="Conditioned Area (sq ft)").font = Font(name="Calibri", size=10, bold=True, color=INK_MUTED)
    c_sqft = ws.cell(row=param_row_2, column=2, value=sqft)
    c_sqft.font = Font(name="Calibri", size=10, bold=True, color=NAVY_DARK)
    c_sqft.number_format = "#,##0"
    c_sqft.alignment = Alignment(horizontal="right", vertical="center")
    c_sqft.fill = PatternFill("solid", fgColor=BLUE_TINT)
    ws.cell(row=param_row_2, column=3, value=f"Footprint: {footprint:,.0f} sq ft").font = Font(name="Calibri", size=9.5, color=INK_MUTED)

    ws.cell(row=param_row_2, column=4, value="Tier Pricing Basis").font = Font(name="Calibri", size=10, bold=True, color=INK_MUTED)
    ws.merge_cells(start_row=param_row_2, start_column=5, end_row=param_row_2, end_column=9)
    c_meth = ws.cell(row=param_row_2, column=5, value=_safe_text(_TIER_METHODOLOGY_NOTES.get(tier_key, tier_label)))
    c_meth.font = Font(name="Calibri", size=9.5, italic=True, color=INK_DARK)
    c_meth.alignment = Alignment(horizontal="left", vertical="center", wrap_text=True)

    ws.cell(row=param_row_2, column=10, value="Lean 4 Proof").font = Font(name="Calibri", size=10, bold=True, color=INK_MUTED)
    ws.merge_cells(start_row=param_row_2, start_column=11, end_row=param_row_2, end_column=12)
    c_lv = ws.cell(
        row=param_row_2,
        column=11,
        value=f"{'PASS (exit 0)' if lean_valid else 'FAIL'} · {grand_cents:,} cents",
    )
    c_lv.font = Font(name="Consolas", size=9.5, bold=True, color=GREEN_TXT if lean_valid else RED_TXT)
    c_lv.fill = PatternFill("solid", fgColor=GREEN_BG if lean_valid else RED_BG)
    c_lv.alignment = Alignment(horizontal="center", vertical="center")
    for col_i in range(1, 13):
        ws.cell(row=param_row_2, column=col_i).border = _CELL_BORDER
    ws.cell(row=param_row_2, column=12).fill = PatternFill("solid", fgColor=GREEN_BG if lean_valid else RED_BG)

    r = param_row_2 + 2

    # Section 2: Fully Itemized Materials, Systems, Permits & Debris
    r = _style_section_header(
        ws,
        r,
        12,
        f"2. Fully Itemized Materials, Systems, Permits & Debris — {tier_key.upper()} Tier ({len(mat_items)} line items)",
    )
    r = _style_table_headers(
        ws,
        r,
        [
            "#",
            "Component",
            "Specification",
            "CSI Category",
            "Qty",
            "Unit",
            "Base Unit (USD)",
            "Mat. Mult.",
            f"Adj. Unit ({ccy})",
            f"Line Total ({ccy})",
            "Pricing Source & Quote Basis",
            "Quote / Reference URL",
        ],
        right_cols={1, 5, 7, 8, 9, 10},
    )
    mat_start_row = r
    for idx, m in enumerate(mat_items, start=1):
        qty_v = float(m.get("quantity") or 0.0)
        base_u_usd = round(float(m.get("base_unit_cost_usd") or 0.0), 2)
        adj_u_usd = round(float(m.get("adjusted_unit_cost_usd") or 0.0), 2)
        adj_unit_formula = _adj_unit_excel_formula(r, base_u_usd, mat_mult, mat_bps, adj_u_usd, fx_rate_ref)
        line_total_formula = f"=ROUND(E{r}*I{r},2)"

        row_vals = [
            idx,
            _safe_text(m.get("name") or ""),
            _safe_text(m.get("specification") or ""),
            _safe_text(m.get("category") or ""),
            qty_v,
            _safe_text(m.get("unit") or ""),
            base_u_usd,
            f"={mat_mult_ref}",
            adj_unit_formula,
            line_total_formula,
            _safe_text(_format_material_source_basis(m)),
            _safe_text(m.get("source_url") or ""),
        ]
        for c_idx, val in enumerate(row_vals, start=1):
            cell = ws.cell(row=r, column=c_idx, value=val)
            cell.font = Font(name="Calibri", size=10, bold=(c_idx in (2, 10)), color=INK_DARK)
            cell.border = _CELL_BORDER
            if c_idx == 1:
                cell.alignment = Alignment(horizontal="right", vertical="top")
            elif c_idx == 5:
                cell.number_format = "#,##0.00"
                cell.alignment = Alignment(horizontal="right", vertical="top")
            elif c_idx == 7:
                cell.number_format = usd_fmt
                cell.alignment = Alignment(horizontal="right", vertical="top")
            elif c_idx == 8:
                cell.number_format = '0.0000"x"'
                cell.alignment = Alignment(horizontal="right", vertical="top")
            elif c_idx in (9, 10):
                cell.number_format = money_fmt
                cell.alignment = Alignment(horizontal="right", vertical="top")
            else:
                cell.alignment = Alignment(horizontal="left", vertical="top", wrap_text=True)
        if idx % 2 == 0:
            for c_idx in range(1, 13):
                ws.cell(row=r, column=c_idx).fill = PatternFill("solid", fgColor="F8FAFC")
        r += 1

    mat_end_row = max(mat_start_row, r - 1)
    mat_total_row = r
    ws.merge_cells(start_row=mat_total_row, start_column=1, end_row=mat_total_row, end_column=9)
    mlbl = ws.cell(
        row=mat_total_row,
        column=1,
        value=f"SUBTOTAL — ITEMIZED MATERIALS, SYSTEMS, PERMITS & DEBRIS ({len(mat_items)} items)",
    )
    mlbl.font = Font(name="Calibri", size=10.5, bold=True, color=NAVY_DARK)
    mlbl.alignment = Alignment(horizontal="left", vertical="center", indent=1)
    mtot = ws.cell(
        row=mat_total_row,
        column=10,
        value=f"=SUM(J{mat_start_row}:J{mat_end_row})" if mat_items else 0.0,
    )
    mtot.font = Font(name="Calibri", size=11, bold=True, color=NAVY_DARK)
    mtot.number_format = money_fmt
    mtot.alignment = Alignment(horizontal="right", vertical="center")
    ws.cell(row=mat_total_row, column=11, value=f"Lean 4 USD exact: ${mat_usd:,.2f} ({mat_cents:,} cents)").font = Font(
        name="Consolas", size=9, italic=True, color=INK_MUTED
    )
    ws.cell(row=mat_total_row, column=12, value=f"Formula: SUM(J{mat_start_row}:J{mat_end_row})").font = Font(
        name="Consolas", size=9, italic=True, color=INK_MUTED
    )
    ws.row_dimensions[mat_total_row].height = 24
    for c_idx in range(1, 13):
        cell = ws.cell(row=mat_total_row, column=c_idx)
        cell.fill = PatternFill("solid", fgColor=BLUE_TINT)
        cell.border = _TOTAL_BORDER

    r = mat_total_row + 2

    # Section 3: Fully Itemized Burdened Trade Labor (aligned on columns E–L!)
    r = _style_section_header(
        ws,
        r,
        12,
        f"3. Fully Itemized Burdened Trade Labor — {tier_key.upper()} Tier ({len(lab_items)} trades)",
    )
    lab_hdr_row = r
    r = _style_table_headers(
        ws,
        r,
        [
            "#",
            "Construction Trade",
            "",
            "",
            "Hours",
            "Unit",
            "Base Rate (USD/hr)",
            "Lab. Mult.",
            f"Adj. Rate ({ccy}/hr)",
            f"Line Total ({ccy})",
            "Wage Source & Tier Hours Basis",
            "Reference URL",
        ],
        right_cols={1, 5, 7, 8, 9, 10},
    )
    ws.merge_cells(start_row=lab_hdr_row, start_column=2, end_row=lab_hdr_row, end_column=4)

    lab_start_row = r
    for idx, lab in enumerate(lab_items, start=1):
        hrs = float(lab.get("hours") or 0.0)
        base_r_usd = round(float(lab.get("base_hourly_rate_usd") or 0.0), 2)
        adj_r_usd = round(float(lab.get("adjusted_hourly_rate_usd") or 0.0), 2)
        adj_rate_formula = _adj_unit_excel_formula(r, base_r_usd, lab_mult, lab_bps, adj_r_usd, fx_rate_ref)
        lab_line_formula = f"=ROUND(E{r}*I{r},2)"

        trade_name = str(lab.get("trade") or "")
        src_base = str(lab.get("source_name") or lab.get("pricing_source") or "Regional Trade Rate").strip()
        tier_hr_note = _labor_tier_basis_note(trade_name, tier_key)
        src_full = f"{src_base} · {tier_hr_note}"

        ws.merge_cells(start_row=r, start_column=2, end_row=r, end_column=4)
        ws.cell(row=r, column=1, value=idx)
        ws.cell(row=r, column=2, value=_safe_text(trade_name))
        ws.cell(row=r, column=5, value=hrs)
        ws.cell(row=r, column=6, value="hrs")
        ws.cell(row=r, column=7, value=base_r_usd)
        ws.cell(row=r, column=8, value=f"={lab_mult_ref}")
        ws.cell(row=r, column=9, value=adj_rate_formula)
        ws.cell(row=r, column=10, value=lab_line_formula)
        ws.cell(row=r, column=11, value=_safe_text(src_full))
        ws.cell(row=r, column=12, value=_safe_text(lab.get("source_url") or ""))

        for c_idx in range(1, 13):
            cell = ws.cell(row=r, column=c_idx)
            cell.font = Font(name="Calibri", size=10, bold=(c_idx in (2, 10)), color=INK_DARK)
            cell.border = _CELL_BORDER
            if c_idx == 1:
                cell.alignment = Alignment(horizontal="right", vertical="top")
            elif c_idx == 5:
                cell.number_format = '#,##0.0'
                cell.alignment = Alignment(horizontal="right", vertical="top")
            elif c_idx == 7:
                cell.number_format = usd_fmt
                cell.alignment = Alignment(horizontal="right", vertical="top")
            elif c_idx == 8:
                cell.number_format = '0.0000"x"'
                cell.alignment = Alignment(horizontal="right", vertical="top")
            elif c_idx in (9, 10):
                cell.number_format = money_fmt
                cell.alignment = Alignment(horizontal="right", vertical="top")
            else:
                cell.alignment = Alignment(horizontal="left", vertical="top", wrap_text=True)
        if idx % 2 == 0:
            for c_idx in range(1, 13):
                ws.cell(row=r, column=c_idx).fill = PatternFill("solid", fgColor="F8FAFC")
        r += 1

    lab_end_row = max(lab_start_row, r - 1)
    lab_total_row = r
    ws.merge_cells(start_row=lab_total_row, start_column=1, end_row=lab_total_row, end_column=4)
    llbl = ws.cell(
        row=lab_total_row,
        column=1,
        value=f"SUBTOTAL — ITEMIZED BURDENED TRADE LABOR ({len(lab_items)} trades)",
    )
    llbl.font = Font(name="Calibri", size=10.5, bold=True, color=NAVY_DARK)
    llbl.alignment = Alignment(horizontal="left", vertical="center", indent=1)

    lhrs = ws.cell(
        row=lab_total_row,
        column=5,
        value=f"=SUM(E{lab_start_row}:E{lab_end_row})" if lab_items else 0.0,
    )
    lhrs.font = Font(name="Calibri", size=10.5, bold=True, color=NAVY_DARK)
    lhrs.number_format = "#,##0.0"
    lhrs.alignment = Alignment(horizontal="right", vertical="center")
    ws.cell(row=lab_total_row, column=6, value="hrs").font = Font(name="Calibri", size=10, bold=True, color=INK_MUTED)

    lavg = ws.cell(
        row=lab_total_row,
        column=9,
        value=f"=IF(E{lab_total_row}>0,J{lab_total_row}/E{lab_total_row},0)",
    )
    lavg.font = Font(name="Calibri", size=10, bold=True, color=INK_MUTED)
    lavg.number_format = money_fmt
    lavg.alignment = Alignment(horizontal="right", vertical="center")

    ltot = ws.cell(
        row=lab_total_row,
        column=10,
        value=f"=SUM(J{lab_start_row}:J{lab_end_row})" if lab_items else 0.0,
    )
    ltot.font = Font(name="Calibri", size=11, bold=True, color=NAVY_DARK)
    ltot.number_format = money_fmt
    ltot.alignment = Alignment(horizontal="right", vertical="center")
    ws.cell(row=lab_total_row, column=11, value=f"Lean 4 USD exact: ${lab_usd:,.2f} ({lab_cents:,} cents)").font = Font(
        name="Consolas", size=9, italic=True, color=INK_MUTED
    )
    ws.cell(row=lab_total_row, column=12, value=f"Formula: SUM(J{lab_start_row}:J{lab_end_row})").font = Font(
        name="Consolas", size=9, italic=True, color=INK_MUTED
    )
    ws.row_dimensions[lab_total_row].height = 24
    for c_idx in range(1, 13):
        cell = ws.cell(row=lab_total_row, column=c_idx)
        cell.fill = PatternFill("solid", fgColor=BLUE_TINT)
        cell.border = _TOTAL_BORDER

    r = lab_total_row + 2

    # Section 4: Transparent Step-by-Step Cost Build-Up & Grand Total Derivation
    r = _style_section_header(
        ws,
        r,
        12,
        f"4. Complete Cost Build-Up & Grand Total Reconciliation — {tier_key.upper()} Estimate",
    )
    rec_hdr_row = r
    r = _style_table_headers(
        ws,
        r,
        [
            "Cost Build-Up Component",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "Share of Total",
            f"Amount ({ccy})",
            "Exact Formula / Derivation",
            "Lean 4 Verification / Sq Ft",
        ],
        right_cols={9, 10},
    )
    ws.merge_cells(start_row=rec_hdr_row, start_column=1, end_row=rec_hdr_row, end_column=8)

    rec_mat_row = r
    rec_lab_row = r + 1
    rec_sub_row = r + 2
    rec_ovh_row = r + 3
    rec_grand_row = r + 4

    build_up_rows = [
        (
            rec_mat_row,
            f"1. Total Itemized Materials, Systems, Permits & Debris ({len(mat_items)} items)",
            f"=IF(J{rec_grand_row}>0,J{rec_mat_row}/J{rec_grand_row},0)",
            f"=J{mat_total_row}",
            f"=J{mat_total_row} (Sum of Section 2)",
            f"USD Base: ${mat_usd:,.2f}",
            False,
            False,
        ),
        (
            rec_lab_row,
            f"2. Total Itemized Burdened Trade Labor ({len(lab_items)} trades)",
            f"=IF(J{rec_grand_row}>0,J{rec_lab_row}/J{rec_grand_row},0)",
            f"=J{lab_total_row}",
            f"=J{lab_total_row} (Sum of Section 3)",
            f"USD Base: ${lab_usd:,.2f}",
            False,
            False,
        ),
        (
            rec_sub_row,
            "3. Direct Construction Subtotal (Materials + Labor)",
            f"=IF(J{rec_grand_row}>0,J{rec_sub_row}/J{rec_grand_row},0)",
            f"=J{rec_mat_row}+J{rec_lab_row}",
            f"=J{rec_mat_row}+J{rec_lab_row}",
            "Direct Hard & Permit Cost",
            True,
            False,
        ),
        (
            rec_ovh_row,
            f"4. Overhead, Builder Fee & Contingency ({ovh_pct:.2f}%)",
            f"=IF(J{rec_grand_row}>0,J{rec_ovh_row}/J{rec_grand_row},0)",
            f"=ROUND(J{rec_sub_row}*{ovh_rate_ref},2)",
            f"=ROUND(J{rec_sub_row}*{ovh_rate_ref},2)",
            f"Rate: {ovh_bps:,} bps ({ovh_pct:.2f}%)",
            False,
            False,
        ),
        (
            rec_grand_row,
            f"5. CERTIFIED GRAND TOTAL — {tier_key.upper()} ESTIMATE ({ccy})",
            1.0,
            f"=J{rec_sub_row}+J{rec_ovh_row}",
            f"=IF({sqft_ref}>0,J{rec_grand_row}/{sqft_ref},0)",
            f"Lean 4 USD: ${grand_usd:,.2f} ({grand_cents:,} cents)",
            False,
            True,
        ),
    ]
    for row_i, lbl_txt, share_v, amt_v, formula_note, proof_note, is_sub, is_grand in build_up_rows:
        ws.merge_cells(start_row=row_i, start_column=1, end_row=row_i, end_column=8)
        ws.cell(row=row_i, column=1, value=_safe_text(lbl_txt))
        c_sh = ws.cell(row=row_i, column=9, value=share_v)
        c_sh.number_format = "0.0%"
        c_sh.alignment = Alignment(horizontal="right", vertical="center")
        c_am = ws.cell(row=row_i, column=10, value=amt_v)
        c_am.number_format = money_fmt
        c_am.alignment = Alignment(horizontal="right", vertical="center")
        c_fn = ws.cell(row=row_i, column=11, value=formula_note)
        if is_grand:
            c_fn.number_format = f'{money_fmt}" / sq ft"'
            c_fn.alignment = Alignment(horizontal="right", vertical="center")
        else:
            c_fn.alignment = Alignment(horizontal="left", vertical="center")
        c_pr = ws.cell(row=row_i, column=12, value=_safe_text(proof_note))
        c_pr.alignment = Alignment(horizontal="left", vertical="center")
        ws.row_dimensions[row_i].height = 26 if is_grand else 21
        for col in range(1, 13):
            cell = ws.cell(row=row_i, column=col)
            cell.border = _TOTAL_BORDER if (is_sub or is_grand) else _CELL_BORDER
            if is_grand:
                cell.fill = PatternFill("solid", fgColor=NAVY_DARK)
                cell.font = Font(name="Calibri", size=11.5, bold=True, color=WHITE)
            elif is_sub:
                cell.fill = PatternFill("solid", fgColor=SLATE_HDR)
                cell.font = Font(name="Calibri", size=10.5, bold=True, color=INK_DARK)
            else:
                cell.font = Font(name="Calibri", size=10, bold=(col in (1, 10)), color=INK_DARK)

    _configure_sheet_print(
        ws,
        freeze_cell=f"A{mat_start_row}",
        col_widths={
            1: 5,
            2: 32,
            3: 32,
            4: 18,
            5: 11,
            6: 13,
            7: 16,
            8: 12,
            9: 16,
            10: 17,
            11: 30,
            12: 30,
        },
    )

    return {
        "sheet": ws.title,
        "mat_total_row": mat_total_row,
        "lab_total_row": lab_total_row,
        "rec_sub_row": rec_sub_row,
        "rec_ovh_row": rec_ovh_row,
        "rec_grand_row": rec_grand_row,
    }


def build_certified_excel_workbook(
    *,
    estimate_id: str,
    active_tier: str,
    building_summary: dict[str, Any],
    location: dict[str, Any],
    tiers: dict[str, Any],
    cert: ReportCertificate,
    diagram: Optional[dict[str, Any]] = None,
    benchmark_comparison: Optional[dict[str, Any]] = None,
    rl_learning: Optional[dict[str, Any]] = None,
) -> bytes:
    """Build a 9-sheet Lean 4 Certified Excel (.xlsx) workbook with dedicated LOW/MEDIUM/HIGH sheets."""
    tier_key = (active_tier or "medium").lower()
    if tier_key not in ("low", "medium", "high") or tier_key not in tiers:
        tier_key = "medium" if "medium" in tiers else next(iter(tiers.keys()))

    active_tier_data: dict[str, Any] = tiers[tier_key] or {}
    active_totals: dict[str, Any] = active_tier_data.get("totals") or {}
    mat_items: list[dict[str, Any]] = active_tier_data.get("materials") or []
    lab_items: list[dict[str, Any]] = active_tier_data.get("labor") or []
    diag = diagram or {}
    bc = benchmark_comparison or {}

    ccy = str(location.get("currency_code") or "USD").upper()
    fx_rate = float(location.get("fx_rate_from_usd") or 1.0)
    if fx_rate <= 0:
        fx_rate = 1.0
    money_fmt = _currency_format(ccy)
    usd_fmt = _currency_format("USD")
    sqft = float(building_summary.get("conditioned_sqft") or 0.0)
    prop_name = str(location.get("display_name") or location.get("query") or "Unspecified Location")
    plan_name = str(diag.get("filename") or "diagram")
    tier_label = str(active_tier_data.get("label") or tier_key.upper())

    wb = Workbook()

    # Pre-create all 9 sheets in executive presentation order
    ws_exec = wb.active
    ws_exec.title = "Executive Summary"
    ws_exec.sheet_properties.tabColor = NAVY_DARK

    tier_sheets: dict[str, Any] = {}
    for tk in ("low", "medium", "high"):
        ws_t = wb.create_sheet(_TIER_SHEET_NAMES[tk])
        tier_sheets[tk] = ws_t

    ws_phase = wb.create_sheet("5-Phase & Benchmark")
    ws_phase.sheet_properties.tabColor = "334155"
    ws_mat = wb.create_sheet("Materials & Permits")
    ws_mat.sheet_properties.tabColor = "0F766E"
    ws_lab = wb.create_sheet("Trade Labor")
    ws_lab.sheet_properties.tabColor = "B45309"
    ws_rooms = wb.create_sheet("Room Code Schedule")
    ws_rooms.sheet_properties.tabColor = "4338CA"
    ws_audit = wb.create_sheet("Lean 4 & Audit Trail")
    ws_audit.sheet_properties.tabColor = GREEN_TXT

    # =========================================================================
    # SHEETS 2, 3, 4: Dedicated Itemized LOW / MEDIUM / HIGH Estimate Sheets
    # (built first so Executive Summary links live to EVERY tier's exact rows!)
    # =========================================================================
    tier_refs: dict[str, dict[str, Any]] = {}
    for tk in ("low", "medium", "high"):
        t_obj = tiers.get(tk) or {}
        tier_refs[tk] = _populate_tier_itemized_sheet(
            tier_sheets[tk],
            tier_key=tk,
            tier_data=t_obj,
            building_summary=building_summary,
            location=location,
            prop_name=prop_name,
            plan_name=plan_name,
            ccy=ccy,
            fx_rate=fx_rate,
            money_fmt=money_fmt,
            usd_fmt=usd_fmt,
        )

    # =========================================================================
    # SHEET 3: Materials & Permits (build first so Executive Summary links exact total row!)
    # =========================================================================
    r = _style_banner(
        ws_mat,
        1,
        11,
        f"BuilderCost Studio — Fully Itemized Materials, Systems, Permits & Debris ({tier_key.upper()} Tier)",
        f"Property: {prop_name}  |  Plan: {plan_name}  |  Display Currency: {ccy} (1 USD = {fx_rate:.4f} {ccy})",
    )
    r += 1
    mat_hdr_row = r
    r = _style_table_headers(
        ws_mat,
        r,
        [
            "#",
            "Component",
            "Specification",
            "CSI Category",
            "Qty",
            "Unit",
            f"Base Unit ({ccy})",
            f"Adj. Unit ({ccy})",
            f"Line Total ({ccy})",
            "Pricing Source",
            "Quote / Retailer URL",
        ],
        right_cols={1, 5, 7, 8, 9},
    )
    mat_start_row = r
    for idx, m in enumerate(mat_items, start=1):
        base_u = _to_display(m.get("base_unit_cost_usd"), fx_rate)
        adj_u = _to_display(m.get("adjusted_unit_cost_usd"), fx_rate)
        line_t = _to_display(m.get("adjusted_total_usd"), fx_rate)
        qty_v = float(m.get("quantity") or 0.0)
        vals = [
            idx,
            _safe_text(m.get("name") or ""),
            _safe_text(m.get("specification") or ""),
            _safe_text(m.get("category") or ""),
            qty_v,
            _safe_text(m.get("unit") or ""),
            base_u,
            adj_u,
            line_t,
            _safe_text(m.get("source_name") or m.get("pricing_source") or ""),
            _safe_text(m.get("source_url") or ""),
        ]
        for c_idx, val in enumerate(vals, start=1):
            cell = ws_mat.cell(row=r, column=c_idx, value=val)
            cell.font = Font(name="Calibri", size=10, bold=(c_idx in (2, 9)), color=INK_DARK)
            cell.border = _CELL_BORDER
            if c_idx == 1:
                cell.alignment = Alignment(horizontal="right", vertical="top")
            elif c_idx == 5:
                cell.number_format = "#,##0.00"
                cell.alignment = Alignment(horizontal="right", vertical="top")
            elif c_idx in (7, 8, 9):
                cell.number_format = money_fmt
                cell.alignment = Alignment(horizontal="right", vertical="top")
            else:
                cell.alignment = Alignment(horizontal="left", vertical="top", wrap_text=True)
        if idx % 2 == 0:
            for c_idx in range(1, 12):
                ws_mat.cell(row=r, column=c_idx).fill = PatternFill("solid", fgColor="F8FAFC")
        r += 1

    mat_end_row = max(mat_start_row, r - 1)
    mat_total_row = r
    ws_mat.merge_cells(start_row=mat_total_row, start_column=1, end_row=mat_total_row, end_column=8)
    lbl = ws_mat.cell(
        row=mat_total_row,
        column=1,
        value=f"TOTAL ITEMIZED MATERIALS, SYSTEMS, PERMITS & DEBRIS ({len(mat_items)} line items)",
    )
    lbl.font = Font(name="Calibri", size=11, bold=True, color=NAVY_DARK)
    lbl.alignment = Alignment(horizontal="left", vertical="center", indent=1)
    tot_cell = ws_mat.cell(
        row=mat_total_row,
        column=9,
        value=f"=SUM(I{mat_start_row}:I{mat_end_row})" if mat_items else 0.0,
    )
    tot_cell.font = Font(name="Calibri", size=11, bold=True, color=NAVY_DARK)
    tot_cell.number_format = money_fmt
    tot_cell.alignment = Alignment(horizontal="right", vertical="center")
    ws_mat.cell(row=mat_total_row, column=10, value="Exact Lean 4 verified subtotal").font = Font(
        name="Calibri", size=9, italic=True, color=INK_MUTED
    )
    ws_mat.row_dimensions[mat_total_row].height = 24
    for c_idx in range(1, 12):
        cell = ws_mat.cell(row=mat_total_row, column=c_idx)
        cell.fill = PatternFill("solid", fgColor=BLUE_TINT)
        cell.border = _TOTAL_BORDER

    ws_mat.auto_filter.ref = f"A{mat_hdr_row}:K{mat_end_row}"
    _configure_sheet_print(
        ws_mat,
        freeze_cell=f"A{mat_start_row}",
        col_widths={1: 5, 2: 34, 3: 36, 4: 18, 5: 11, 6: 15, 7: 15, 8: 15, 9: 16, 10: 28, 11: 30},
    )

    # =========================================================================
    # SHEET 4: Trade Labor (build before Executive Summary for cross-sheet links)
    # =========================================================================
    r = _style_banner(
        ws_lab,
        1,
        7,
        f"BuilderCost Studio — Fully Itemized Burdened Trade Labor ({tier_key.upper()} Tier)",
        f"Property: {prop_name}  |  Labor Multiplier: {float(location.get('labor_multiplier') or 1.0):.2f}x  |  Display Currency: {ccy}",
    )
    r += 1
    lab_hdr_row = r
    r = _style_table_headers(
        ws_lab,
        r,
        [
            "#",
            "Construction Trade",
            "Hours",
            f"Base Rate / hr ({ccy})",
            f"Adj. Burdened Rate / hr ({ccy})",
            f"Line Total ({ccy})",
            "Source",
        ],
        right_cols={1, 3, 4, 5, 6},
    )
    lab_start_row = r
    for idx, lab in enumerate(lab_items, start=1):
        hrs = float(lab.get("hours") or 0.0)
        base_r = _to_display(lab.get("base_hourly_rate_usd"), fx_rate)
        adj_r = _to_display(lab.get("adjusted_hourly_rate_usd"), fx_rate)
        tot_l = _to_display(lab.get("adjusted_total_usd"), fx_rate)
        vals = [
            idx,
            _safe_text(lab.get("trade") or ""),
            hrs,
            base_r,
            adj_r,
            tot_l,
            _safe_text(lab.get("source_name") or lab.get("pricing_source") or ""),
        ]
        for c_idx, val in enumerate(vals, start=1):
            cell = ws_lab.cell(row=r, column=c_idx, value=val)
            cell.font = Font(name="Calibri", size=10, bold=(c_idx in (2, 6)), color=INK_DARK)
            cell.border = _CELL_BORDER
            if c_idx == 1:
                cell.alignment = Alignment(horizontal="right", vertical="top")
            elif c_idx == 3:
                cell.number_format = '#,##0.0" hrs"'
                cell.alignment = Alignment(horizontal="right", vertical="top")
            elif c_idx in (4, 5, 6):
                cell.number_format = money_fmt
                cell.alignment = Alignment(horizontal="right", vertical="top")
            else:
                cell.alignment = Alignment(horizontal="left", vertical="top", wrap_text=True)
        if idx % 2 == 0:
            for c_idx in range(1, 8):
                ws_lab.cell(row=r, column=c_idx).fill = PatternFill("solid", fgColor="F8FAFC")
        r += 1

    lab_end_row = max(lab_start_row, r - 1)
    lab_total_row = r
    ws_lab.merge_cells(start_row=lab_total_row, start_column=1, end_row=lab_total_row, end_column=2)
    lbl = ws_lab.cell(row=lab_total_row, column=1, value=f"TOTAL ITEMIZED TRADE LABOR ({len(lab_items)} trades)")
    lbl.font = Font(name="Calibri", size=11, bold=True, color=NAVY_DARK)
    lbl.alignment = Alignment(horizontal="left", vertical="center", indent=1)

    hrs_tot = ws_lab.cell(
        row=lab_total_row,
        column=3,
        value=f"=SUM(C{lab_start_row}:C{lab_end_row})" if lab_items else 0.0,
    )
    hrs_tot.font = Font(name="Calibri", size=11, bold=True, color=NAVY_DARK)
    hrs_tot.number_format = '#,##0.0" hrs"'
    hrs_tot.alignment = Alignment(horizontal="right", vertical="center")

    avg_rate = ws_lab.cell(
        row=lab_total_row,
        column=5,
        value=f"=IF(C{lab_total_row}>0,F{lab_total_row}/C{lab_total_row},0)",
    )
    avg_rate.font = Font(name="Calibri", size=10, bold=True, color=INK_MUTED)
    avg_rate.number_format = money_fmt
    avg_rate.alignment = Alignment(horizontal="right", vertical="center")

    lab_tot_cell = ws_lab.cell(
        row=lab_total_row,
        column=6,
        value=f"=SUM(F{lab_start_row}:F{lab_end_row})" if lab_items else 0.0,
    )
    lab_tot_cell.font = Font(name="Calibri", size=11, bold=True, color=NAVY_DARK)
    lab_tot_cell.number_format = money_fmt
    lab_tot_cell.alignment = Alignment(horizontal="right", vertical="center")
    ws_lab.cell(row=lab_total_row, column=7, value="Exact Lean 4 verified subtotal").font = Font(
        name="Calibri", size=9, italic=True, color=INK_MUTED
    )
    ws_lab.row_dimensions[lab_total_row].height = 24
    for c_idx in range(1, 8):
        cell = ws_lab.cell(row=lab_total_row, column=c_idx)
        cell.fill = PatternFill("solid", fgColor=BLUE_TINT)
        cell.border = _TOTAL_BORDER

    ws_lab.auto_filter.ref = f"A{lab_hdr_row}:G{lab_end_row}"
    _configure_sheet_print(
        ws_lab,
        freeze_cell=f"A{lab_start_row}",
        col_widths={1: 5, 2: 44, 3: 14, 4: 18, 5: 22, 6: 18, 7: 32},
    )

    # =========================================================================
    # SHEET 1: Executive Summary (with live cross-sheet formulas to Materials & Trade Labor)
    # =========================================================================
    r = _style_banner(
        ws_exec,
        1,
        7,
        "BuilderCost Studio — Certified Construction Cost Report (Multi-Page Excel Workbook)",
        f"Property: {prop_name}  |  Plan: {plan_name} (Sheet {diag.get('selected_page', 1)} of {diag.get('page_count', 1)})  |  Estimate ID: {estimate_id[:8]}",
    )
    r += 1

    # Lean 4 Certificate Status Banner
    cert_fill = PatternFill("solid", fgColor=GREEN_BG if cert.verified else RED_BG)
    cert_font = Font(name="Calibri", size=11, bold=True, color=GREEN_TXT if cert.verified else RED_TXT)
    ws_exec.merge_cells(start_row=r, start_column=1, end_row=r, end_column=7)
    cc = ws_exec.cell(
        row=r,
        column=1,
        value=(
            "✓ LEAN 4 FORMAL ACCURACY CERTIFICATE — VERIFIED ACCURATE"
            if cert.verified
            else "✕ LEAN 4 FORMAL VERIFICATION FAILED"
        ),
    )
    cc.font = cert_font
    cc.fill = cert_fill
    cc.alignment = Alignment(horizontal="left", vertical="center", indent=1)
    ws_exec.row_dimensions[r].height = 24
    for col in range(1, 8):
        ws_exec.cell(row=r, column=col).fill = cert_fill
        ws_exec.cell(row=r, column=col).border = _CELL_BORDER
    r += 1

    cert_pairs = [
        ("Certificate ID", cert.certificate_id, "Lean Version", cert.lean_version),
        ("Formal Theorem", cert.theorem_ref, "Verified UTC", cert.verified_at_utc),
        (
            "All 3 Tiers Proved",
            "YES (Low / Medium / High)" if cert.all_tiers_verified else "NO",
            "Tier Ordering Proved",
            "Low ≤ Medium ≤ High" if cert.tier_ordering_verified else "FAILED",
        ),
        ("Report SHA-256 Digest", cert.report_sha256, "Display Currency", f"{ccy} (1 USD = {fx_rate:.4f} {ccy})"),
    ]
    for k1, v1, k2, v2 in cert_pairs:
        ws_exec.cell(row=r, column=1, value=k1).font = Font(name="Calibri", size=10, bold=True, color=INK_MUTED)
        ws_exec.merge_cells(start_row=r, start_column=2, end_row=r, end_column=4)
        ws_exec.cell(row=r, column=2, value=_safe_text(v1)).font = Font(name="Consolas", size=9.5, color=INK_DARK)
        ws_exec.cell(row=r, column=5, value=k2).font = Font(name="Calibri", size=10, bold=True, color=INK_MUTED)
        ws_exec.merge_cells(start_row=r, start_column=6, end_row=r, end_column=7)
        ws_exec.cell(row=r, column=6, value=_safe_text(v2)).font = Font(name="Consolas", size=9.5, color=INK_DARK)
        for col in range(1, 8):
            ws_exec.cell(row=r, column=col).border = _CELL_BORDER
        r += 1

    r += 1
    r = _style_section_header(ws_exec, r, 7, "Building & Regional Parameters")
    sqft_cell_ref = f"B{r + 1}"
    exec_pmode = str(building_summary.get("project_mode") or "new_build").replace("_", " ").title()
    exec_pscope = str(building_summary.get("renovation_scope") or "").replace("_", " ").title()
    exec_mode_str = f"{exec_pmode} — {exec_pscope}" if exec_pscope else exec_pmode
    param_rows = [
        ("Building Type & Stories", f"{building_summary.get('building_type', 'Residential')} ({building_summary.get('stories', 1)} stories)", "Project Mode / Scope", exec_mode_str),
        ("Conditioned Area (sq ft)", sqft, "Regional Multipliers", f"Material {float(location.get('material_multiplier') or 1.0):.2f}x  |  Labor {float(location.get('labor_multiplier') or 1.0):.2f}x  |  Footprint: {float(building_summary.get('footprint_sqft') or 0.0):,.0f} sf"),
    ]
    for idx_p, (pk1, pv1, pk2, pv2) in enumerate(param_rows):
        ws_exec.cell(row=r, column=1, value=pk1).font = Font(name="Calibri", size=10, bold=True, color=INK_MUTED)
        ws_exec.merge_cells(start_row=r, start_column=2, end_row=r, end_column=4)
        c1 = ws_exec.cell(row=r, column=2, value=pv1 if isinstance(pv1, (int, float)) else _safe_text(pv1))
        c1.font = Font(name="Calibri", size=10, bold=(idx_p == 1), color=INK_DARK)
        if isinstance(pv1, (int, float)):
            c1.number_format = "#,##0"
            c1.alignment = Alignment(horizontal="left", vertical="center")
        ws_exec.cell(row=r, column=5, value=pk2).font = Font(name="Calibri", size=10, bold=True, color=INK_MUTED)
        ws_exec.merge_cells(start_row=r, start_column=6, end_row=r, end_column=7)
        c2 = ws_exec.cell(row=r, column=6, value=pv2 if isinstance(pv2, (int, float)) else _safe_text(pv2))
        c2.font = Font(name="Calibri", size=10, color=INK_DARK)
        if isinstance(pv2, (int, float)):
            c2.number_format = "#,##0"
        for col in range(1, 8):
            ws_exec.cell(row=r, column=col).border = _CELL_BORDER
        r += 1

    r += 1
    r = _style_section_header(ws_exec, r, 7, f"Executive Multi-Tier Cost Comparison (Low / Medium / High — {ccy})")
    r = _style_table_headers(
        ws_exec,
        r,
        [
            "Material Quality Tier",
            f"Materials ({ccy})",
            f"Labor ({ccy})",
            f"Overhead ({ccy})",
            f"Grand Total ({ccy})",
            f"Per Sq Ft ({ccy})",
            "Lean 4 Proof",
        ],
        right_cols={2, 3, 4, 5, 6},
    )
    for k in ("low", "medium", "high"):
        t_obj = tiers.get(k)
        if not t_obj:
            continue
        ref = tier_refs.get(k)
        is_sel = k == tier_key
        t_name = str(t_obj.get("label") or k.upper()) + (" (Selected)" if is_sel else "")
        ws_exec.cell(row=r, column=1, value=_safe_text(t_name))
        if ref:
            sh = ref["sheet"]
            ws_exec.cell(row=r, column=2, value=f"='{sh}'!J{ref['mat_total_row']}").number_format = money_fmt
            ws_exec.cell(row=r, column=3, value=f"='{sh}'!J{ref['lab_total_row']}").number_format = money_fmt
            ws_exec.cell(row=r, column=4, value=f"='{sh}'!J{ref['rec_ovh_row']}").number_format = money_fmt
        else:
            tot = t_obj.get("totals") or {}
            ws_exec.cell(row=r, column=2, value=_to_display(tot.get("material_adjusted_total_usd"), fx_rate)).number_format = money_fmt
            ws_exec.cell(row=r, column=3, value=_to_display(tot.get("labor_adjusted_total_usd"), fx_rate)).number_format = money_fmt
            ws_exec.cell(row=r, column=4, value=_to_display(tot.get("overhead_usd"), fx_rate)).number_format = money_fmt
        ws_exec.cell(row=r, column=5, value=f"=SUM(B{r}:D{r})").number_format = money_fmt
        ws_exec.cell(row=r, column=6, value=f"=IF({sqft_cell_ref}>0,E{r}/{sqft_cell_ref},0)").number_format = money_fmt
        lean_ok = bool((t_obj.get("lean_validation") or {}).get("valid"))
        ws_exec.cell(row=r, column=7, value="PASS (exit 0)" if lean_ok else "FAIL")
        for col in range(1, 8):
            cell = ws_exec.cell(row=r, column=col)
            cell.font = Font(name="Calibri", size=10, bold=(is_sel or col == 5), color=INK_DARK)
            cell.border = _CELL_BORDER
            if col in (2, 3, 4, 5, 6):
                cell.alignment = Alignment(horizontal="right", vertical="center")
            if is_sel:
                cell.fill = PatternFill("solid", fgColor=BLUE_TINT)
        r += 1

    # Final Certified Reconciliation Table (LIVE cross-sheet formulas referencing Sheet 3 & Sheet 4!)
    r += 1
    r = _style_section_header(
        ws_exec,
        r,
        7,
        f"Final Certified Cost Summary & Grand Total Reconciliation ({tier_label})",
    )
    r = _style_table_headers(
        ws_exec,
        r,
        ["Cost Category (Live Cross-Sheet Formula Rollup)", f"Amount ({ccy})", "Share of Total", "Source Sheet / Notes", "", "", ""],
        right_cols={2, 3},
    )
    ws_exec.merge_cells(start_row=r - 1, start_column=4, end_row=r - 1, end_column=7)

    rec_mat_row = r
    rec_lab_row = r + 1
    rec_sub_row = r + 2
    rec_ovh_row = r + 3
    rec_grand_row = r + 4

    ovh_display = _to_display(active_totals.get("overhead_usd"), fx_rate)
    if active_totals.get("overhead_bps") is not None:
        ovh_pct_val = round(float(active_totals.get("overhead_bps") or 0) / 100.0, 2)
    elif active_totals.get("overhead_percent") is not None:
        ovh_pct_val = float(active_totals.get("overhead_percent") or 0.0)
    else:
        direct_base = float(active_totals.get("material_adjusted_total_usd") or 0.0) + float(
            active_totals.get("labor_adjusted_total_usd") or 0.0
        )
        ovh_pct_val = round((float(active_totals.get("overhead_usd") or 0.0) / direct_base) * 100.0, 2) if direct_base > 0 else 0.0

    recon_spec = [
        (rec_mat_row, f"1. Total Itemized Materials, Systems, Permits & Debris ({len(mat_items)} items)", f"='Materials & Permits'!I{mat_total_row}", f"=IF(B{rec_grand_row}>0,B{rec_mat_row}/B{rec_grand_row},0)", "Linked to 'Materials & Permits' tab", False, False),
        (rec_lab_row, f"2. Total Itemized Trade Labor ({len(lab_items)} trades)", f"='Trade Labor'!F{lab_total_row}", f"=IF(B{rec_grand_row}>0,B{rec_lab_row}/B{rec_grand_row},0)", "Linked to 'Trade Labor' tab", False, False),
        (rec_sub_row, "Direct Construction Subtotal (Materials + Labor)", f"=SUM(B{rec_mat_row}:B{rec_lab_row})", f"=IF(B{rec_grand_row}>0,B{rec_sub_row}/B{rec_grand_row},0)", "Materials + Burdened Trade Labor", True, False),
        (rec_ovh_row, f"Overhead, Builder Fee & Contingency ({ovh_pct_val:.2f}%)", ovh_display, f"=IF(B{rec_grand_row}>0,B{rec_ovh_row}/B{rec_grand_row},0)", "Exact Lean 4 verified basis-point overhead", False, False),
        (rec_grand_row, f"CERTIFIED GRAND TOTAL — {tier_key.upper()} TIER ({ccy})", f"=B{rec_sub_row}+B{rec_ovh_row}", 1.0, f"=IF({sqft_cell_ref}>0,B{rec_grand_row}/{sqft_cell_ref},0)", False, True),
    ]
    for row_i, label_txt, amt_val, share_val, note_val, is_sub, is_grand in recon_spec:
        ws_exec.cell(row=row_i, column=1, value=_safe_text(label_txt))
        c_amt = ws_exec.cell(row=row_i, column=2, value=amt_val)
        c_amt.number_format = money_fmt
        c_amt.alignment = Alignment(horizontal="right", vertical="center")
        c_sh = ws_exec.cell(row=row_i, column=3, value=share_val)
        c_sh.number_format = "0.0%"
        c_sh.alignment = Alignment(horizontal="right", vertical="center")
        ws_exec.merge_cells(start_row=row_i, start_column=4, end_row=row_i, end_column=7)
        c_note = ws_exec.cell(row=row_i, column=4, value=note_val)
        if is_grand:
            c_note.number_format = f'{money_fmt}" / sq ft"'
            c_note.alignment = Alignment(horizontal="right", vertical="center")
        ws_exec.row_dimensions[row_i].height = 26 if is_grand else 20
        for col in range(1, 8):
            cell = ws_exec.cell(row=row_i, column=col)
            cell.border = _TOTAL_BORDER if (is_sub or is_grand) else _CELL_BORDER
            if is_grand:
                cell.fill = PatternFill("solid", fgColor=NAVY_DARK)
                cell.font = Font(name="Calibri", size=12, bold=True, color=WHITE)
            elif is_sub:
                cell.fill = PatternFill("solid", fgColor=SLATE_HDR)
                cell.font = Font(name="Calibri", size=10.5, bold=True, color=INK_DARK)
            else:
                cell.font = Font(name="Calibri", size=10, bold=(col in (1, 2)), color=INK_DARK)

    _configure_sheet_print(
        ws_exec,
        freeze_cell="A3",
        col_widths={1: 42, 2: 18, 3: 16, 4: 18, 5: 20, 6: 16, 7: 16},
    )

    # =========================================================================
    # SHEET 2: 5-Phase & Benchmark
    # =========================================================================
    b_year = bc.get("benchmark_year") or 2026
    b_region = bc.get("region_label") or prop_name
    r = _style_banner(
        ws_phase,
        1,
        5,
        f"{b_year} Regional Benchmark & 5-Phase Construction Cost Rollup",
        f"Region: {b_region}  |  Source: {bc.get('benchmark_source') or 'BuilderCost Regional Cost Benchmark'}  |  Display Currency: {ccy}",
    )
    r += 1
    if bc:
        r = _style_section_header(ws_phase, r, 5, "Regional Cost Benchmark Summary")
        b_meta = [
            ("Benchmark Year", str(b_year), "Regional Hard-Cost Band", f"{_to_display(bc.get('hard_cost_low_psf'), fx_rate):,.2f} – {_to_display(bc.get('hard_cost_high_psf'), fx_rate):,.2f} {ccy}/sq ft"),
            ("All-In Benchmark Low", _to_display(bc.get("benchmark_total_low_usd"), fx_rate), "All-In Benchmark High", _to_display(bc.get("benchmark_total_high_usd"), fx_rate)),
            ("Benchmark Status", str(bc.get("status") or "calibrated"), "Source Citation", str(bc.get("benchmark_source") or "")),
        ]
        for mk1, mv1, mk2, mv2 in b_meta:
            ws_phase.cell(row=r, column=1, value=mk1).font = Font(name="Calibri", size=10, bold=True, color=INK_MUTED)
            c1 = ws_phase.cell(row=r, column=2, value=mv1 if isinstance(mv1, (int, float)) else _safe_text(mv1))
            if isinstance(mv1, (int, float)):
                c1.number_format = money_fmt
            ws_phase.cell(row=r, column=3, value=mk2).font = Font(name="Calibri", size=10, bold=True, color=INK_MUTED)
            ws_phase.merge_cells(start_row=r, start_column=4, end_row=r, end_column=5)
            c2 = ws_phase.cell(row=r, column=4, value=mv2 if isinstance(mv2, (int, float)) else _safe_text(mv2))
            if isinstance(mv2, (int, float)):
                c2.number_format = money_fmt
            for col in range(1, 6):
                ws_phase.cell(row=r, column=col).border = _CELL_BORDER
            r += 1
        r += 1

    r = _style_section_header(ws_phase, r, 5, "5-Phase All-In Construction Cost Breakdown (Low / Medium / High)")
    r = _style_table_headers(
        ws_phase,
        r,
        [
            "Construction Phase (Fully Itemized in LOW / MEDIUM / HIGH Estimate Tabs)",
            f"Low Tier ({ccy})",
            f"Medium Tier ({ccy})",
            f"High Tier ({ccy})",
            "Share of Medium Total",
        ],
        right_cols={2, 3, 4, 5},
    )
    phase_items: list[dict[str, Any]] = bc.get("five_phase_breakdown") or []
    ph_start = r
    for idx_ph, ph in enumerate(phase_items):
        ws_phase.cell(row=r, column=1, value=_safe_text(ph.get("phase") or "")).font = Font(
            name="Calibri", size=10, bold=True, color=INK_DARK
        )
        ws_phase.cell(row=r, column=2, value=_to_display(ph.get("low_usd"), fx_rate)).number_format = money_fmt
        c_med = ws_phase.cell(row=r, column=3, value=_to_display(ph.get("medium_usd"), fx_rate))
        c_med.number_format = money_fmt
        c_med.font = Font(name="Calibri", size=10, bold=True, color=INK_DARK)
        ws_phase.cell(row=r, column=4, value=_to_display(ph.get("high_usd"), fx_rate)).number_format = money_fmt
        c_sh = ws_phase.cell(row=r, column=5, value=float(ph.get("share_of_total_pct") or 0.0) / 100.0)
        c_sh.number_format = "0.0%"
        for col in range(1, 6):
            cell = ws_phase.cell(row=r, column=col)
            cell.border = _CELL_BORDER
            if col >= 2:
                cell.alignment = Alignment(horizontal="right", vertical="center")
            if idx_ph % 2 == 1:
                cell.fill = PatternFill("solid", fgColor="F8FAFC")
        r += 1

    ph_end = max(ph_start, r - 1)
    ph_tot_row = r
    ws_phase.cell(row=ph_tot_row, column=1, value=f"TOTAL ALL-IN PROJECT ESTIMATE (ALL {len(phase_items)} PHASES)").font = Font(
        name="Calibri", size=11, bold=True, color=NAVY_DARK
    )
    for col_i, col_let in ((2, "B"), (3, "C"), (4, "D")):
        c = ws_phase.cell(
            row=ph_tot_row,
            column=col_i,
            value=f"=SUM({col_let}{ph_start}:{col_let}{ph_end})" if phase_items else 0.0,
        )
        c.number_format = money_fmt
        c.font = Font(name="Calibri", size=11, bold=True, color=NAVY_DARK)
        c.alignment = Alignment(horizontal="right", vertical="center")
    c_sh_tot = ws_phase.cell(
        row=ph_tot_row,
        column=5,
        value=f"=SUM(E{ph_start}:E{ph_end})" if phase_items else 0.0,
    )
    c_sh_tot.number_format = "0.0%"
    c_sh_tot.font = Font(name="Calibri", size=11, bold=True, color=NAVY_DARK)
    c_sh_tot.alignment = Alignment(horizontal="right", vertical="center")
    ws_phase.row_dimensions[ph_tot_row].height = 24
    for col in range(1, 6):
        cell = ws_phase.cell(row=ph_tot_row, column=col)
        cell.fill = PatternFill("solid", fgColor=BLUE_TINT)
        cell.border = _TOTAL_BORDER

    _configure_sheet_print(
        ws_phase,
        freeze_cell=f"A{ph_start}",
        col_widths={1: 48, 2: 20, 3: 20, 4: 20, 5: 20},
    )

    # =========================================================================
    # SHEET 5: Room Code Schedule + Embedded Annotated Floor Plan
    # =========================================================================
    rooms: list[dict[str, Any]] = diag.get("room_schedule") or []
    r = _style_banner(
        ws_rooms,
        1,
        6,
        "BuilderCost Studio — Architectural Room Code Schedule (RM-1xx / RM-2xx)",
        f"Property: {prop_name}  |  Plan: {plan_name} (Sheet {diag.get('selected_page', 1)} of {diag.get('page_count', 1)})",
    )
    r += 1
    r = _style_table_headers(
        ws_rooms,
        r,
        ["Room Code", "Room / Space Name", "Floor Level", "Architectural Zone", "Est. Area (sq ft)", "Share of Scheduled Area"],
        right_cols={3, 5, 6},
    )
    rm_start = r
    rm_tot_row = rm_start + max(1, len(rooms)) if rooms else rm_start
    for idx_rm, rm in enumerate(rooms):
        ws_rooms.cell(row=r, column=1, value=_safe_text(rm.get("code") or f"RM-{101 + idx_rm}")).font = Font(
            name="Consolas", size=10, bold=True, color=NAVY_DARK
        )
        ws_rooms.cell(row=r, column=2, value=_safe_text(rm.get("name") or ""))
        ws_rooms.cell(row=r, column=3, value=int(rm.get("floor_level") or 1)).alignment = Alignment(horizontal="right")
        ws_rooms.cell(row=r, column=4, value=_safe_text(rm.get("zone_type") or "living"))
        c_area = ws_rooms.cell(row=r, column=5, value=float(rm.get("approx_sqft") or 0.0))
        c_area.number_format = "#,##0"
        c_area.alignment = Alignment(horizontal="right")
        c_pct = ws_rooms.cell(row=r, column=6, value=f"=IF($E${rm_tot_row}>0,E{r}/$E${rm_tot_row},0)")
        c_pct.number_format = "0.0%"
        c_pct.alignment = Alignment(horizontal="right")
        for col in range(1, 7):
            cell = ws_rooms.cell(row=r, column=col)
            cell.border = _CELL_BORDER
            if idx_rm % 2 == 1:
                cell.fill = PatternFill("solid", fgColor="F8FAFC")
        r += 1

    if rooms:
        rm_end = r - 1
        ws_rooms.merge_cells(start_row=rm_tot_row, start_column=1, end_row=rm_tot_row, end_column=4)
        ws_rooms.cell(row=rm_tot_row, column=1, value=f"TOTAL SCHEDULED ROOMS ({len(rooms)} coded spaces)").font = Font(
            name="Calibri", size=11, bold=True, color=NAVY_DARK
        )
        c_rm_sum = ws_rooms.cell(row=rm_tot_row, column=5, value=f"=SUM(E{rm_start}:E{rm_end})")
        c_rm_sum.number_format = '#,##0" sq ft"'
        c_rm_sum.font = Font(name="Calibri", size=11, bold=True, color=NAVY_DARK)
        c_rm_sum.alignment = Alignment(horizontal="right", vertical="center")
        c_rm_pct = ws_rooms.cell(row=rm_tot_row, column=6, value=f"=SUM(F{rm_start}:F{rm_end})")
        c_rm_pct.number_format = "0.0%"
        c_rm_pct.font = Font(name="Calibri", size=11, bold=True, color=NAVY_DARK)
        c_rm_pct.alignment = Alignment(horizontal="right", vertical="center")
        ws_rooms.row_dimensions[rm_tot_row].height = 24
        for col in range(1, 7):
            ws_rooms.cell(row=rm_tot_row, column=col).fill = PatternFill("solid", fgColor=BLUE_TINT)
            ws_rooms.cell(row=rm_tot_row, column=col).border = _TOTAL_BORDER
        r = rm_tot_row + 2
    else:
        ws_rooms.merge_cells(start_row=r, start_column=1, end_row=r, end_column=6)
        ws_rooms.cell(row=r, column=1, value="No individual room schedule entries detected on this plan.").font = Font(
            name="Calibri", size=10, italic=True, color=INK_MUTED
        )
        r += 2

    # Embed room-coded architectural floor plan image when present
    plan_img = _decode_data_url_image(
        str(diag.get("annotated_preview_data_url") or diag.get("preview_data_url") or ""),
        max_width=760,
    )
    if plan_img is not None:
        r = _style_section_header(ws_rooms, r, 6, "Room-Coded Architectural Floor Plan")
        ws_rooms.add_image(plan_img, f"A{r}")

    _configure_sheet_print(
        ws_rooms,
        freeze_cell=f"A{rm_start}",
        col_widths={1: 14, 2: 34, 3: 14, 4: 20, 5: 18, 6: 22},
    )

    # =========================================================================
    # SHEET 6: Lean 4 & Audit Trail
    # =========================================================================
    r = _style_banner(
        ws_audit,
        1,
        8,
        "BuilderCost Studio — Lean 4 Formal Proof Ledger & Continuous RL Audit Trail",
        f"Certificate: {cert.certificate_id}  |  Theorem: {cert.theorem_ref}  |  SHA-256: {cert.report_sha256}",
    )
    r += 1
    r = _style_section_header(ws_audit, r, 8, "Lean 4 Exact Integer-Cent Formal Verification Proofs (All 3 Tiers)")
    r = _style_table_headers(
        ws_audit,
        r,
        [
            "Tier",
            "Lean Valid",
            "Exit Code",
            "Material Cents",
            "Labor Cents",
            "Overhead Cents",
            "Grand Total Cents",
            "Grand Total (USD Base)",
        ],
        right_cols={3, 4, 5, 6, 7, 8},
    )
    for k in ("low", "medium", "high"):
        t_obj = tiers.get(k)
        if not t_obj:
            continue
        tot = t_obj.get("totals") or {}
        lv = t_obj.get("lean_validation") or {}
        ws_audit.cell(row=r, column=1, value=k.upper()).font = Font(name="Calibri", size=10, bold=True)
        ws_audit.cell(row=r, column=2, value="PASS" if lv.get("valid") else "FAIL").font = Font(
            name="Calibri", size=10, bold=True, color=GREEN_TXT if lv.get("valid") else RED_TXT
        )
        ws_audit.cell(row=r, column=3, value=int(lv.get("exit_code") or 0)).alignment = Alignment(horizontal="right")
        for col_i, key_c in (
            (4, "material_adjusted_total_cents"),
            (5, "labor_adjusted_total_cents"),
            (6, "overhead_cents"),
            (7, "grand_total_cents"),
        ):
            c = ws_audit.cell(row=r, column=col_i, value=int(tot.get(key_c) or 0))
            c.number_format = "#,##0"
            c.alignment = Alignment(horizontal="right")
        c_usd = ws_audit.cell(row=r, column=8, value=float(tot.get("grand_total_usd") or 0.0))
        c_usd.number_format = usd_fmt
        c_usd.alignment = Alignment(horizontal="right")
        for col in range(1, 9):
            ws_audit.cell(row=r, column=col).border = _CELL_BORDER
        r += 1

    if rl_learning:
        r += 1
        r = _style_section_header(ws_audit, r, 8, "Continuous Reinforcement Learning (RLVR + UCB1 + TD(0)) Telemetry")
        rl_rows = [
            ("Selected Policy Arm", rl_learning.get("policy_arm_label") or rl_learning.get("policy_arm") or ""),
            ("Context Key", rl_learning.get("context_key") or ""),
            ("Total Recorded Episodes", rl_learning.get("total_episodes") or 0),
            ("Total RLVR Reward", rl_learning.get("total_reward") or 0.0),
            ("TD(0) Pricing Updates Applied", rl_learning.get("pricing_updates_applied") or 0),
            ("Experience Replay Lessons Applied", "; ".join(rl_learning.get("lessons_applied") or []) or "None"),
        ]
        for rk, rv in rl_rows:
            ws_audit.cell(row=r, column=1, value=rk).font = Font(name="Calibri", size=10, bold=True, color=INK_MUTED)
            ws_audit.merge_cells(start_row=r, start_column=2, end_row=r, end_column=8)
            ws_audit.cell(row=r, column=2, value=rv if isinstance(rv, (int, float)) else _safe_text(rv))
            for col in range(1, 9):
                ws_audit.cell(row=r, column=col).border = _CELL_BORDER
            r += 1

    _configure_sheet_print(
        ws_audit,
        freeze_cell="A4",
        col_widths={1: 24, 2: 14, 3: 12, 4: 18, 5: 18, 6: 18, 7: 20, 8: 22},
    )

    out = io.BytesIO()
    wb.save(out)
    return out.getvalue()
