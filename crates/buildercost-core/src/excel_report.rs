//! Multi-sheet Lean 4 Certified Microsoft Excel (`.xlsx`) report generator.
//! Generates the exact 9-sheet executive workbook via `rust_xlsxwriter` with live Excel formulas
//! (`=SUM`, `ROUND`, cross-sheet reconciliation), currency number formatting, frozen headers,
//! landscape Letter fit-to-1-page-wide setup (no autofilter), embedded room-coded floor-plan PNG,
//! and CWE-1236 formula-injection protection on all untrusted text fields.
//! Mirrors `backend/app/excel_report.py` line-by-line.

use std::collections::HashSet;
use std::io::Cursor;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use image::ImageReader;
use image::imageops::FilterType;
use regex::Regex;
use rust_xlsxwriter::{
    Color, Format, FormatAlign, FormatBorder, Formula, Image as XlImage, Workbook, Worksheet,
};
use serde_json::{Value, json};

use crate::diagram_loader::encode_png;
use crate::estimator::round_dp;
use crate::schemas::{
    ExcelReportRequest, ReportCertificate, existing_structure_label, normalize_existing_structures,
};

const FORMULA_PREFIXES: &[char] = &['=', '+', '-', '@', '\t', '\r'];

// Consistent executive palette matching BuilderCost Studio UI
const NAVY_DARK: u32 = 0x1E3A8A;
const NAVY_MID: u32 = 0x1D4ED8;
const SLATE_HDR: u32 = 0xF1F5F9;
const BLUE_TINT: u32 = 0xEFF6FF;
const GREEN_BG: u32 = 0xECFDF5;
const GREEN_TXT: u32 = 0x047857;
const RED_BG: u32 = 0xFEF2F2;
const RED_TXT: u32 = 0xB91C1C;
const BORDER_HEX: u32 = 0xCBD5E1;
const WHITE_HEX: u32 = 0xFFFFFF;
const INK_DARK: u32 = 0x0F172A;
const INK_MUTED: u32 = 0x475569;
const ZEBRA_BG: u32 = 0xF8FAFC;

const PHASE_TAB_HEX: u32 = 0x334155;
const MAT_TAB_HEX: u32 = 0x0F766E;
const LAB_TAB_HEX: u32 = 0xB45309;
const ROOMS_TAB_HEX: u32 = 0x4338CA;

pub const EXPECTED_SHEET_NAMES: [&str; 9] = [
    "Executive Summary",
    "LOW Estimate",
    "MEDIUM Estimate",
    "HIGH Estimate",
    "5-Phase & Benchmark",
    "Materials & Permits",
    "Trade Labor",
    "Room Code Schedule",
    "Lean 4 & Audit Trail",
];

fn currency_symbol(code: &str) -> String {
    match code.to_uppercase().as_str() {
        "USD" => "$".into(),
        "CAD" => "CA$".into(),
        "AUD" => "A$".into(),
        "NZD" => "NZ$".into(),
        "SGD" => "S$".into(),
        "HKD" => "HK$".into(),
        "GBP" => "£".into(),
        "EUR" => "€".into(),
        "NGN" => "₦".into(),
        "GHS" => "GH₵".into(),
        "KES" => "KSh ".into(),
        "ZAR" => "R ".into(),
        "INR" => "₹".into(),
        "JPY" => "¥".into(),
        "CNY" => "¥".into(),
        "KRW" => "₩".into(),
        "AED" => "AED ".into(),
        "SAR" => "SAR ".into(),
        "MXN" => "MX$".into(),
        "BRL" => "R$".into(),
        "CHF" => "CHF ".into(),
        "PHP" => "₱".into(),
        other => format!("{other} "),
    }
}

/// Neutralize untrusted text that could be interpreted as an Excel formula (CWE-1236).
pub fn safe_text(val: &str) -> String {
    if let Some(first) = val.chars().next() {
        if FORMULA_PREFIXES.contains(&first) {
            return format!("'{val}");
        }
    }
    if let Some(trimmed_first) = val.trim_start_matches(char::is_whitespace).chars().next() {
        if matches!(trimmed_first, '=' | '+' | '-' | '@') {
            return format!("'{val}");
        }
    }
    val.to_string()
}

pub fn currency_format(currency_code: &str) -> String {
    let code = if currency_code.is_empty() {
        "USD".to_string()
    } else {
        currency_code.to_uppercase()
    };
    let sym = currency_symbol(&code).replace('"', "");
    if matches!(code.as_str(), "JPY" | "KRW") {
        format!("\"{sym}\"#,##0")
    } else {
        format!("\"{sym}\"#,##0.00")
    }
}

fn excel_float_round_2(val: f64) -> f64 {
    if val >= 0.0 {
        (val * 100.0 + 1e-12).round() / 100.0
    } else {
        -((-val * 100.0 + 1e-12).round() / 100.0)
    }
}

/// Exact formula parity with `excel_report.py:106-122`.
pub fn adj_unit_excel_formula(
    row_1based: u32,
    base_usd: f64,
    mult: f64,
    mult_bps: i64,
    adj_usd: f64,
    fx_rate_ref: &str,
) -> String {
    let expected_cents = ((base_usd * 100.0).round() as i64 * mult_bps + 5000) / 10000;
    if ((expected_cents as f64) / 100.0 - adj_usd).abs() >= 0.005 {
        return format!("=ROUND({adj_usd:.2}*{fx_rate_ref},2)");
    }
    if (excel_float_round_2(base_usd * mult) - adj_usd).abs() < 0.005 {
        return format!("=ROUND(ROUND(G{row_1based}*H{row_1based},2)*{fx_rate_ref},2)");
    }
    format!(
        "=ROUND(INT((ROUND(G{row_1based}*100,0)*ROUND(H{row_1based}*10000,0)+5000)/10000)/100*{fx_rate_ref},2)"
    )
}

fn to_display(usd_amount: f64, fx_rate: f64) -> f64 {
    round_dp(usd_amount * fx_rate, 2)
}

fn format_int_commas(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 {
        out.push('-');
    }
    out.chars().rev().collect()
}

fn format_money_2(v: f64) -> String {
    let cents = (v * 100.0).round() as i64;
    let whole = cents / 100;
    let frac = (cents % 100).abs();
    format!("{}.{:02}", format_int_commas(whole), frac)
}

// 1-based to 0-based coordinate helpers
#[inline]
fn r0(row_1based: u32) -> u32 {
    row_1based.saturating_sub(1)
}
#[inline]
fn c0(col_1based: u16) -> u16 {
    col_1based.saturating_sub(1)
}

fn cell_border_fmt() -> Format {
    Format::new()
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_HEX))
}

fn total_border_fmt() -> Format {
    Format::new()
        .set_border_left(FormatBorder::Thin)
        .set_border_right(FormatBorder::Thin)
        .set_border_left_color(Color::RGB(BORDER_HEX))
        .set_border_right_color(Color::RGB(BORDER_HEX))
        .set_border_top(FormatBorder::Medium)
        .set_border_bottom(FormatBorder::Medium)
        .set_border_top_color(Color::RGB(NAVY_DARK))
        .set_border_bottom_color(Color::RGB(NAVY_DARK))
}

fn style_banner(
    ws: &mut Worksheet,
    row: u32,
    max_col: u16,
    title: &str,
    subtitle: &str,
) -> anyhow::Result<u32> {
    let title_fmt = Format::new()
        .set_font_name("Calibri")
        .set_font_size(14)
        .set_bold()
        .set_font_color(Color::RGB(WHITE_HEX))
        .set_background_color(Color::RGB(NAVY_DARK))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
        .set_indent(1);
    ws.merge_range(r0(row), 0, r0(row), c0(max_col), &safe_text(title), &title_fmt)?;
    ws.set_row_height(r0(row), 28)?;

    let mut next_row = row + 1;
    if !subtitle.is_empty() {
        let sub_fmt = Format::new()
            .set_font_name("Calibri")
            .set_font_size(10)
            .set_italic()
            .set_font_color(Color::RGB(INK_MUTED))
            .set_background_color(Color::RGB(SLATE_HDR))
            .set_align(FormatAlign::Left)
            .set_align(FormatAlign::VerticalCenter)
            .set_indent(1);
        ws.merge_range(
            r0(next_row),
            0,
            r0(next_row),
            c0(max_col),
            &safe_text(subtitle),
            &sub_fmt,
        )?;
        ws.set_row_height(r0(next_row), 20)?;
        next_row += 1;
    }
    Ok(next_row)
}

fn style_section_header(
    ws: &mut Worksheet,
    row: u32,
    max_col: u16,
    text: &str,
) -> anyhow::Result<u32> {
    let fmt = Format::new()
        .set_font_name("Calibri")
        .set_font_size(11)
        .set_bold()
        .set_font_color(Color::RGB(NAVY_DARK))
        .set_background_color(Color::RGB(BLUE_TINT))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
        .set_indent(1)
        .set_border_bottom(FormatBorder::Medium)
        .set_border_bottom_color(Color::RGB(NAVY_DARK));
    ws.merge_range(r0(row), 0, r0(row), c0(max_col), &safe_text(text), &fmt)?;
    ws.set_row_height(r0(row), 22)?;
    Ok(row + 1)
}

fn style_table_headers(
    ws: &mut Worksheet,
    row: u32,
    headers: &[String],
    right_cols: &HashSet<u16>,
) -> anyhow::Result<u32> {
    ws.set_row_height(r0(row), 22)?;
    for (idx0, label) in headers.iter().enumerate() {
        let col_1based = (idx0 + 1) as u16;
        let align = if right_cols.contains(&col_1based) {
            FormatAlign::Right
        } else {
            FormatAlign::Left
        };
        let fmt = Format::new()
            .set_font_name("Calibri")
            .set_font_size(10)
            .set_bold()
            .set_font_color(Color::RGB(WHITE_HEX))
            .set_background_color(Color::RGB(NAVY_MID))
            .set_align(align)
            .set_align(FormatAlign::VerticalCenter)
            .set_text_wrap()
            .set_border(FormatBorder::Thin)
            .set_border_color(Color::RGB(BORDER_HEX));
        ws.write_string_with_format(r0(row), c0(col_1based), safe_text(label), &fmt)?;
    }
    Ok(row + 1)
}

fn configure_sheet_print(
    ws: &mut Worksheet,
    freeze_row_1based: u32,
    col_widths: &[(u16, f64)],
) -> anyhow::Result<()> {
    ws.set_screen_gridlines(true);
    ws.set_freeze_panes(r0(freeze_row_1based), 0)?;
    ws.set_landscape();
    ws.set_paper_size(1); // US Letter
    ws.set_print_fit_to_pages(1, 0);
    for &(col_1based, width) in col_widths {
        ws.set_column_width(c0(col_1based), width)?;
    }
    Ok(())
}

fn decode_data_url_image(data_url: &str, max_width: u32) -> Option<XlImage> {
    if data_url.trim().is_empty() {
        return None;
    }
    static DATA_URL_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = DATA_URL_RE
        .get_or_init(|| Regex::new(r"(?s)^data:image/[a-zA-Z0-9.+-]+;base64,(.+)$").unwrap());
    let caps = re.captures(data_url.trim())?;
    let raw = BASE64_STD.decode(caps[1].trim()).ok()?;
    let dyn_img = ImageReader::new(Cursor::new(&raw))
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let mut rgb = crate::diagram_loader::resize_max_edge(&dyn_img.to_rgb8(), 10_000);
    if rgb.width() > max_width {
        let ratio = (max_width as f64) / (rgb.width() as f64);
        let new_h = ((rgb.height() as f64) * ratio).round().max(1.0) as u32;
        rgb = image::imageops::resize(&rgb, max_width, new_h, FilterType::Lanczos3);
    }
    let png_bytes = encode_png(&rgb).ok()?;
    let xl_img = XlImage::new_from_buffer(&png_bytes)
        .ok()?
        .set_width(rgb.width())
        .set_height(rgb.height());
    Some(xl_img)
}

fn tier_sheet_name(tier_key: &str) -> &'static str {
    match tier_key {
        "low" => "LOW Estimate",
        "medium" => "MEDIUM Estimate",
        "high" => "HIGH Estimate",
        _ => "MEDIUM Estimate",
    }
}

fn tier_tab_color(tier_key: &str) -> u32 {
    match tier_key {
        "low" => 0x059669,
        "medium" => 0x1D4ED8,
        "high" => 0x7C3AED,
        _ => NAVY_MID,
    }
}

fn tier_methodology_note(tier_key: &str) -> &'static str {
    match tier_key {
        "low" => "Economy / builder-grade material unit pricing; finish-trade labor scaled 0.94x; exact regional bps multipliers + overhead applied.",
        "high" => "Premium / custom architectural material unit pricing; finish-trade labor scaled 1.12x, MEP & roofing scaled 1.05x; exact regional bps multipliers.",
        _ => "Standard retail mid-range baseline (Home Depot / Lowe's / regional benchmarks); 1.00x base labor hours; exact regional bps multipliers.",
    }
}

fn format_material_source_basis(m: &Value) -> String {
    let src_name = m
        .get("source_name")
        .or_else(|| m.get("pricing_source"))
        .and_then(|v| v.as_str())
        .unwrap_or("Regional Baseline")
        .trim();
    let mut parts = vec![src_name.to_string()];
    if let Some(top_q) = m
        .get("retailer_quotes")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
    {
        let q_ret = top_q
            .get("retailer")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let q_price = top_q
            .get("unit_price_usd")
            .or_else(|| top_q.get("price_usd"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        if !q_ret.is_empty() && q_price > 0.0 {
            parts.push(format!("Quote: {q_ret} ${}", format_money_2(q_price)));
        }
    }
    let fb = m
        .get("fallback_reason")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if !fb.is_empty() && !src_name.to_lowercase().contains(&fb.to_lowercase()) {
        parts.push(fb.to_string());
    }
    parts
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn labor_tier_basis_note(trade: &str, tier_key: &str) -> &'static str {
    if tier_key == "medium" {
        return "1.00x standard hrs";
    }
    let low = trade.to_lowercase();
    let is_finish = ["drywall", "paint", "finish", "trim", "interior", "floor", "tile"]
        .iter()
        .any(|k| low.contains(k));
    let is_mep_or_roof = [
        "electrical",
        "plumbing",
        "hvac",
        "mechanical",
        "roof",
        "siding",
        "exterior",
    ]
    .iter()
    .any(|k| low.contains(k));

    if tier_key == "low" {
        if is_finish {
            "0.94x economy finish hrs"
        } else {
            "1.00x base hrs"
        }
    } else if is_finish {
        "1.12x custom finish hrs"
    } else if is_mep_or_roof {
        "1.05x upgraded MEP/roof hrs"
    } else {
        "1.00x base hrs"
    }
}

struct TierSheetRef {
    sheet_name: String,
    mat_total_row: u32,
    lab_total_row: u32,
    rec_ovh_row: u32,
}

#[allow(clippy::too_many_arguments)]
fn populate_tier_itemized_sheet(
    ws: &mut Worksheet,
    tier_key: &str,
    tier_data: &Value,
    building_summary: &Value,
    location: &Value,
    prop_name: &str,
    plan_name: &str,
    ccy: &str,
    fx_rate: f64,
    money_fmt: &str,
    usd_fmt: &str,
) -> anyhow::Result<TierSheetRef> {
    ws.set_name(tier_sheet_name(tier_key))?;
    ws.set_tab_color(Color::RGB(tier_tab_color(tier_key)));

    let totals = tier_data.get("totals").cloned().unwrap_or_else(|| json!({}));
    let mat_items = tier_data
        .get("materials")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let lab_items = tier_data
        .get("labor")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let lv = tier_data
        .get("lean_validation")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let tier_label = tier_data
        .get("label")
        .and_then(|v| v.as_str())
        .unwrap_or(&tier_key.to_uppercase())
        .to_string();

    let mat_bps = location
        .get("material_multiplier_bps")
        .and_then(|v| v.as_i64())
        .unwrap_or_else(|| {
            ((location
                .get("material_multiplier")
                .and_then(|v| v.as_f64())
                .unwrap_or(1.0))
                * 10000.0)
                .round() as i64
        });
    let lab_bps = location
        .get("labor_multiplier_bps")
        .and_then(|v| v.as_i64())
        .unwrap_or_else(|| {
            ((location
                .get("labor_multiplier")
                .and_then(|v| v.as_f64())
                .unwrap_or(1.0))
                * 10000.0)
                .round() as i64
        });
    let mat_mult = (mat_bps as f64) / 10000.0;
    let lab_mult = (lab_bps as f64) / 10000.0;

    let (ovh_bps, ovh_rate) = if let Some(b) = totals.get("overhead_bps").and_then(|v| v.as_i64()) {
        (b, (b as f64) / 10000.0)
    } else if let Some(p) = totals.get("overhead_percent").and_then(|v| v.as_f64()) {
        let rate = p / 100.0;
        ((rate * 10000.0).round() as i64, rate)
    } else {
        let direct_base = totals
            .get("material_adjusted_total_usd")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            + totals
                .get("labor_adjusted_total_usd")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
        let ovh = totals
            .get("overhead_usd")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let rate = if direct_base > 0.0 {
            ovh / direct_base
        } else {
            0.0
        };
        ((rate * 10000.0).round() as i64, rate)
    };
    let ovh_pct = ovh_rate * 100.0;

    let sqft = building_summary
        .get("conditioned_sqft")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let footprint = building_summary
        .get("footprint_sqft")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let lean_valid = lv.get("valid").and_then(|v| v.as_bool()).unwrap_or(false);
    let grand_cents = totals
        .get("grand_total_cents")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let grand_usd = totals
        .get("grand_total_usd")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let mat_cents = totals
        .get("material_adjusted_total_cents")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let mat_usd = totals
        .get("material_adjusted_total_usd")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let lab_cents = totals
        .get("labor_adjusted_total_cents")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let lab_usd = totals
        .get("labor_adjusted_total_usd")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);

    let mut r = style_banner(
        ws,
        1,
        12,
        &format!(
            "BuilderCost Studio — Fully Itemized {} Estimate ({tier_label})",
            tier_key.to_uppercase()
        ),
        &format!(
            "Property: {prop_name}  |  Plan: {plan_name}  |  Display Currency: {ccy} (1 USD = {fx_rate:.4} {ccy})  |  Lean 4: {}",
            if lean_valid { "PASS" } else { "FAIL" }
        ),
    )?;
    r += 1;

    r = style_section_header(
        ws,
        r,
        12,
        "1. Numbers, Multipliers & Formula Inputs Used to Arrive at This Estimate",
    )?;
    let param_row_1 = r;
    let param_row_2 = r + 1;
    let mat_mult_ref = format!("$B${param_row_1}");
    let lab_mult_ref = format!("$E${param_row_1}");
    let ovh_rate_ref = format!("$H${param_row_1}");
    let fx_rate_ref = format!("$K${param_row_1}");
    let sqft_ref = format!("$B${param_row_2}");

    ws.set_row_height(r0(param_row_1), 22)?;
    let lbl_left_fmt = Format::new()
        .set_font_name("Calibri")
        .set_font_size(10)
        .set_bold()
        .set_font_color(Color::RGB(INK_MUTED))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_HEX));
    let val_left_fmt = Format::new()
        .set_font_name("Calibri")
        .set_font_size(10)
        .set_font_color(Color::RGB(NAVY_DARK))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_HEX));

    let write_param_num = |ws: &mut Worksheet, col: u16, v: f64, num_fmt: &str| -> anyhow::Result<()> {
        let fmt = Format::new()
            .set_font_name("Calibri")
            .set_font_size(10)
            .set_bold()
            .set_font_color(Color::RGB(NAVY_DARK))
            .set_background_color(Color::RGB(BLUE_TINT))
            .set_num_format(num_fmt)
            .set_align(FormatAlign::Right)
            .set_align(FormatAlign::VerticalCenter)
            .set_border(FormatBorder::Thin)
            .set_border_color(Color::RGB(BORDER_HEX));
        ws.write_number_with_format(r0(param_row_1), c0(col), v, &fmt)?;
        Ok(())
    };

    ws.write_string_with_format(r0(param_row_1), c0(1), "Material Regional Mult.", &lbl_left_fmt)?;
    write_param_num(ws, 2, mat_mult, "0.0000\"x\"")?;
    ws.write_string_with_format(
        r0(param_row_1),
        c0(3),
        format!("{} bps", format_int_commas(mat_bps)),
        &val_left_fmt,
    )?;
    ws.write_string_with_format(r0(param_row_1), c0(4), "Labor Regional Mult.", &lbl_left_fmt)?;
    write_param_num(ws, 5, lab_mult, "0.0000\"x\"")?;
    ws.write_string_with_format(
        r0(param_row_1),
        c0(6),
        format!("{} bps", format_int_commas(lab_bps)),
        &val_left_fmt,
    )?;
    ws.write_string_with_format(r0(param_row_1), c0(7), "Overhead & Contingency", &lbl_left_fmt)?;
    write_param_num(ws, 8, ovh_rate, "0.00%")?;
    ws.write_string_with_format(
        r0(param_row_1),
        c0(9),
        format!("{} bps", format_int_commas(ovh_bps)),
        &val_left_fmt,
    )?;
    ws.write_string_with_format(
        r0(param_row_1),
        c0(10),
        format!("FX Rate (USD -> {ccy})"),
        &lbl_left_fmt,
    )?;
    write_param_num(ws, 11, fx_rate, "0.0000")?;
    ws.write_string_with_format(r0(param_row_1), c0(12), format!("Display: {ccy}"), &val_left_fmt)?;

    ws.set_row_height(r0(param_row_2), 24)?;
    ws.write_string_with_format(r0(param_row_2), c0(1), "Conditioned Area (sq ft)", &lbl_left_fmt)?;
    let sqft_fmt = Format::new()
        .set_font_name("Calibri")
        .set_font_size(10)
        .set_bold()
        .set_font_color(Color::RGB(NAVY_DARK))
        .set_background_color(Color::RGB(BLUE_TINT))
        .set_num_format("#,##0")
        .set_align(FormatAlign::Right)
        .set_align(FormatAlign::VerticalCenter)
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_HEX));
    ws.write_number_with_format(r0(param_row_2), c0(2), sqft, &sqft_fmt)?;

    let foot_fmt = Format::new()
        .set_font_name("Calibri")
        .set_font_size(9.5)
        .set_font_color(Color::RGB(INK_MUTED))
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_HEX));
    ws.write_string_with_format(
        r0(param_row_2),
        c0(3),
        format!("Footprint: {} sq ft", format_int_commas(footprint.round() as i64)),
        &foot_fmt,
    )?;
    ws.write_string_with_format(r0(param_row_2), c0(4), "Tier Pricing Basis", &lbl_left_fmt)?;

    let meth_fmt = Format::new()
        .set_font_name("Calibri")
        .set_font_size(9.5)
        .set_italic()
        .set_font_color(Color::RGB(INK_DARK))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap()
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_HEX));
    ws.merge_range(
        r0(param_row_2),
        c0(5),
        r0(param_row_2),
        c0(9),
        &safe_text(tier_methodology_note(tier_key)),
        &meth_fmt,
    )?;
    ws.write_string_with_format(r0(param_row_2), c0(10), "Lean 4 Proof", &lbl_left_fmt)?;

    let lv_fmt = Format::new()
        .set_font_name("Consolas")
        .set_font_size(9.5)
        .set_bold()
        .set_font_color(Color::RGB(if lean_valid { GREEN_TXT } else { RED_TXT }))
        .set_background_color(Color::RGB(if lean_valid { GREEN_BG } else { RED_BG }))
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_HEX));
    ws.merge_range(
        r0(param_row_2),
        c0(11),
        r0(param_row_2),
        c0(12),
        &format!(
            "{} · {} cents",
            if lean_valid { "PASS (exit 0)" } else { "FAIL" },
            format_int_commas(grand_cents)
        ),
        &lv_fmt,
    )?;

    r = param_row_2 + 2;

    // Section 2: Materials
    r = style_section_header(
        ws,
        r,
        12,
        &format!(
            "2. Fully Itemized Materials, Systems, Permits & Debris — {} Tier ({} line items)",
            tier_key.to_uppercase(),
            mat_items.len()
        ),
    )?;
    let mat_headers: Vec<String> = vec![
        "#".into(),
        "Component".into(),
        "Specification".into(),
        "CSI Category".into(),
        "Qty".into(),
        "Unit".into(),
        "Base Unit (USD)".into(),
        "Mat. Mult.".into(),
        format!("Adj. Unit ({ccy})"),
        format!("Line Total ({ccy})"),
        "Pricing Source & Quote Basis".into(),
        "Quote / Reference URL".into(),
    ];
    let right_mat: HashSet<u16> = [1, 5, 7, 8, 9, 10].into_iter().collect();
    r = style_table_headers(ws, r, &mat_headers, &right_mat)?;

    let mat_start_row = r;
    for (idx0, m) in mat_items.iter().enumerate() {
        let idx = (idx0 + 1) as i64;
        let even = idx0 % 2 == 1;
        let qty_v = m.get("quantity").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let base_u_usd = round_dp(
            m.get("base_unit_cost_usd")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0),
            2,
        );
        let adj_u_usd = round_dp(
            m.get("adjusted_unit_cost_usd")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0),
            2,
        );
        let adj_unit_formula =
            adj_unit_excel_formula(r, base_u_usd, mat_mult, mat_bps, adj_u_usd, &fx_rate_ref);
        let line_total_formula = format!("=ROUND(E{r}*I{r},2)");

        let mk_fmt = |bold: bool, align: FormatAlign, wrap: bool, num_fmt: Option<&str>| -> Format {
            let mut f = cell_border_fmt()
                .set_font_name("Calibri")
                .set_font_size(10)
                .set_font_color(Color::RGB(INK_DARK))
                .set_align(align)
                .set_align(FormatAlign::Top);
            if bold {
                f = f.set_bold();
            }
            if wrap {
                f = f.set_text_wrap();
            }
            if let Some(nf) = num_fmt {
                f = f.set_num_format(nf);
            }
            if even {
                f = f.set_background_color(Color::RGB(ZEBRA_BG));
            }
            f
        };

        ws.write_number_with_format(r0(r), c0(1), idx as f64, &mk_fmt(false, FormatAlign::Right, false, None))?;
        ws.write_string_with_format(
            r0(r),
            c0(2),
            safe_text(m.get("name").and_then(|v| v.as_str()).unwrap_or("")),
            &mk_fmt(true, FormatAlign::Left, true, None),
        )?;
        ws.write_string_with_format(
            r0(r),
            c0(3),
            safe_text(m.get("specification").and_then(|v| v.as_str()).unwrap_or("")),
            &mk_fmt(false, FormatAlign::Left, true, None),
        )?;
        ws.write_string_with_format(
            r0(r),
            c0(4),
            safe_text(m.get("category").and_then(|v| v.as_str()).unwrap_or("")),
            &mk_fmt(false, FormatAlign::Left, true, None),
        )?;
        ws.write_number_with_format(r0(r), c0(5), qty_v, &mk_fmt(false, FormatAlign::Right, false, Some("#,##0.00")))?;
        ws.write_string_with_format(
            r0(r),
            c0(6),
            safe_text(m.get("unit").and_then(|v| v.as_str()).unwrap_or("")),
            &mk_fmt(false, FormatAlign::Left, true, None),
        )?;
        ws.write_number_with_format(r0(r), c0(7), base_u_usd, &mk_fmt(false, FormatAlign::Right, false, Some(usd_fmt)))?;
        ws.write_formula_with_format(
            r0(r),
            c0(8),
            Formula::new(format!("={mat_mult_ref}")),
            &mk_fmt(false, FormatAlign::Right, false, Some("0.0000\"x\"")),
        )?;
        ws.write_formula_with_format(
            r0(r),
            c0(9),
            Formula::new(adj_unit_formula),
            &mk_fmt(false, FormatAlign::Right, false, Some(money_fmt)),
        )?;
        ws.write_formula_with_format(
            r0(r),
            c0(10),
            Formula::new(line_total_formula),
            &mk_fmt(true, FormatAlign::Right, false, Some(money_fmt)),
        )?;
        ws.write_string_with_format(
            r0(r),
            c0(11),
            safe_text(&format_material_source_basis(m)),
            &mk_fmt(false, FormatAlign::Left, true, None),
        )?;
        ws.write_string_with_format(
            r0(r),
            c0(12),
            safe_text(m.get("source_url").and_then(|v| v.as_str()).unwrap_or("")),
            &mk_fmt(false, FormatAlign::Left, true, None),
        )?;
        r += 1;
    }

    let mat_end_row = mat_start_row.max(r - 1);
    let mat_total_row = r;
    ws.set_row_height(r0(mat_total_row), 24)?;
    let mat_lbl_fmt = total_border_fmt()
        .set_font_name("Calibri")
        .set_font_size(10.5)
        .set_bold()
        .set_font_color(Color::RGB(NAVY_DARK))
        .set_background_color(Color::RGB(BLUE_TINT))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
        .set_indent(1);
    ws.merge_range(
        r0(mat_total_row),
        c0(1),
        r0(mat_total_row),
        c0(9),
        &format!(
            "SUBTOTAL — ITEMIZED MATERIALS, SYSTEMS, PERMITS & DEBRIS ({} items)",
            mat_items.len()
        ),
        &mat_lbl_fmt,
    )?;
    let mat_tot_fmt = total_border_fmt()
        .set_font_name("Calibri")
        .set_font_size(11)
        .set_bold()
        .set_font_color(Color::RGB(NAVY_DARK))
        .set_background_color(Color::RGB(BLUE_TINT))
        .set_num_format(money_fmt)
        .set_align(FormatAlign::Right)
        .set_align(FormatAlign::VerticalCenter);
    if mat_items.is_empty() {
        ws.write_number_with_format(r0(mat_total_row), c0(10), 0.0, &mat_tot_fmt)?;
    } else {
        ws.write_formula_with_format(
            r0(mat_total_row),
            c0(10),
            Formula::new(format!("=SUM(J{mat_start_row}:J{mat_end_row})")),
            &mat_tot_fmt,
        )?;
    }
    let note_sub_fmt = total_border_fmt()
        .set_font_name("Consolas")
        .set_font_size(9)
        .set_italic()
        .set_font_color(Color::RGB(INK_MUTED))
        .set_background_color(Color::RGB(BLUE_TINT))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter);
    ws.write_string_with_format(
        r0(mat_total_row),
        c0(11),
        format!(
            "Lean 4 USD exact: ${} ({} cents)",
            format_money_2(mat_usd),
            format_int_commas(mat_cents)
        ),
        &note_sub_fmt,
    )?;
    ws.write_string_with_format(
        r0(mat_total_row),
        c0(12),
        format!("Formula: SUM(J{mat_start_row}:J{mat_end_row})"),
        &note_sub_fmt,
    )?;

    r = mat_total_row + 2;

    // Section 3: Trade Labor
    r = style_section_header(
        ws,
        r,
        12,
        &format!(
            "3. Fully Itemized Burdened Trade Labor — {} Tier ({} trades)",
            tier_key.to_uppercase(),
            lab_items.len()
        ),
    )?;
    let lab_hdr_row = r;
    let lab_headers: Vec<String> = vec![
        "#".into(),
        "Construction Trade".into(),
        String::new(),
        String::new(),
        "Hours".into(),
        "Unit".into(),
        "Base Rate (USD/hr)".into(),
        "Lab. Mult.".into(),
        format!("Adj. Rate ({ccy}/hr)"),
        format!("Line Total ({ccy})"),
        "Wage Source & Tier Hours Basis".into(),
        "Reference URL".into(),
    ];
    let right_lab: HashSet<u16> = [1, 5, 7, 8, 9, 10].into_iter().collect();
    r = style_table_headers(ws, r, &lab_headers, &right_lab)?;
    let hdr_merge_fmt = Format::new()
        .set_font_name("Calibri")
        .set_font_size(10)
        .set_bold()
        .set_font_color(Color::RGB(WHITE_HEX))
        .set_background_color(Color::RGB(NAVY_MID))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap()
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_HEX));
    ws.merge_range(
        r0(lab_hdr_row),
        c0(2),
        r0(lab_hdr_row),
        c0(4),
        "Construction Trade",
        &hdr_merge_fmt,
    )?;

    let lab_start_row = r;
    for (idx0, lab) in lab_items.iter().enumerate() {
        let idx = (idx0 + 1) as i64;
        let even = idx0 % 2 == 1;
        let hrs = lab.get("hours").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let base_r_usd = round_dp(
            lab.get("base_hourly_rate_usd")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0),
            2,
        );
        let adj_r_usd = round_dp(
            lab.get("adjusted_hourly_rate_usd")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0),
            2,
        );
        let adj_rate_formula =
            adj_unit_excel_formula(r, base_r_usd, lab_mult, lab_bps, adj_r_usd, &fx_rate_ref);
        let lab_line_formula = format!("=ROUND(E{r}*I{r},2)");

        let trade_name = lab.get("trade").and_then(|v| v.as_str()).unwrap_or("");
        let src_base = lab
            .get("source_name")
            .or_else(|| lab.get("pricing_source"))
            .and_then(|v| v.as_str())
            .unwrap_or("Regional Trade Rate")
            .trim();
        let tier_hr_note = labor_tier_basis_note(trade_name, tier_key);
        let src_full = format!("{src_base} · {tier_hr_note}");

        let mk_fmt = |bold: bool, align: FormatAlign, wrap: bool, num_fmt: Option<&str>| -> Format {
            let mut f = cell_border_fmt()
                .set_font_name("Calibri")
                .set_font_size(10)
                .set_font_color(Color::RGB(INK_DARK))
                .set_align(align)
                .set_align(FormatAlign::Top);
            if bold {
                f = f.set_bold();
            }
            if wrap {
                f = f.set_text_wrap();
            }
            if let Some(nf) = num_fmt {
                f = f.set_num_format(nf);
            }
            if even {
                f = f.set_background_color(Color::RGB(ZEBRA_BG));
            }
            f
        };

        ws.write_number_with_format(r0(r), c0(1), idx as f64, &mk_fmt(false, FormatAlign::Right, false, None))?;
        ws.merge_range(
            r0(r),
            c0(2),
            r0(r),
            c0(4),
            &safe_text(trade_name),
            &mk_fmt(true, FormatAlign::Left, true, None),
        )?;
        ws.write_number_with_format(r0(r), c0(5), hrs, &mk_fmt(false, FormatAlign::Right, false, Some("#,##0.0")))?;
        ws.write_string_with_format(r0(r), c0(6), "hrs", &mk_fmt(false, FormatAlign::Left, true, None))?;
        ws.write_number_with_format(r0(r), c0(7), base_r_usd, &mk_fmt(false, FormatAlign::Right, false, Some(usd_fmt)))?;
        ws.write_formula_with_format(
            r0(r),
            c0(8),
            Formula::new(format!("={lab_mult_ref}")),
            &mk_fmt(false, FormatAlign::Right, false, Some("0.0000\"x\"")),
        )?;
        ws.write_formula_with_format(
            r0(r),
            c0(9),
            Formula::new(adj_rate_formula),
            &mk_fmt(false, FormatAlign::Right, false, Some(money_fmt)),
        )?;
        ws.write_formula_with_format(
            r0(r),
            c0(10),
            Formula::new(lab_line_formula),
            &mk_fmt(true, FormatAlign::Right, false, Some(money_fmt)),
        )?;
        ws.write_string_with_format(r0(r), c0(11), safe_text(&src_full), &mk_fmt(false, FormatAlign::Left, true, None))?;
        ws.write_string_with_format(
            r0(r),
            c0(12),
            safe_text(lab.get("source_url").and_then(|v| v.as_str()).unwrap_or("")),
            &mk_fmt(false, FormatAlign::Left, true, None),
        )?;
        r += 1;
    }

    let lab_end_row = lab_start_row.max(r - 1);
    let lab_total_row = r;
    ws.set_row_height(r0(lab_total_row), 24)?;
    ws.merge_range(
        r0(lab_total_row),
        c0(1),
        r0(lab_total_row),
        c0(4),
        &format!("SUBTOTAL — ITEMIZED BURDENED TRADE LABOR ({} trades)", lab_items.len()),
        &mat_lbl_fmt,
    )?;

    let lab_hrs_fmt = total_border_fmt()
        .set_font_name("Calibri")
        .set_font_size(10.5)
        .set_bold()
        .set_font_color(Color::RGB(NAVY_DARK))
        .set_background_color(Color::RGB(BLUE_TINT))
        .set_num_format("#,##0.0")
        .set_align(FormatAlign::Right)
        .set_align(FormatAlign::VerticalCenter);
    if lab_items.is_empty() {
        ws.write_number_with_format(r0(lab_total_row), c0(5), 0.0, &lab_hrs_fmt)?;
    } else {
        ws.write_formula_with_format(
            r0(lab_total_row),
            c0(5),
            Formula::new(format!("=SUM(E{lab_start_row}:E{lab_end_row})")),
            &lab_hrs_fmt,
        )?;
    }

    let hrs_lbl_fmt = total_border_fmt()
        .set_font_name("Calibri")
        .set_font_size(10)
        .set_bold()
        .set_font_color(Color::RGB(INK_MUTED))
        .set_background_color(Color::RGB(BLUE_TINT))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter);
    ws.write_string_with_format(r0(lab_total_row), c0(6), "hrs", &hrs_lbl_fmt)?;

    let blank_sub_fmt = total_border_fmt().set_background_color(Color::RGB(BLUE_TINT));
    ws.write_blank(r0(lab_total_row), c0(7), &blank_sub_fmt)?;
    ws.write_blank(r0(lab_total_row), c0(8), &blank_sub_fmt)?;

    let avg_rate_fmt = total_border_fmt()
        .set_font_name("Calibri")
        .set_font_size(10)
        .set_bold()
        .set_font_color(Color::RGB(INK_MUTED))
        .set_background_color(Color::RGB(BLUE_TINT))
        .set_num_format(money_fmt)
        .set_align(FormatAlign::Right)
        .set_align(FormatAlign::VerticalCenter);
    ws.write_formula_with_format(
        r0(lab_total_row),
        c0(9),
        Formula::new(format!("=IF(E{lab_total_row}>0,J{lab_total_row}/E{lab_total_row},0)")),
        &avg_rate_fmt,
    )?;

    if lab_items.is_empty() {
        ws.write_number_with_format(r0(lab_total_row), c0(10), 0.0, &mat_tot_fmt)?;
    } else {
        ws.write_formula_with_format(
            r0(lab_total_row),
            c0(10),
            Formula::new(format!("=SUM(J{lab_start_row}:J{lab_end_row})")),
            &mat_tot_fmt,
        )?;
    }

    ws.write_string_with_format(
        r0(lab_total_row),
        c0(11),
        format!(
            "Lean 4 USD exact: ${} ({} cents)",
            format_money_2(lab_usd),
            format_int_commas(lab_cents)
        ),
        &note_sub_fmt,
    )?;
    ws.write_string_with_format(
        r0(lab_total_row),
        c0(12),
        format!("Formula: SUM(J{lab_start_row}:J{lab_end_row})"),
        &note_sub_fmt,
    )?;

    r = lab_total_row + 2;

    // Section 4: Cost Build-Up & Grand Total Reconciliation
    r = style_section_header(
        ws,
        r,
        12,
        &format!(
            "4. Complete Cost Build-Up & Grand Total Reconciliation — {} Estimate",
            tier_key.to_uppercase()
        ),
    )?;
    let rec_hdr_row = r;
    let rec_headers: Vec<String> = vec![
        "Cost Build-Up Component".into(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        "Share of Total".into(),
        format!("Amount ({ccy})"),
        "Exact Formula / Derivation".into(),
        "Lean 4 Verification / Sq Ft".into(),
    ];
    let right_rec: HashSet<u16> = [9, 10].into_iter().collect();
    r = style_table_headers(ws, r, &rec_headers, &right_rec)?;
    ws.merge_range(
        r0(rec_hdr_row),
        c0(1),
        r0(rec_hdr_row),
        c0(8),
        "Cost Build-Up Component",
        &hdr_merge_fmt,
    )?;

    let rec_mat_row = r;
    let rec_lab_row = r + 1;
    let rec_sub_row = r + 2;
    let rec_ovh_row = r + 3;
    let rec_grand_row = r + 4;

    let build_up_rows = [
        (
            rec_mat_row,
            format!(
                "1. Total Itemized Materials, Systems, Permits & Debris ({} items)",
                mat_items.len()
            ),
            format!("=IF(J{rec_grand_row}>0,J{rec_mat_row}/J{rec_grand_row},0)"),
            Some(format!("=J{mat_total_row}")),
            format!("=J{mat_total_row} (Sum of Section 2)"),
            format!("USD Base: ${}", format_money_2(mat_usd)),
            false,
            false,
        ),
        (
            rec_lab_row,
            format!("2. Total Itemized Burdened Trade Labor ({} trades)", lab_items.len()),
            format!("=IF(J{rec_grand_row}>0,J{rec_lab_row}/J{rec_grand_row},0)"),
            Some(format!("=J{lab_total_row}")),
            format!("=J{lab_total_row} (Sum of Section 3)"),
            format!("USD Base: ${}", format_money_2(lab_usd)),
            false,
            false,
        ),
        (
            rec_sub_row,
            "3. Direct Construction Subtotal (Materials + Labor)".to_string(),
            format!("=IF(J{rec_grand_row}>0,J{rec_sub_row}/J{rec_grand_row},0)"),
            Some(format!("=J{rec_mat_row}+J{rec_lab_row}")),
            format!("=J{rec_mat_row}+J{rec_lab_row}"),
            "Direct Hard & Permit Cost".to_string(),
            true,
            false,
        ),
        (
            rec_ovh_row,
            format!("4. Overhead, Builder Fee & Contingency ({ovh_pct:.2}%)"),
            format!("=IF(J{rec_grand_row}>0,J{rec_ovh_row}/J{rec_grand_row},0)"),
            Some(format!("=ROUND(J{rec_sub_row}*{ovh_rate_ref},2)")),
            format!("=ROUND(J{rec_sub_row}*{ovh_rate_ref},2)"),
            format!("Rate: {} bps ({ovh_pct:.2}%)", format_int_commas(ovh_bps)),
            false,
            false,
        ),
        (
            rec_grand_row,
            format!(
                "5. CERTIFIED GRAND TOTAL — {} ESTIMATE ({ccy})",
                tier_key.to_uppercase()
            ),
            String::new(), // numeric 1.0
            Some(format!("=J{rec_sub_row}+J{rec_ovh_row}")),
            format!("=IF({sqft_ref}>0,J{rec_grand_row}/{sqft_ref},0)"),
            format!(
                "Lean 4 USD: ${} ({} cents)",
                format_money_2(grand_usd),
                format_int_commas(grand_cents)
            ),
            false,
            true,
        ),
    ];

    for (row_i, lbl_txt, share_f, amt_f, formula_note, proof_note, is_sub, is_grand) in build_up_rows
    {
        ws.set_row_height(r0(row_i), if is_grand { 26 } else { 21 })?;
        let base_fmt = |bold: bool, align: FormatAlign, nf: Option<&str>| -> Format {
            let mut f = if is_sub || is_grand {
                total_border_fmt()
            } else {
                cell_border_fmt()
            }
            .set_font_name("Calibri")
            .set_align(align)
            .set_align(FormatAlign::VerticalCenter);

            if is_grand {
                f = f
                    .set_font_size(11.5)
                    .set_bold()
                    .set_font_color(Color::RGB(WHITE_HEX))
                    .set_background_color(Color::RGB(NAVY_DARK));
            } else if is_sub {
                f = f
                    .set_font_size(10.5)
                    .set_bold()
                    .set_font_color(Color::RGB(INK_DARK))
                    .set_background_color(Color::RGB(SLATE_HDR));
            } else {
                f = f.set_font_size(10).set_font_color(Color::RGB(INK_DARK));
                if bold {
                    f = f.set_bold();
                }
            }
            if let Some(n) = nf {
                f = f.set_num_format(n);
            }
            f
        };

        ws.merge_range(
            r0(row_i),
            c0(1),
            r0(row_i),
            c0(8),
            &safe_text(&lbl_txt),
            &base_fmt(true, FormatAlign::Left, None),
        )?;
        if is_grand {
            ws.write_number_with_format(
                r0(row_i),
                c0(9),
                1.0,
                &base_fmt(true, FormatAlign::Right, Some("0.0%")),
            )?;
        } else {
            ws.write_formula_with_format(
                r0(row_i),
                c0(9),
                Formula::new(share_f),
                &base_fmt(false, FormatAlign::Right, Some("0.0%")),
            )?;
        }
        if let Some(af) = amt_f {
            ws.write_formula_with_format(
                r0(row_i),
                c0(10),
                Formula::new(af),
                &base_fmt(true, FormatAlign::Right, Some(money_fmt)),
            )?;
        }
        if is_grand {
            let psf_nf = format!("{money_fmt}\" / sq ft\"");
            ws.write_formula_with_format(
                r0(row_i),
                c0(11),
                Formula::new(formula_note),
                &base_fmt(true, FormatAlign::Right, Some(&psf_nf)),
            )?;
        } else {
            ws.write_string_with_format(
                r0(row_i),
                c0(11),
                &formula_note,
                &base_fmt(false, FormatAlign::Left, None),
            )?;
        }
        ws.write_string_with_format(
            r0(row_i),
            c0(12),
            safe_text(&proof_note),
            &base_fmt(false, FormatAlign::Left, None),
        )?;
    }

    configure_sheet_print(
        ws,
        mat_start_row,
        &[
            (1, 5.0),
            (2, 32.0),
            (3, 32.0),
            (4, 18.0),
            (5, 11.0),
            (6, 13.0),
            (7, 16.0),
            (8, 12.0),
            (9, 16.0),
            (10, 17.0),
            (11, 30.0),
            (12, 30.0),
        ],
    )?;

    Ok(TierSheetRef {
        sheet_name: tier_sheet_name(tier_key).to_string(),
        mat_total_row,
        lab_total_row,
        rec_ovh_row,
    })
}

pub fn build_certified_excel_workbook(
    req: &ExcelReportRequest,
    cert: &ReportCertificate,
) -> anyhow::Result<Vec<u8>> {
    let building_summary = serde_json::to_value(&req.building_summary)?;
    let location = serde_json::to_value(&req.location)?;
    let tiers_val = serde_json::to_value(&req.tiers)?;
    let diag = req.diagram.clone().unwrap_or_else(|| json!({}));
    let bc = req
        .benchmark_comparison
        .clone()
        .unwrap_or_else(|| json!({}));
    let rl_learning = req.rl_learning.clone();

    let tier_key_raw = req.active_tier.trim().to_lowercase();
    let tier_key = if matches!(tier_key_raw.as_str(), "low" | "medium" | "high")
        && tiers_val.get(&tier_key_raw).is_some()
    {
        tier_key_raw
    } else {
        "medium".to_string()
    };

    let active_tier_data = tiers_val.get(&tier_key).cloned().unwrap_or_else(|| json!({}));
    let active_totals = active_tier_data.get("totals").cloned().unwrap_or_else(|| json!({}));
    let mat_items = active_tier_data
        .get("materials")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let lab_items = active_tier_data
        .get("labor")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let ccy = location
        .get("currency_code")
        .and_then(|v| v.as_str())
        .unwrap_or("USD")
        .to_uppercase();
    let fx_rate = {
        let r = location
            .get("fx_rate_from_usd")
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0);
        if r > 0.0 { r } else { 1.0 }
    };
    let money_fmt = currency_format(&ccy);
    let usd_fmt = currency_format("USD");
    let sqft = building_summary
        .get("conditioned_sqft")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let prop_name = location
        .get("display_name")
        .or_else(|| location.get("query"))
        .and_then(|v| v.as_str())
        .unwrap_or("Unspecified Location")
        .to_string();
    let plan_name = diag
        .get("filename")
        .and_then(|v| v.as_str())
        .unwrap_or("diagram")
        .to_string();
    let tier_label = active_tier_data
        .get("label")
        .and_then(|v| v.as_str())
        .unwrap_or(&tier_key.to_uppercase())
        .to_string();

    // Build all 9 worksheets independently via `Worksheet::new()`, then push in exact tab order.
    let mut ws_low = Worksheet::new();
    let mut ws_med = Worksheet::new();
    let mut ws_high = Worksheet::new();

    let ref_low = populate_tier_itemized_sheet(
        &mut ws_low,
        "low",
        tiers_val.get("low").unwrap_or(&Value::Null),
        &building_summary,
        &location,
        &prop_name,
        &plan_name,
        &ccy,
        fx_rate,
        &money_fmt,
        &usd_fmt,
    )?;
    let ref_med = populate_tier_itemized_sheet(
        &mut ws_med,
        "medium",
        tiers_val.get("medium").unwrap_or(&Value::Null),
        &building_summary,
        &location,
        &prop_name,
        &plan_name,
        &ccy,
        fx_rate,
        &money_fmt,
        &usd_fmt,
    )?;
    let ref_high = populate_tier_itemized_sheet(
        &mut ws_high,
        "high",
        tiers_val.get("high").unwrap_or(&Value::Null),
        &building_summary,
        &location,
        &prop_name,
        &plan_name,
        &ccy,
        fx_rate,
        &money_fmt,
        &usd_fmt,
    )?;

    // Materials & Permits
    let mut ws_mat = Worksheet::new();
    ws_mat.set_name("Materials & Permits")?;
    ws_mat.set_tab_color(Color::RGB(MAT_TAB_HEX));
    let mut r = style_banner(
        &mut ws_mat,
        1,
        11,
        &format!(
            "BuilderCost Studio — Fully Itemized Materials, Systems, Permits & Debris ({} Tier)",
            tier_key.to_uppercase()
        ),
        &format!(
            "Property: {prop_name}  |  Plan: {plan_name}  |  Display Currency: {ccy} (1 USD = {fx_rate:.4} {ccy})"
        ),
    )?;
    r += 1;
    let mat_headers: Vec<String> = vec![
        "#".into(),
        "Component".into(),
        "Specification".into(),
        "CSI Category".into(),
        "Qty".into(),
        "Unit".into(),
        format!("Base Unit ({ccy})"),
        format!("Adj. Unit ({ccy})"),
        format!("Line Total ({ccy})"),
        "Pricing Source".into(),
        "Quote / Retailer URL".into(),
    ];
    let right_m: HashSet<u16> = [1, 5, 7, 8, 9].into_iter().collect();
    r = style_table_headers(&mut ws_mat, r, &mat_headers, &right_m)?;
    let mat_start_row = r;
    for (idx0, m) in mat_items.iter().enumerate() {
        let idx = (idx0 + 1) as i64;
        let even = idx0 % 2 == 1;
        let base_u = to_display(
            m.get("base_unit_cost_usd").and_then(|v| v.as_f64()).unwrap_or(0.0),
            fx_rate,
        );
        let adj_u = to_display(
            m.get("adjusted_unit_cost_usd").and_then(|v| v.as_f64()).unwrap_or(0.0),
            fx_rate,
        );
        let line_t = to_display(
            m.get("adjusted_total_usd").and_then(|v| v.as_f64()).unwrap_or(0.0),
            fx_rate,
        );
        let qty_v = m.get("quantity").and_then(|v| v.as_f64()).unwrap_or(0.0);

        let mk_fmt = |bold: bool, align: FormatAlign, wrap: bool, nf: Option<&str>| -> Format {
            let mut f = cell_border_fmt()
                .set_font_name("Calibri")
                .set_font_size(10)
                .set_font_color(Color::RGB(INK_DARK))
                .set_align(align)
                .set_align(FormatAlign::Top);
            if bold {
                f = f.set_bold();
            }
            if wrap {
                f = f.set_text_wrap();
            }
            if let Some(n) = nf {
                f = f.set_num_format(n);
            }
            if even {
                f = f.set_background_color(Color::RGB(ZEBRA_BG));
            }
            f
        };
        ws_mat.write_number_with_format(r0(r), c0(1), idx as f64, &mk_fmt(false, FormatAlign::Right, false, None))?;
        ws_mat.write_string_with_format(r0(r), c0(2), safe_text(m.get("name").and_then(|v| v.as_str()).unwrap_or("")), &mk_fmt(true, FormatAlign::Left, true, None))?;
        ws_mat.write_string_with_format(r0(r), c0(3), safe_text(m.get("specification").and_then(|v| v.as_str()).unwrap_or("")), &mk_fmt(false, FormatAlign::Left, true, None))?;
        ws_mat.write_string_with_format(r0(r), c0(4), safe_text(m.get("category").and_then(|v| v.as_str()).unwrap_or("")), &mk_fmt(false, FormatAlign::Left, true, None))?;
        ws_mat.write_number_with_format(r0(r), c0(5), qty_v, &mk_fmt(false, FormatAlign::Right, false, Some("#,##0.00")))?;
        ws_mat.write_string_with_format(r0(r), c0(6), safe_text(m.get("unit").and_then(|v| v.as_str()).unwrap_or("")), &mk_fmt(false, FormatAlign::Left, true, None))?;
        ws_mat.write_number_with_format(r0(r), c0(7), base_u, &mk_fmt(false, FormatAlign::Right, false, Some(&money_fmt)))?;
        ws_mat.write_number_with_format(r0(r), c0(8), adj_u, &mk_fmt(false, FormatAlign::Right, false, Some(&money_fmt)))?;
        ws_mat.write_number_with_format(r0(r), c0(9), line_t, &mk_fmt(true, FormatAlign::Right, false, Some(&money_fmt)))?;
        ws_mat.write_string_with_format(
            r0(r),
            c0(10),
            safe_text(
                m.get("source_name")
                    .or_else(|| m.get("pricing_source"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(""),
            ),
            &mk_fmt(false, FormatAlign::Left, true, None),
        )?;
        ws_mat.write_string_with_format(
            r0(r),
            c0(11),
            safe_text(m.get("source_url").and_then(|v| v.as_str()).unwrap_or("")),
            &mk_fmt(false, FormatAlign::Left, true, None),
        )?;
        r += 1;
    }

    let mat_end_row = mat_start_row.max(r - 1);
    let mat_total_row = r;
    ws_mat.set_row_height(r0(mat_total_row), 24)?;
    let total_lbl_fmt = total_border_fmt()
        .set_font_name("Calibri")
        .set_font_size(11)
        .set_bold()
        .set_font_color(Color::RGB(NAVY_DARK))
        .set_background_color(Color::RGB(BLUE_TINT))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
        .set_indent(1);
    let total_num_fmt = total_border_fmt()
        .set_font_name("Calibri")
        .set_font_size(11)
        .set_bold()
        .set_font_color(Color::RGB(NAVY_DARK))
        .set_background_color(Color::RGB(BLUE_TINT))
        .set_num_format(&money_fmt)
        .set_align(FormatAlign::Right)
        .set_align(FormatAlign::VerticalCenter);
    let total_note_fmt = total_border_fmt()
        .set_font_name("Calibri")
        .set_font_size(9)
        .set_italic()
        .set_font_color(Color::RGB(INK_MUTED))
        .set_background_color(Color::RGB(BLUE_TINT))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter);
    let total_blank_fmt = total_border_fmt().set_background_color(Color::RGB(BLUE_TINT));

    ws_mat.merge_range(
        r0(mat_total_row),
        c0(1),
        r0(mat_total_row),
        c0(8),
        &format!(
            "TOTAL ITEMIZED MATERIALS, SYSTEMS, PERMITS & DEBRIS ({} line items)",
            mat_items.len()
        ),
        &total_lbl_fmt,
    )?;
    if mat_items.is_empty() {
        ws_mat.write_number_with_format(r0(mat_total_row), c0(9), 0.0, &total_num_fmt)?;
    } else {
        ws_mat.write_formula_with_format(
            r0(mat_total_row),
            c0(9),
            Formula::new(format!("=SUM(I{mat_start_row}:I{mat_end_row})")),
            &total_num_fmt,
        )?;
    }
    ws_mat.write_string_with_format(r0(mat_total_row), c0(10), "Exact Lean 4 verified subtotal", &total_note_fmt)?;
    ws_mat.write_blank(r0(mat_total_row), c0(11), &total_blank_fmt)?;

    configure_sheet_print(
        &mut ws_mat,
        mat_start_row,
        &[
            (1, 5.0),
            (2, 34.0),
            (3, 36.0),
            (4, 18.0),
            (5, 11.0),
            (6, 15.0),
            (7, 15.0),
            (8, 15.0),
            (9, 16.0),
            (10, 28.0),
            (11, 30.0),
        ],
    )?;

    // Trade Labor
    let mut ws_lab = Worksheet::new();
    ws_lab.set_name("Trade Labor")?;
    ws_lab.set_tab_color(Color::RGB(LAB_TAB_HEX));
    let mut r = style_banner(
        &mut ws_lab,
        1,
        7,
        &format!(
            "BuilderCost Studio — Fully Itemized Burdened Trade Labor ({} Tier)",
            tier_key.to_uppercase()
        ),
        &format!(
            "Property: {prop_name}  |  Labor Multiplier: {:.2}x  |  Display Currency: {ccy}",
            location
                .get("labor_multiplier")
                .and_then(|v| v.as_f64())
                .unwrap_or(1.0)
        ),
    )?;
    r += 1;
    let lab_headers: Vec<String> = vec![
        "#".into(),
        "Construction Trade".into(),
        "Hours".into(),
        format!("Base Rate / hr ({ccy})"),
        format!("Adj. Burdened Rate / hr ({ccy})"),
        format!("Line Total ({ccy})"),
        "Source".into(),
    ];
    let right_l: HashSet<u16> = [1, 3, 4, 5, 6].into_iter().collect();
    r = style_table_headers(&mut ws_lab, r, &lab_headers, &right_l)?;
    let lab_start_row = r;
    for (idx0, lab) in lab_items.iter().enumerate() {
        let idx = (idx0 + 1) as i64;
        let even = idx0 % 2 == 1;
        let hrs = lab.get("hours").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let base_r = to_display(
            lab.get("base_hourly_rate_usd").and_then(|v| v.as_f64()).unwrap_or(0.0),
            fx_rate,
        );
        let adj_r = to_display(
            lab.get("adjusted_hourly_rate_usd").and_then(|v| v.as_f64()).unwrap_or(0.0),
            fx_rate,
        );
        let tot_l = to_display(
            lab.get("adjusted_total_usd").and_then(|v| v.as_f64()).unwrap_or(0.0),
            fx_rate,
        );
        let mk_fmt = |bold: bool, align: FormatAlign, wrap: bool, nf: Option<&str>| -> Format {
            let mut f = cell_border_fmt()
                .set_font_name("Calibri")
                .set_font_size(10)
                .set_font_color(Color::RGB(INK_DARK))
                .set_align(align)
                .set_align(FormatAlign::Top);
            if bold {
                f = f.set_bold();
            }
            if wrap {
                f = f.set_text_wrap();
            }
            if let Some(n) = nf {
                f = f.set_num_format(n);
            }
            if even {
                f = f.set_background_color(Color::RGB(ZEBRA_BG));
            }
            f
        };
        ws_lab.write_number_with_format(r0(r), c0(1), idx as f64, &mk_fmt(false, FormatAlign::Right, false, None))?;
        ws_lab.write_string_with_format(r0(r), c0(2), safe_text(lab.get("trade").and_then(|v| v.as_str()).unwrap_or("")), &mk_fmt(true, FormatAlign::Left, true, None))?;
        ws_lab.write_number_with_format(r0(r), c0(3), hrs, &mk_fmt(false, FormatAlign::Right, false, Some("#,##0.0\" hrs\"")))?;
        ws_lab.write_number_with_format(r0(r), c0(4), base_r, &mk_fmt(false, FormatAlign::Right, false, Some(&money_fmt)))?;
        ws_lab.write_number_with_format(r0(r), c0(5), adj_r, &mk_fmt(false, FormatAlign::Right, false, Some(&money_fmt)))?;
        ws_lab.write_number_with_format(r0(r), c0(6), tot_l, &mk_fmt(true, FormatAlign::Right, false, Some(&money_fmt)))?;
        ws_lab.write_string_with_format(
            r0(r),
            c0(7),
            safe_text(
                lab.get("source_name")
                    .or_else(|| lab.get("pricing_source"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(""),
            ),
            &mk_fmt(false, FormatAlign::Left, true, None),
        )?;
        r += 1;
    }

    let lab_end_row = lab_start_row.max(r - 1);
    let lab_total_row = r;
    ws_lab.set_row_height(r0(lab_total_row), 24)?;
    ws_lab.merge_range(
        r0(lab_total_row),
        c0(1),
        r0(lab_total_row),
        c0(2),
        &format!("TOTAL ITEMIZED TRADE LABOR ({} trades)", lab_items.len()),
        &total_lbl_fmt,
    )?;
    let hrs_tot_fmt = total_border_fmt()
        .set_font_name("Calibri")
        .set_font_size(11)
        .set_bold()
        .set_font_color(Color::RGB(NAVY_DARK))
        .set_background_color(Color::RGB(BLUE_TINT))
        .set_num_format("#,##0.0\" hrs\"")
        .set_align(FormatAlign::Right)
        .set_align(FormatAlign::VerticalCenter);
    if lab_items.is_empty() {
        ws_lab.write_number_with_format(r0(lab_total_row), c0(3), 0.0, &hrs_tot_fmt)?;
    } else {
        ws_lab.write_formula_with_format(
            r0(lab_total_row),
            c0(3),
            Formula::new(format!("=SUM(C{lab_start_row}:C{lab_end_row})")),
            &hrs_tot_fmt,
        )?;
    }
    ws_lab.write_blank(r0(lab_total_row), c0(4), &total_blank_fmt)?;
    let avg_r_fmt = total_border_fmt()
        .set_font_name("Calibri")
        .set_font_size(10)
        .set_bold()
        .set_font_color(Color::RGB(INK_MUTED))
        .set_background_color(Color::RGB(BLUE_TINT))
        .set_num_format(&money_fmt)
        .set_align(FormatAlign::Right)
        .set_align(FormatAlign::VerticalCenter);
    ws_lab.write_formula_with_format(
        r0(lab_total_row),
        c0(5),
        Formula::new(format!("=IF(C{lab_total_row}>0,F{lab_total_row}/C{lab_total_row},0)")),
        &avg_r_fmt,
    )?;
    if lab_items.is_empty() {
        ws_lab.write_number_with_format(r0(lab_total_row), c0(6), 0.0, &total_num_fmt)?;
    } else {
        ws_lab.write_formula_with_format(
            r0(lab_total_row),
            c0(6),
            Formula::new(format!("=SUM(F{lab_start_row}:F{lab_end_row})")),
            &total_num_fmt,
        )?;
    }
    ws_lab.write_string_with_format(r0(lab_total_row), c0(7), "Exact Lean 4 verified subtotal", &total_note_fmt)?;

    configure_sheet_print(
        &mut ws_lab,
        lab_start_row,
        &[(1, 5.0), (2, 44.0), (3, 14.0), (4, 18.0), (5, 22.0), (6, 18.0), (7, 32.0)],
    )?;

    // Executive Summary
    let mut ws_exec = Worksheet::new();
    ws_exec.set_name("Executive Summary")?;
    ws_exec.set_tab_color(Color::RGB(NAVY_DARK));
    let est_short: String = req.estimate_id.chars().take(8).collect();
    let sel_page = diag.get("selected_page").and_then(|v| v.as_u64()).unwrap_or(1);
    let page_cnt = diag.get("page_count").and_then(|v| v.as_u64()).unwrap_or(1);
    let mut r = style_banner(
        &mut ws_exec,
        1,
        7,
        "BuilderCost Studio — Certified Construction Cost Report (Multi-Page Excel Workbook)",
        &format!("Property: {prop_name}  |  Plan: {plan_name} (Sheet {sel_page} of {page_cnt})  |  Estimate ID: {est_short}"),
    )?;
    r += 1;

    let cert_banner_fmt = cell_border_fmt()
        .set_font_name("Calibri")
        .set_font_size(11)
        .set_bold()
        .set_font_color(Color::RGB(if cert.verified { GREEN_TXT } else { RED_TXT }))
        .set_background_color(Color::RGB(if cert.verified { GREEN_BG } else { RED_BG }))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
        .set_indent(1);
    ws_exec.merge_range(
        r0(r),
        c0(1),
        r0(r),
        c0(7),
        if cert.verified {
            "✓ LEAN 4 FORMAL ACCURACY CERTIFICATE — VERIFIED ACCURATE"
        } else {
            "✕ LEAN 4 FORMAL VERIFICATION FAILED"
        },
        &cert_banner_fmt,
    )?;
    ws_exec.set_row_height(r0(r), 24)?;
    r += 1;

    let k_lbl_fmt = cell_border_fmt()
        .set_font_name("Calibri")
        .set_font_size(10)
        .set_bold()
        .set_font_color(Color::RGB(INK_MUTED));
    let v_mono_fmt = cell_border_fmt()
        .set_font_name("Consolas")
        .set_font_size(9.5)
        .set_font_color(Color::RGB(INK_DARK));

    let cert_pairs = [
        ("Certificate ID", cert.certificate_id.as_str(), "Lean Version", cert.lean_version.as_str()),
        ("Formal Theorem", cert.theorem_ref.as_str(), "Verified UTC", cert.verified_at_utc.as_str()),
        (
            "All 3 Tiers Proved",
            if cert.all_tiers_verified { "YES (Low / Medium / High)" } else { "NO" },
            "Tier Ordering Proved",
            if cert.tier_ordering_verified { "Low ≤ Medium ≤ High" } else { "FAILED" },
        ),
        (
            "Report SHA-256 Digest",
            cert.report_sha256.as_str(),
            "Display Currency",
            &format!("{ccy} (1 USD = {fx_rate:.4} {ccy})"),
        ),
    ];
    for (k1, v1, k2, v2) in cert_pairs {
        ws_exec.write_string_with_format(r0(r), c0(1), k1, &k_lbl_fmt)?;
        ws_exec.merge_range(r0(r), c0(2), r0(r), c0(4), &safe_text(v1), &v_mono_fmt)?;
        ws_exec.write_string_with_format(r0(r), c0(5), k2, &k_lbl_fmt)?;
        ws_exec.merge_range(r0(r), c0(6), r0(r), c0(7), &safe_text(v2), &v_mono_fmt)?;
        r += 1;
    }

    r += 1;
    r = style_section_header(&mut ws_exec, r, 7, "Building & Regional Parameters")?;
    let sqft_cell_ref = format!("B{}", r + 1);
    let b_type = building_summary
        .get("building_type")
        .and_then(|v| v.as_str())
        .unwrap_or("Residential");
    let stories = building_summary
        .get("stories")
        .and_then(|v| v.as_i64())
        .unwrap_or(1);
    let foot_v = building_summary
        .get("footprint_sqft")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let mat_m = location
        .get("material_multiplier")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0);
    let lab_m = location
        .get("labor_multiplier")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0);

    let p_str_fmt = cell_border_fmt()
        .set_font_name("Calibri")
        .set_font_size(10)
        .set_font_color(Color::RGB(INK_DARK));
    let p_num_left_fmt = cell_border_fmt()
        .set_font_name("Calibri")
        .set_font_size(10)
        .set_font_color(Color::RGB(INK_DARK))
        .set_num_format("#,##0")
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter);
    let p_num_bold_left_fmt = p_num_left_fmt.clone().set_bold();

    ws_exec.write_string_with_format(r0(r), c0(1), "Building Type & Stories", &k_lbl_fmt)?;
    ws_exec.merge_range(
        r0(r),
        c0(2),
        r0(r),
        c0(4),
        &safe_text(&format!("{b_type} ({stories} stories)")),
        &p_str_fmt,
    )?;
    ws_exec.write_string_with_format(r0(r), c0(5), "Footprint Area (sq ft)", &k_lbl_fmt)?;
    ws_exec.merge_range(r0(r), c0(6), r0(r), c0(7), "", &p_num_left_fmt)?;
    ws_exec.write_number_with_format(r0(r), c0(6), foot_v, &p_num_left_fmt)?;
    r += 1;

    ws_exec.write_string_with_format(r0(r), c0(1), "Conditioned Area (sq ft)", &k_lbl_fmt)?;
    ws_exec.merge_range(r0(r), c0(2), r0(r), c0(4), "", &p_num_bold_left_fmt)?;
    ws_exec.write_number_with_format(r0(r), c0(2), sqft, &p_num_bold_left_fmt)?;
    ws_exec.write_string_with_format(r0(r), c0(5), "Regional Multipliers", &k_lbl_fmt)?;
    ws_exec.merge_range(
        r0(r),
        c0(6),
        r0(r),
        c0(7),
        &safe_text(&format!("Material {mat_m:.2}x  |  Labor {lab_m:.2}x")),
        &p_str_fmt,
    )?;
    r += 1;

    let (scope_label, existing_summary) = match req.build_spec_applied.as_ref() {
        Some(spec) if spec.project_scope == "renovation" => {
            let norm = normalize_existing_structures("renovation", &spec.existing_structures);
            let labels: Vec<&str> = norm.iter().map(|k| existing_structure_label(k)).collect();
            (
                "Renovation / Remodel (Major Structures In Place)".to_string(),
                labels.join(", "),
            )
        }
        _ => (
            "New Construction (Full Ground-Up Build)".to_string(),
            "None (all structural systems included)".to_string(),
        ),
    };
    ws_exec.write_string_with_format(r0(r), c0(1), "Project Scope", &k_lbl_fmt)?;
    ws_exec.merge_range(r0(r), c0(2), r0(r), c0(4), &safe_text(&scope_label), &p_str_fmt)?;
    ws_exec.write_string_with_format(r0(r), c0(5), "Existing In Place", &k_lbl_fmt)?;
    ws_exec.merge_range(
        r0(r),
        c0(6),
        r0(r),
        c0(7),
        &safe_text(&existing_summary),
        &p_str_fmt,
    )?;
    if let Some(sow) = req
        .build_spec_applied
        .as_ref()
        .map(|s| s.scope_of_work.trim())
        .filter(|s| !s.is_empty())
    {
        r += 1;
        ws_exec.set_row_height(r0(r), 26)?;
        ws_exec.write_string_with_format(r0(r), c0(1), "Scope of Work", &k_lbl_fmt)?;
        let sow_clip: String = sow.chars().take(240).collect();
        ws_exec.merge_range(r0(r), c0(2), r0(r), c0(7), &safe_text(&sow_clip), &p_str_fmt)?;
    }
    r += 2;

    r = style_section_header(
        &mut ws_exec,
        r,
        7,
        &format!("Executive Multi-Tier Cost Comparison (Low / Medium / High — {ccy})"),
    )?;
    let cmp_headers: Vec<String> = vec![
        "Material Quality Tier".into(),
        format!("Materials ({ccy})"),
        format!("Labor ({ccy})"),
        format!("Overhead ({ccy})"),
        format!("Grand Total ({ccy})"),
        format!("Per Sq Ft ({ccy})"),
        "Lean 4 Proof".into(),
    ];
    let right_cmp: HashSet<u16> = [2, 3, 4, 5, 6].into_iter().collect();
    r = style_table_headers(&mut ws_exec, r, &cmp_headers, &right_cmp)?;

    for (k, t_ref) in [("low", &ref_low), ("medium", &ref_med), ("high", &ref_high)] {
        let Some(t_obj) = tiers_val.get(k) else {
            continue;
        };
        let is_sel = k == tier_key;
        let t_name = format!(
            "{}{}",
            t_obj
                .get("label")
                .and_then(|v| v.as_str())
                .unwrap_or(&k.to_uppercase()),
            if is_sel { " (Selected)" } else { "" }
        );
        let mk_cmp = |bold_col: bool, align: FormatAlign, nf: Option<&str>| -> Format {
            let mut f = cell_border_fmt()
                .set_font_name("Calibri")
                .set_font_size(10)
                .set_font_color(Color::RGB(INK_DARK))
                .set_align(align)
                .set_align(FormatAlign::VerticalCenter);
            if is_sel || bold_col {
                f = f.set_bold();
            }
            if is_sel {
                f = f.set_background_color(Color::RGB(BLUE_TINT));
            }
            if let Some(n) = nf {
                f = f.set_num_format(n);
            }
            f
        };
        let sh = &t_ref.sheet_name;
        ws_exec.write_string_with_format(r0(r), c0(1), safe_text(&t_name), &mk_cmp(false, FormatAlign::Left, None))?;
        ws_exec.write_formula_with_format(
            r0(r),
            c0(2),
            Formula::new(format!("='{sh}'!J{}", t_ref.mat_total_row)),
            &mk_cmp(false, FormatAlign::Right, Some(&money_fmt)),
        )?;
        ws_exec.write_formula_with_format(
            r0(r),
            c0(3),
            Formula::new(format!("='{sh}'!J{}", t_ref.lab_total_row)),
            &mk_cmp(false, FormatAlign::Right, Some(&money_fmt)),
        )?;
        ws_exec.write_formula_with_format(
            r0(r),
            c0(4),
            Formula::new(format!("='{sh}'!J{}", t_ref.rec_ovh_row)),
            &mk_cmp(false, FormatAlign::Right, Some(&money_fmt)),
        )?;
        ws_exec.write_formula_with_format(
            r0(r),
            c0(5),
            Formula::new(format!("=SUM(B{r}:D{r})")),
            &mk_cmp(true, FormatAlign::Right, Some(&money_fmt)),
        )?;
        ws_exec.write_formula_with_format(
            r0(r),
            c0(6),
            Formula::new(format!("=IF({sqft_cell_ref}>0,E{r}/{sqft_cell_ref},0)")),
            &mk_cmp(false, FormatAlign::Right, Some(&money_fmt)),
        )?;
        let lean_ok = t_obj
            .pointer("/lean_validation/valid")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        ws_exec.write_string_with_format(
            r0(r),
            c0(7),
            if lean_ok { "PASS (exit 0)" } else { "FAIL" },
            &mk_cmp(false, FormatAlign::Left, None),
        )?;
        r += 1;
    }

    r += 1;
    r = style_section_header(
        &mut ws_exec,
        r,
        7,
        &format!("Final Certified Cost Summary & Grand Total Reconciliation ({tier_label})"),
    )?;
    let rec_hdr_exec = r;
    let rec_exec_headers: Vec<String> = vec![
        "Cost Category (Live Cross-Sheet Formula Rollup)".into(),
        format!("Amount ({ccy})"),
        "Share of Total".into(),
        "Source Sheet / Notes".into(),
        String::new(),
        String::new(),
        String::new(),
    ];
    let right_re: HashSet<u16> = [2, 3].into_iter().collect();
    r = style_table_headers(&mut ws_exec, r, &rec_exec_headers, &right_re)?;
    let hdr_exec_merge = Format::new()
        .set_font_name("Calibri")
        .set_font_size(10)
        .set_bold()
        .set_font_color(Color::RGB(WHITE_HEX))
        .set_background_color(Color::RGB(NAVY_MID))
        .set_align(FormatAlign::Left)
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap()
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(BORDER_HEX));
    ws_exec.merge_range(
        r0(rec_hdr_exec),
        c0(4),
        r0(rec_hdr_exec),
        c0(7),
        "Source Sheet / Notes",
        &hdr_exec_merge,
    )?;

    let rec_mat_row = r;
    let rec_lab_row = r + 1;
    let rec_sub_row = r + 2;
    let rec_ovh_row = r + 3;
    let rec_grand_row = r + 4;

    let ovh_display = to_display(
        active_totals
            .get("overhead_usd")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        fx_rate,
    );
    let ovh_pct_val = if let Some(bps) = active_totals.get("overhead_bps").and_then(|v| v.as_f64()) {
        round_dp(bps / 100.0, 2)
    } else if let Some(pct) = active_totals.get("overhead_percent").and_then(|v| v.as_f64()) {
        pct
    } else {
        let dir = active_totals
            .get("material_adjusted_total_usd")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            + active_totals
                .get("labor_adjusted_total_usd")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
        if dir > 0.0 {
            round_dp(
                (active_totals
                    .get("overhead_usd")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0)
                    / dir)
                    * 100.0,
                2,
            )
        } else {
            0.0
        }
    };

    enum CellSpec {
        Num(f64),
        Formula(String),
        Text(String),
    }

    let recon_spec = [
        (
            rec_mat_row,
            format!(
                "1. Total Itemized Materials, Systems, Permits & Debris ({} items)",
                mat_items.len()
            ),
            CellSpec::Formula(format!("='Materials & Permits'!I{mat_total_row}")),
            CellSpec::Formula(format!("=IF(B{rec_grand_row}>0,B{rec_mat_row}/B{rec_grand_row},0)")),
            CellSpec::Text("Linked to 'Materials & Permits' tab".into()),
            false,
            false,
        ),
        (
            rec_lab_row,
            format!("2. Total Itemized Trade Labor ({} trades)", lab_items.len()),
            CellSpec::Formula(format!("='Trade Labor'!F{lab_total_row}")),
            CellSpec::Formula(format!("=IF(B{rec_grand_row}>0,B{rec_lab_row}/B{rec_grand_row},0)")),
            CellSpec::Text("Linked to 'Trade Labor' tab".into()),
            false,
            false,
        ),
        (
            rec_sub_row,
            "Direct Construction Subtotal (Materials + Labor)".into(),
            CellSpec::Formula(format!("=SUM(B{rec_mat_row}:B{rec_lab_row})")),
            CellSpec::Formula(format!("=IF(B{rec_grand_row}>0,B{rec_sub_row}/B{rec_grand_row},0)")),
            CellSpec::Text("Materials + Burdened Trade Labor".into()),
            true,
            false,
        ),
        (
            rec_ovh_row,
            format!("Overhead, Builder Fee & Contingency ({ovh_pct_val:.2}%)"),
            CellSpec::Num(ovh_display),
            CellSpec::Formula(format!("=IF(B{rec_grand_row}>0,B{rec_ovh_row}/B{rec_grand_row},0)")),
            CellSpec::Text("Exact Lean 4 verified basis-point overhead".into()),
            false,
            false,
        ),
        (
            rec_grand_row,
            format!("CERTIFIED GRAND TOTAL — {} TIER ({ccy})", tier_key.to_uppercase()),
            CellSpec::Formula(format!("=B{rec_sub_row}+B{rec_ovh_row}")),
            CellSpec::Num(1.0),
            CellSpec::Formula(format!("=IF({sqft_cell_ref}>0,B{rec_grand_row}/{sqft_cell_ref},0)")),
            false,
            true,
        ),
    ];

    for (row_i, label_txt, amt_val, share_val, note_val, is_sub, is_grand) in recon_spec {
        ws_exec.set_row_height(r0(row_i), if is_grand { 26 } else { 20 })?;
        let mk_exec = |bold: bool, align: FormatAlign, nf: Option<&str>| -> Format {
            let mut f = if is_sub || is_grand {
                total_border_fmt()
            } else {
                cell_border_fmt()
            }
            .set_font_name("Calibri")
            .set_align(align)
            .set_align(FormatAlign::VerticalCenter);

            if is_grand {
                f = f
                    .set_font_size(12)
                    .set_bold()
                    .set_font_color(Color::RGB(WHITE_HEX))
                    .set_background_color(Color::RGB(NAVY_DARK));
            } else if is_sub {
                f = f
                    .set_font_size(10.5)
                    .set_bold()
                    .set_font_color(Color::RGB(INK_DARK))
                    .set_background_color(Color::RGB(SLATE_HDR));
            } else {
                f = f.set_font_size(10).set_font_color(Color::RGB(INK_DARK));
                if bold {
                    f = f.set_bold();
                }
            }
            if let Some(n) = nf {
                f = f.set_num_format(n);
            }
            f
        };
        ws_exec.write_string_with_format(r0(row_i), c0(1), safe_text(&label_txt), &mk_exec(true, FormatAlign::Left, None))?;
        match amt_val {
            CellSpec::Num(n) => ws_exec.write_number_with_format(r0(row_i), c0(2), n, &mk_exec(true, FormatAlign::Right, Some(&money_fmt)))?,
            CellSpec::Formula(f) => ws_exec.write_formula_with_format(r0(row_i), c0(2), Formula::new(f), &mk_exec(true, FormatAlign::Right, Some(&money_fmt)))?,
            CellSpec::Text(_) => unreachable!(),
        };
        match share_val {
            CellSpec::Num(n) => ws_exec.write_number_with_format(r0(row_i), c0(3), n, &mk_exec(false, FormatAlign::Right, Some("0.0%")))?,
            CellSpec::Formula(f) => ws_exec.write_formula_with_format(r0(row_i), c0(3), Formula::new(f), &mk_exec(false, FormatAlign::Right, Some("0.0%")))?,
            CellSpec::Text(_) => unreachable!(),
        };
        match note_val {
            CellSpec::Formula(f) => {
                let psf_nf = format!("{money_fmt}\" / sq ft\"");
                let fmt = mk_exec(true, FormatAlign::Right, Some(&psf_nf));
                ws_exec.merge_range(r0(row_i), c0(4), r0(row_i), c0(7), "", &fmt)?;
                ws_exec.write_formula_with_format(r0(row_i), c0(4), Formula::new(f), &fmt)?;
            }
            CellSpec::Text(t) => {
                let fmt = mk_exec(false, FormatAlign::Left, None);
                ws_exec.merge_range(r0(row_i), c0(4), r0(row_i), c0(7), &safe_text(&t), &fmt)?;
            }
            CellSpec::Num(_) => unreachable!(),
        }
    }

    configure_sheet_print(
        &mut ws_exec,
        3,
        &[(1, 42.0), (2, 18.0), (3, 16.0), (4, 18.0), (5, 20.0), (6, 16.0), (7, 16.0)],
    )?;

    // 5-Phase & Benchmark
    let mut ws_phase = Worksheet::new();
    ws_phase.set_name("5-Phase & Benchmark")?;
    ws_phase.set_tab_color(Color::RGB(PHASE_TAB_HEX));
    let b_year = bc.get("benchmark_year").and_then(|v| v.as_i64()).unwrap_or(2026);
    let b_region = bc
        .get("region_label")
        .and_then(|v| v.as_str())
        .unwrap_or(&prop_name);
    let b_source = bc
        .get("benchmark_source")
        .and_then(|v| v.as_str())
        .unwrap_or("BuilderCost Regional Cost Benchmark");
    let mut r = style_banner(
        &mut ws_phase,
        1,
        5,
        &format!("{b_year} Regional Benchmark & 5-Phase Construction Cost Rollup"),
        &format!("Region: {b_region}  |  Source: {b_source}  |  Display Currency: {ccy}"),
    )?;
    r += 1;

    if bc.as_object().is_some_and(|m| !m.is_empty()) {
        r = style_section_header(&mut ws_phase, r, 5, "Regional Cost Benchmark Summary")?;
        let hc_low = to_display(bc.get("hard_cost_low_psf").and_then(|v| v.as_f64()).unwrap_or(0.0), fx_rate);
        let hc_high = to_display(bc.get("hard_cost_high_psf").and_then(|v| v.as_f64()).unwrap_or(0.0), fx_rate);
        let bm_low = to_display(bc.get("benchmark_total_low_usd").and_then(|v| v.as_f64()).unwrap_or(0.0), fx_rate);
        let bm_high = to_display(bc.get("benchmark_total_high_usd").and_then(|v| v.as_f64()).unwrap_or(0.0), fx_rate);
        let bm_status = bc.get("status").and_then(|v| v.as_str()).unwrap_or("calibrated");

        let val_fmt = cell_border_fmt().set_font_name("Calibri").set_font_size(10).set_font_color(Color::RGB(INK_DARK));
        let num_money = val_fmt.clone().set_num_format(&money_fmt).set_align(FormatAlign::Right);

        ws_phase.write_string_with_format(r0(r), c0(1), "Benchmark Year", &k_lbl_fmt)?;
        ws_phase.write_string_with_format(r0(r), c0(2), b_year.to_string(), &val_fmt)?;
        ws_phase.write_string_with_format(r0(r), c0(3), "Regional Hard-Cost Band", &k_lbl_fmt)?;
        ws_phase.merge_range(
            r0(r),
            c0(4),
            r0(r),
            c0(5),
            &safe_text(&format!("{} – {} {ccy}/sq ft", format_money_2(hc_low), format_money_2(hc_high))),
            &val_fmt,
        )?;
        r += 1;

        ws_phase.write_string_with_format(r0(r), c0(1), "All-In Benchmark Low", &k_lbl_fmt)?;
        ws_phase.write_number_with_format(r0(r), c0(2), bm_low, &num_money)?;
        ws_phase.write_string_with_format(r0(r), c0(3), "All-In Benchmark High", &k_lbl_fmt)?;
        ws_phase.merge_range(r0(r), c0(4), r0(r), c0(5), "", &num_money)?;
        ws_phase.write_number_with_format(r0(r), c0(4), bm_high, &num_money)?;
        r += 1;

        ws_phase.write_string_with_format(r0(r), c0(1), "Benchmark Status", &k_lbl_fmt)?;
        ws_phase.write_string_with_format(r0(r), c0(2), safe_text(bm_status), &val_fmt)?;
        ws_phase.write_string_with_format(r0(r), c0(3), "Source Citation", &k_lbl_fmt)?;
        ws_phase.merge_range(r0(r), c0(4), r0(r), c0(5), &safe_text(b_source), &val_fmt)?;
        r += 2;
    }

    r = style_section_header(
        &mut ws_phase,
        r,
        5,
        "5-Phase All-In Construction Cost Breakdown (Low / Medium / High)",
    )?;
    let ph_headers: Vec<String> = vec![
        "Construction Phase (Fully Itemized in LOW / MEDIUM / HIGH Estimate Tabs)".into(),
        format!("Low Tier ({ccy})"),
        format!("Medium Tier ({ccy})"),
        format!("High Tier ({ccy})"),
        "Share of Medium Total".into(),
    ];
    let right_p: HashSet<u16> = [2, 3, 4, 5].into_iter().collect();
    r = style_table_headers(&mut ws_phase, r, &ph_headers, &right_p)?;

    let phase_items = bc
        .get("five_phase_breakdown")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let ph_start = r;
    for (idx_ph, ph) in phase_items.iter().enumerate() {
        let odd = idx_ph % 2 == 1;
        let mk_ph = |bold: bool, align: FormatAlign, nf: Option<&str>| -> Format {
            let mut f = cell_border_fmt()
                .set_font_name("Calibri")
                .set_font_size(10)
                .set_font_color(Color::RGB(INK_DARK))
                .set_align(align)
                .set_align(FormatAlign::VerticalCenter);
            if bold {
                f = f.set_bold();
            }
            if odd {
                f = f.set_background_color(Color::RGB(ZEBRA_BG));
            }
            if let Some(n) = nf {
                f = f.set_num_format(n);
            }
            f
        };
        ws_phase.write_string_with_format(
            r0(r),
            c0(1),
            safe_text(ph.get("phase").and_then(|v| v.as_str()).unwrap_or("")),
            &mk_ph(true, FormatAlign::Left, None),
        )?;
        ws_phase.write_number_with_format(
            r0(r),
            c0(2),
            to_display(ph.get("low_usd").and_then(|v| v.as_f64()).unwrap_or(0.0), fx_rate),
            &mk_ph(false, FormatAlign::Right, Some(&money_fmt)),
        )?;
        ws_phase.write_number_with_format(
            r0(r),
            c0(3),
            to_display(ph.get("medium_usd").and_then(|v| v.as_f64()).unwrap_or(0.0), fx_rate),
            &mk_ph(true, FormatAlign::Right, Some(&money_fmt)),
        )?;
        ws_phase.write_number_with_format(
            r0(r),
            c0(4),
            to_display(ph.get("high_usd").and_then(|v| v.as_f64()).unwrap_or(0.0), fx_rate),
            &mk_ph(false, FormatAlign::Right, Some(&money_fmt)),
        )?;
        ws_phase.write_number_with_format(
            r0(r),
            c0(5),
            ph.get("share_of_total_pct").and_then(|v| v.as_f64()).unwrap_or(0.0) / 100.0,
            &mk_ph(false, FormatAlign::Right, Some("0.0%")),
        )?;
        r += 1;
    }

    let ph_end = ph_start.max(r - 1);
    let ph_tot_row = r;
    ws_phase.set_row_height(r0(ph_tot_row), 24)?;
    let ph_tot_lbl = total_border_fmt()
        .set_font_name("Calibri")
        .set_font_size(11)
        .set_bold()
        .set_font_color(Color::RGB(NAVY_DARK))
        .set_background_color(Color::RGB(BLUE_TINT));
    ws_phase.write_string_with_format(
        r0(ph_tot_row),
        c0(1),
        format!("TOTAL ALL-IN PROJECT ESTIMATE (ALL {} PHASES)", phase_items.len()),
        &ph_tot_lbl,
    )?;
    for (col_i, col_let) in [(2_u16, "B"), (3, "C"), (4, "D")] {
        if phase_items.is_empty() {
            ws_phase.write_number_with_format(r0(ph_tot_row), c0(col_i), 0.0, &total_num_fmt)?;
        } else {
            ws_phase.write_formula_with_format(
                r0(ph_tot_row),
                c0(col_i),
                Formula::new(format!("=SUM({col_let}{ph_start}:{col_let}{ph_end})")),
                &total_num_fmt,
            )?;
        }
    }
    let sh_tot_fmt = total_border_fmt()
        .set_font_name("Calibri")
        .set_font_size(11)
        .set_bold()
        .set_font_color(Color::RGB(NAVY_DARK))
        .set_background_color(Color::RGB(BLUE_TINT))
        .set_num_format("0.0%")
        .set_align(FormatAlign::Right)
        .set_align(FormatAlign::VerticalCenter);
    if phase_items.is_empty() {
        ws_phase.write_number_with_format(r0(ph_tot_row), c0(5), 0.0, &sh_tot_fmt)?;
    } else {
        ws_phase.write_formula_with_format(
            r0(ph_tot_row),
            c0(5),
            Formula::new(format!("=SUM(E{ph_start}:E{ph_end})")),
            &sh_tot_fmt,
        )?;
    }

    configure_sheet_print(
        &mut ws_phase,
        ph_start,
        &[(1, 48.0), (2, 20.0), (3, 20.0), (4, 20.0), (5, 20.0)],
    )?;

    // Room Code Schedule
    let mut ws_rooms = Worksheet::new();
    ws_rooms.set_name("Room Code Schedule")?;
    ws_rooms.set_tab_color(Color::RGB(ROOMS_TAB_HEX));
    let rooms = diag
        .get("room_schedule")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut r = style_banner(
        &mut ws_rooms,
        1,
        6,
        "BuilderCost Studio — Architectural Room Code Schedule (RM-1xx / RM-2xx)",
        &format!("Property: {prop_name}  |  Plan: {plan_name} (Sheet {sel_page} of {page_cnt})"),
    )?;
    r += 1;
    let rm_headers: Vec<String> = vec![
        "Room Code".into(),
        "Room / Space Name".into(),
        "Floor Level".into(),
        "Architectural Zone".into(),
        "Est. Area (sq ft)".into(),
        "Share of Scheduled Area".into(),
    ];
    let right_rm: HashSet<u16> = [3, 5, 6].into_iter().collect();
    r = style_table_headers(&mut ws_rooms, r, &rm_headers, &right_rm)?;
    let rm_start = r;
    let rm_tot_row = if !rooms.is_empty() {
        rm_start + (rooms.len() as u32).max(1)
    } else {
        rm_start
    };
    for (idx_rm, rm) in rooms.iter().enumerate() {
        let odd = idx_rm % 2 == 1;
        let mk_rm = |mono: bool, align: FormatAlign, nf: Option<&str>| -> Format {
            let mut f = cell_border_fmt()
                .set_font_name(if mono { "Consolas" } else { "Calibri" })
                .set_font_size(10)
                .set_font_color(Color::RGB(if mono { NAVY_DARK } else { INK_DARK }))
                .set_align(align);
            if mono {
                f = f.set_bold();
            }
            if odd {
                f = f.set_background_color(Color::RGB(ZEBRA_BG));
            }
            if let Some(n) = nf {
                f = f.set_num_format(n);
            }
            f
        };
        let code = rm
            .get("code")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| format!("RM-{}", 101 + idx_rm));
        ws_rooms.write_string_with_format(r0(r), c0(1), safe_text(&code), &mk_rm(true, FormatAlign::Left, None))?;
        ws_rooms.write_string_with_format(
            r0(r),
            c0(2),
            safe_text(rm.get("name").and_then(|v| v.as_str()).unwrap_or("")),
            &mk_rm(false, FormatAlign::Left, None),
        )?;
        ws_rooms.write_number_with_format(
            r0(r),
            c0(3),
            rm.get("floor_level").and_then(|v| v.as_i64()).unwrap_or(1) as f64,
            &mk_rm(false, FormatAlign::Right, None),
        )?;
        ws_rooms.write_string_with_format(
            r0(r),
            c0(4),
            safe_text(rm.get("zone_type").and_then(|v| v.as_str()).unwrap_or("living")),
            &mk_rm(false, FormatAlign::Left, None),
        )?;
        ws_rooms.write_number_with_format(
            r0(r),
            c0(5),
            rm.get("approx_sqft").and_then(|v| v.as_f64()).unwrap_or(0.0),
            &mk_rm(false, FormatAlign::Right, Some("#,##0")),
        )?;
        ws_rooms.write_formula_with_format(
            r0(r),
            c0(6),
            Formula::new(format!("=IF($E${rm_tot_row}>0,E{r}/$E${rm_tot_row},0)")),
            &mk_rm(false, FormatAlign::Right, Some("0.0%")),
        )?;
        r += 1;
    }

    if !rooms.is_empty() {
        let rm_end = r - 1;
        ws_rooms.set_row_height(r0(rm_tot_row), 24)?;
        ws_rooms.merge_range(
            r0(rm_tot_row),
            c0(1),
            r0(rm_tot_row),
            c0(4),
            &format!("TOTAL SCHEDULED ROOMS ({} coded spaces)", rooms.len()),
            &total_lbl_fmt,
        )?;
        let rm_area_fmt = total_border_fmt()
            .set_font_name("Calibri")
            .set_font_size(11)
            .set_bold()
            .set_font_color(Color::RGB(NAVY_DARK))
            .set_background_color(Color::RGB(BLUE_TINT))
            .set_num_format("#,##0\" sq ft\"")
            .set_align(FormatAlign::Right)
            .set_align(FormatAlign::VerticalCenter);
        ws_rooms.write_formula_with_format(
            r0(rm_tot_row),
            c0(5),
            Formula::new(format!("=SUM(E{rm_start}:E{rm_end})")),
            &rm_area_fmt,
        )?;
        ws_rooms.write_formula_with_format(
            r0(rm_tot_row),
            c0(6),
            Formula::new(format!("=SUM(F{rm_start}:F{rm_end})")),
            &sh_tot_fmt,
        )?;
        r = rm_tot_row + 2;
    } else {
        let empty_fmt = Format::new()
            .set_font_name("Calibri")
            .set_font_size(10)
            .set_italic()
            .set_font_color(Color::RGB(INK_MUTED));
        ws_rooms.merge_range(
            r0(r),
            c0(1),
            r0(r),
            c0(6),
            "No individual room schedule entries detected on this plan.",
            &empty_fmt,
        )?;
        r += 2;
    }

    let img_url = diag
        .get("annotated_preview_data_url")
        .or_else(|| diag.get("preview_data_url"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if let Some(plan_img) = decode_data_url_image(img_url, 760) {
        r = style_section_header(&mut ws_rooms, r, 6, "Room-Coded Architectural Floor Plan")?;
        ws_rooms.insert_image(r0(r), 0, &plan_img)?;
    }

    configure_sheet_print(
        &mut ws_rooms,
        rm_start,
        &[(1, 14.0), (2, 34.0), (3, 14.0), (4, 20.0), (5, 18.0), (6, 22.0)],
    )?;

    // Lean 4 & Audit Trail
    let mut ws_audit = Worksheet::new();
    ws_audit.set_name("Lean 4 & Audit Trail")?;
    ws_audit.set_tab_color(Color::RGB(GREEN_TXT));
    let mut r = style_banner(
        &mut ws_audit,
        1,
        8,
        "BuilderCost Studio — Lean 4 Formal Proof Ledger & Continuous RL Audit Trail",
        &format!(
            "Certificate: {}  |  Theorem: {}  |  SHA-256: {}",
            cert.certificate_id, cert.theorem_ref, cert.report_sha256
        ),
    )?;
    r += 1;
    r = style_section_header(
        &mut ws_audit,
        r,
        8,
        "Lean 4 Exact Integer-Cent Formal Verification Proofs (All 3 Tiers)",
    )?;
    let audit_headers: Vec<String> = vec![
        "Tier".into(),
        "Lean Valid".into(),
        "Exit Code".into(),
        "Material Cents".into(),
        "Labor Cents".into(),
        "Overhead Cents".into(),
        "Grand Total Cents".into(),
        "Grand Total (USD Base)".into(),
    ];
    let right_a: HashSet<u16> = [3, 4, 5, 6, 7, 8].into_iter().collect();
    r = style_table_headers(&mut ws_audit, r, &audit_headers, &right_a)?;

    for k in ["low", "medium", "high"] {
        let Some(t_obj) = tiers_val.get(k) else {
            continue;
        };
        let tot = t_obj.get("totals").unwrap_or(&Value::Null);
        let lv = t_obj.get("lean_validation").unwrap_or(&Value::Null);
        let valid = lv.get("valid").and_then(|v| v.as_bool()).unwrap_or(false);
        let exit_code = lv.get("exit_code").and_then(|v| v.as_i64()).unwrap_or(0);

        let t_fmt = cell_border_fmt().set_font_name("Calibri").set_font_size(10).set_bold();
        let v_fmt = cell_border_fmt()
            .set_font_name("Calibri")
            .set_font_size(10)
            .set_bold()
            .set_font_color(Color::RGB(if valid { GREEN_TXT } else { RED_TXT }));
        let int_fmt = cell_border_fmt()
            .set_font_name("Calibri")
            .set_font_size(10)
            .set_align(FormatAlign::Right);
        let cents_fmt = int_fmt.clone().set_num_format("#,##0");
        let g_usd_fmt = int_fmt.clone().set_num_format(&usd_fmt);

        ws_audit.write_string_with_format(r0(r), c0(1), k.to_uppercase(), &t_fmt)?;
        ws_audit.write_string_with_format(r0(r), c0(2), if valid { "PASS" } else { "FAIL" }, &v_fmt)?;
        ws_audit.write_number_with_format(r0(r), c0(3), exit_code as f64, &int_fmt)?;
        for (col_i, key_c) in [
            (4_u16, "material_adjusted_total_cents"),
            (5, "labor_adjusted_total_cents"),
            (6, "overhead_cents"),
            (7, "grand_total_cents"),
        ] {
            let v = tot.get(key_c).and_then(|x| x.as_i64()).unwrap_or(0);
            ws_audit.write_number_with_format(r0(r), c0(col_i), v as f64, &cents_fmt)?;
        }
        let g_usd = tot
            .get("grand_total_usd")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        ws_audit.write_number_with_format(r0(r), c0(8), g_usd, &g_usd_fmt)?;
        r += 1;
    }

    r += 1;
    r = style_section_header(
        &mut ws_audit,
        r,
        8,
        "Lean 4 Kernel-Checked Full-Accuracy Bundle Theorems (BuilderCost.validateBundle_sound)",
    )?;
    let bundle_checks: &[(&str, bool, &str)] = &[
        (
            "All 3 Tiers Exact Cent Arithmetic & Bounds",
            cert.all_tiers_verified,
            "Exact half-up roundMilli/roundBps, canonical categories, dims, overhead <= 50%",
        ),
        (
            "Cross-Tier Parameter Invariance",
            cert.cross_tier_consistency_verified,
            "Low, Medium & High share identical geometry, multipliers, overhead & line counts",
        ),
        (
            "Multi-Tier & Per-Line Monotonicity",
            cert.tier_ordering_verified,
            "Low <= Medium <= High proved across totals and every material/labor line",
        ),
        (
            "Renovation Scope Zero-Cost-Leakage",
            cert.renovation_scope_verified,
            "Excluded existing baseline CSI categories mathematically absent across all tiers",
        ),
        (
            "FX Local-Currency Exactness",
            cert.fx_conversion_verified,
            "Local totals match roundMicros(grand_total_cents, fx_rate_micros) bit-for-bit",
        ),
        (
            "5-Phase Benchmark Cent Conservation",
            cert.phase_conservation_verified,
            "Sum of 5 construction phases equals Low/Medium/High grand totals to the exact cent",
        ),
    ];
    for &(label, passed, detail) in bundle_checks {
        let p_fmt = cell_border_fmt()
            .set_font_name("Calibri")
            .set_font_size(10)
            .set_bold()
            .set_font_color(Color::RGB(if passed { GREEN_TXT } else { RED_TXT }));
        let d_fmt = cell_border_fmt().set_font_name("Calibri").set_font_size(10);
        ws_audit.write_string_with_format(r0(r), c0(1), label, &k_lbl_fmt)?;
        ws_audit.write_string_with_format(
            r0(r),
            c0(2),
            if passed { "PROVED" } else { "FAILED" },
            &p_fmt,
        )?;
        ws_audit.merge_range(r0(r), c0(3), r0(r), c0(8), detail, &d_fmt)?;
        r += 1;
    }

    if let Some(rl) = rl_learning.as_ref().filter(|v| v.is_object()) {
        r += 1;
        r = style_section_header(
            &mut ws_audit,
            r,
            8,
            "Continuous Reinforcement Learning (RLVR + UCB1 + TD(0)) Telemetry",
        )?;
        let lessons_joined = rl
            .get("lessons_applied")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str())
                    .collect::<Vec<_>>()
                    .join("; ")
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "None".to_string());

        let arm_str = rl
            .get("policy_arm_label")
            .or_else(|| rl.get("policy_arm"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let ctx_str = rl.get("context_key").and_then(|v| v.as_str()).unwrap_or("");
        let total_ep = rl.get("total_episodes").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let total_rew = rl.get("total_reward").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let pr_upd = rl
            .get("pricing_updates_applied")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);

        let rl_val_fmt = cell_border_fmt().set_font_name("Calibri").set_font_size(10);
        let write_rl_str = |ws: &mut Worksheet, row: u32, k: &str, v: &str| -> anyhow::Result<()> {
            ws.write_string_with_format(r0(row), c0(1), k, &k_lbl_fmt)?;
            ws.merge_range(r0(row), c0(2), r0(row), c0(8), &safe_text(v), &rl_val_fmt)?;
            Ok(())
        };
        let write_rl_num = |ws: &mut Worksheet, row: u32, k: &str, v: f64| -> anyhow::Result<()> {
            ws.write_string_with_format(r0(row), c0(1), k, &k_lbl_fmt)?;
            ws.merge_range(r0(row), c0(2), r0(row), c0(8), "", &rl_val_fmt)?;
            ws.write_number_with_format(r0(row), c0(2), v, &rl_val_fmt)?;
            Ok(())
        };

        write_rl_str(&mut ws_audit, r, "Selected Policy Arm", arm_str)?;
        write_rl_str(&mut ws_audit, r + 1, "Context Key", ctx_str)?;
        write_rl_num(&mut ws_audit, r + 2, "Total Recorded Episodes", total_ep)?;
        write_rl_num(&mut ws_audit, r + 3, "Total RLVR Reward", total_rew)?;
        write_rl_num(&mut ws_audit, r + 4, "TD(0) Pricing Updates Applied", pr_upd)?;
        write_rl_str(
            &mut ws_audit,
            r + 5,
            "Experience Replay Lessons Applied",
            &lessons_joined,
        )?;
    }

    configure_sheet_print(
        &mut ws_audit,
        4,
        &[
            (1, 24.0),
            (2, 14.0),
            (3, 12.0),
            (4, 18.0),
            (5, 18.0),
            (6, 18.0),
            (7, 20.0),
            (8, 22.0),
        ],
    )?;

    // Push all 9 worksheets in exact executive tab order.
    let mut wb = Workbook::new();
    wb.push_worksheet(ws_exec);
    wb.push_worksheet(ws_low);
    wb.push_worksheet(ws_med);
    wb.push_worksheet(ws_high);
    wb.push_worksheet(ws_phase);
    wb.push_worksheet(ws_mat);
    wb.push_worksheet(ws_lab);
    wb.push_worksheet(ws_rooms);
    wb.push_worksheet(ws_audit);

    let bytes = wb.save_to_buffer()?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::estimator::{PricedLabor, PricedMaterial, build_tiered_estimates};
    use crate::report_verifier::verify_report_with_lean;
    use crate::schemas::{
        BuildingSummary, EstimateTiers, LocationResponse, PricingSource, TierEstimate, TierKey,
        ValidationResult,
    };
    use std::collections::HashMap;
    use std::path::PathBuf;

    struct BitReader<'a> {
        data: &'a [u8],
        byte_pos: usize,
        bit_pos: u8,
    }

    impl<'a> BitReader<'a> {
        fn new(data: &'a [u8]) -> Self {
            Self {
                data,
                byte_pos: 0,
                bit_pos: 0,
            }
        }

        fn read_bit(&mut self) -> u32 {
            assert!(self.byte_pos < self.data.len(), "unexpected EOF in deflate stream");
            let b = (self.data[self.byte_pos] >> self.bit_pos) & 1;
            self.bit_pos += 1;
            if self.bit_pos == 8 {
                self.bit_pos = 0;
                self.byte_pos += 1;
            }
            u32::from(b)
        }

        fn read_bits(&mut self, n: usize) -> u32 {
            let mut val = 0_u32;
            for i in 0..n {
                val |= self.read_bit() << i;
            }
            val
        }

        fn align_byte(&mut self) {
            if self.bit_pos > 0 {
                self.bit_pos = 0;
                self.byte_pos += 1;
            }
        }

        fn read_u16_aligned(&mut self) -> u16 {
            self.align_byte();
            let lo = u16::from(self.data[self.byte_pos]);
            let hi = u16::from(self.data[self.byte_pos + 1]);
            self.byte_pos += 2;
            lo | (hi << 8)
        }
    }

    struct HuffmanTree {
        by_len: [Vec<(u32, u16)>; 16],
    }

    impl HuffmanTree {
        fn from_lengths(lengths: &[u8]) -> Self {
            let mut bl_count = [0_u32; 16];
            for &l in lengths {
                if l > 0 {
                    bl_count[usize::from(l)] += 1;
                }
            }
            let mut next_code = [0_u32; 16];
            let mut code = 0_u32;
            for bits in 1..=15 {
                code = (code + bl_count[bits - 1]) << 1;
                next_code[bits] = code;
            }
            let mut by_len: [Vec<(u32, u16)>; 16] = Default::default();
            for (sym, &l) in lengths.iter().enumerate() {
                if l > 0 {
                    let len = usize::from(l);
                    by_len[len].push((next_code[len], sym as u16));
                    next_code[len] += 1;
                }
            }
            Self { by_len }
        }

        fn decode(&self, br: &mut BitReader<'_>) -> u16 {
            let mut code = 0_u32;
            for codes in self.by_len.iter().skip(1) {
                code = (code << 1) | br.read_bit();
                for &(c, sym) in codes {
                    if c == code {
                        return sym;
                    }
                }
            }
            panic!("invalid Huffman code in deflate stream");
        }
    }

    fn inflate_raw(src: &[u8]) -> Vec<u8> {
        const CL_ORDER: [usize; 19] = [
            16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
        ];
        const LEN_BASE: [usize; 29] = [
            3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99,
            115, 131, 163, 195, 227, 258,
        ];
        const LEN_EXTRA: [usize; 29] = [
            0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
        ];
        const DIST_BASE: [usize; 30] = [
            1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025,
            1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
        ];
        const DIST_EXTRA: [usize; 30] = [
            0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12,
            12, 13, 13,
        ];

        let mut br = BitReader::new(src);
        let mut out = Vec::new();
        loop {
            let bfinal = br.read_bit();
            let btype = br.read_bits(2);
            match btype {
                0 => {
                    let len = usize::from(br.read_u16_aligned());
                    let _nlen = br.read_u16_aligned();
                    out.extend_from_slice(&br.data[br.byte_pos..br.byte_pos + len]);
                    br.byte_pos += len;
                }
                1 | 2 => {
                    let (lit_tree, dist_tree) = if btype == 1 {
                        let mut lit_lens = vec![8_u8; 288];
                        for b in &mut lit_lens[144..256] {
                            *b = 9;
                        }
                        for b in &mut lit_lens[256..280] {
                            *b = 7;
                        }
                        let dist_lens = vec![5_u8; 32];
                        (
                            HuffmanTree::from_lengths(&lit_lens),
                            HuffmanTree::from_lengths(&dist_lens),
                        )
                    } else {
                        let hlit = br.read_bits(5) as usize + 257;
                        let hdist = br.read_bits(5) as usize + 1;
                        let hclen = br.read_bits(4) as usize + 4;
                        let mut cl_lens = [0_u8; 19];
                        for i in 0..hclen {
                            cl_lens[CL_ORDER[i]] = br.read_bits(3) as u8;
                        }
                        let cl_tree = HuffmanTree::from_lengths(&cl_lens);
                        let total = hlit + hdist;
                        let mut lens = Vec::with_capacity(total);
                        while lens.len() < total {
                            let sym = cl_tree.decode(&mut br);
                            match sym {
                                0..=15 => lens.push(sym as u8),
                                16 => {
                                    let rep = br.read_bits(2) as usize + 3;
                                    let prev = *lens.last().expect("prev len");
                                    lens.extend(std::iter::repeat_n(prev, rep));
                                }
                                17 => {
                                    let rep = br.read_bits(3) as usize + 3;
                                    lens.extend(std::iter::repeat_n(0_u8, rep));
                                }
                                18 => {
                                    let rep = br.read_bits(7) as usize + 11;
                                    lens.extend(std::iter::repeat_n(0_u8, rep));
                                }
                                _ => unreachable!(),
                            }
                        }
                        (
                            HuffmanTree::from_lengths(&lens[..hlit]),
                            HuffmanTree::from_lengths(&lens[hlit..]),
                        )
                    };

                    loop {
                        let sym = usize::from(lit_tree.decode(&mut br));
                        if sym < 256 {
                            out.push(sym as u8);
                        } else if sym == 256 {
                            break;
                        } else {
                            let idx = sym - 257;
                            let length = LEN_BASE[idx] + br.read_bits(LEN_EXTRA[idx]) as usize;
                            let dsym = usize::from(dist_tree.decode(&mut br));
                            let dist = DIST_BASE[dsym] + br.read_bits(DIST_EXTRA[dsym]) as usize;
                            for _ in 0..length {
                                let b = out[out.len() - dist];
                                out.push(b);
                            }
                        }
                    }
                }
                _ => panic!("unsupported deflate btype {btype}"),
            }
            if bfinal == 1 {
                break;
            }
        }
        out
    }

    fn unzip_entries(bytes: &[u8]) -> HashMap<String, Vec<u8>> {
        let eocd_pos = bytes
            .windows(4)
            .rposition(|w| w == [0x50, 0x4b, 0x05, 0x06])
            .expect("missing ZIP EOCD");
        let u16_le = |off: usize| u16::from_le_bytes([bytes[off], bytes[off + 1]]);
        let u32_le = |off: usize| {
            u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
        };

        let entries_count = usize::from(u16_le(eocd_pos + 10));
        let mut cd_pos = u32_le(eocd_pos + 16) as usize;
        let mut out = HashMap::with_capacity(entries_count);
        for _ in 0..entries_count {
            assert_eq!(&bytes[cd_pos..cd_pos + 4], &[0x50, 0x4b, 0x01, 0x02]);
            let method = u16_le(cd_pos + 10);
            let comp_size = u32_le(cd_pos + 20) as usize;
            let fname_len = usize::from(u16_le(cd_pos + 28));
            let extra_len = usize::from(u16_le(cd_pos + 30));
            let comment_len = usize::from(u16_le(cd_pos + 32));
            let local_off = u32_le(cd_pos + 42) as usize;
            let name =
                String::from_utf8_lossy(&bytes[cd_pos + 46..cd_pos + 46 + fname_len]).to_string();
            cd_pos += 46 + fname_len + extra_len + comment_len;

            assert_eq!(&bytes[local_off..local_off + 4], &[0x50, 0x4b, 0x03, 0x04]);
            let l_fname = usize::from(u16_le(local_off + 26));
            let l_extra = usize::from(u16_le(local_off + 28));
            let data_start = local_off + 30 + l_fname + l_extra;
            let comp_slice = &bytes[data_start..data_start + comp_size];
            let data = match method {
                0 => comp_slice.to_vec(),
                8 => inflate_raw(comp_slice),
                other => panic!("unsupported ZIP compression method {other}"),
            };
            out.insert(name, data);
        }
        out
    }

    #[test]
    fn cwe_1236_and_formula_selection() {
        assert_eq!(safe_text("=1+1"), "'=1+1");
        assert_eq!(safe_text("+SUM(A1)"), "'+SUM(A1)");
        assert_eq!(safe_text("-100"), "'-100");
        assert_eq!(safe_text("@cmd"), "'@cmd");
        assert_eq!(safe_text(" =1+1"), "' =1+1");
        assert_eq!(safe_text("\n=cmd|'/c calc'!A0"), "'\n=cmd|'/c calc'!A0");
        assert_eq!(safe_text("  +SUM(A1)"), "'  +SUM(A1)");
        assert_eq!(safe_text("\t-42"), "'\t-42");
        assert_eq!(safe_text("  @evil"), "'  @evil");
        assert_eq!(safe_text("Normal Text"), "Normal Text");
        assert_eq!(safe_text("  Normal Text"), "  Normal Text");

        assert_eq!(
            adj_unit_excel_formula(10, 100.0, 0.98, 9800, 98.0, "$K$5"),
            "=ROUND(ROUND(G10*H10,2)*$K$5,2)"
        );
        assert_eq!(
            adj_unit_excel_formula(10, 100.0, 0.98, 9800, 111.11, "$K$5"),
            "=ROUND(111.11*$K$5,2)"
        );
    }

    #[tokio::test]
    async fn golden_excel_report_matches_9_sheets_formulas_and_image() {
        let loc = LocationResponse {
            query: "Austin, TX".into(),
            display_name: "Austin, Travis County, Texas, United States".into(),
            country_code: "US".into(),
            latitude: 30.2672,
            longitude: -97.7431,
            geocode_source: "gazetteer".into(),
            material_multiplier: 0.98,
            material_multiplier_bps: 9800,
            labor_multiplier: 0.95,
            labor_multiplier_bps: 9500,
            currency_code: "USD".into(),
            native_currency_code: "USD".into(),
            fx_rate_from_usd: 1.0,
            fx_source: "usd_base".into(),
        };
        let bs = BuildingSummary {
            building_type: "Single-Family Residential".into(),
            stories: 2,
            footprint_sqft: 1400.0,
            conditioned_sqft: 2400.0,
            dimensions_ft: "40 x 35".into(),
            rooms: vec!["Living Room".into(), "Kitchen".into()],
            vision_notes: String::new(),
            detected_address: Some("742 Evergreen Terrace, Austin, TX 78701".into()),
        };
        let mats = vec![
            PricedMaterial {
                name: " =1+1".into(),
                category: "framing".into(),
                specification: "\n=cmd|'/c calc'!A0".into(),
                quantity: 480.0,
                unit: "stud".into(),
                base_unit_cost_cents: 680,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "BuilderCost Calibrated Baseline".into(),
                source_url: None,
                fallback_reason: None,
                low_unit_cost_cents: Some(571),
                high_unit_cost_cents: Some(870),
                retailer_quotes: vec![],
                search_model_used: None,
                static_baseline_cents: 680,
            },
            PricedMaterial {
                name: "Concrete Slab".into(),
                category: "foundation".into(),
                specification: "4000 PSI".into(),
                quantity: 32.0,
                unit: "cu_yd".into(),
                base_unit_cost_cents: 29500,
                pricing_source: PricingSource::RegionalBaselineFallback,
                source_name: "BuilderCost Calibrated Baseline".into(),
                source_url: None,
                fallback_reason: None,
                low_unit_cost_cents: Some(25960),
                high_unit_cost_cents: Some(35990),
                retailer_quotes: vec![],
                search_model_used: None,
                static_baseline_cents: 29500,
            },
        ];
        let labs = vec![PricedLabor {
            trade: "Rough Carpentry & Framing".into(),
            hours: 320.0,
            base_hourly_rate_cents: 6401,
            pricing_source: PricingSource::RegionalBaselineFallback,
            source_name: "BuilderCost Burdened Trade Labor Baseline".into(),
            source_url: None,
            fallback_reason: None,
        }];

        let computed = build_tiered_estimates(&bs, &loc, &mats, &labs, 1000);
        let dummy_val = ValidationResult {
            valid: true,
            exit_code: 0,
            lean_version: "4.36.0".into(),
            theorem_ref: "BuilderCost.validateEstimate_sound".into(),
            checked_invariants: vec!["grand_total = subtotal + overhead".into()],
            errors: vec![],
            computed: None,
        };
        let tiers = EstimateTiers {
            low: TierEstimate {
                tier: TierKey::Low,
                label: "Low — Economy".into(),
                description: "Economy".into(),
                materials: computed.low.materials,
                labor: computed.low.labor,
                totals: computed.low.totals,
                lean_validation: dummy_val.clone(),
            },
            medium: TierEstimate {
                tier: TierKey::Medium,
                label: "Medium — Standard".into(),
                description: "Standard".into(),
                materials: computed.medium.materials,
                labor: computed.medium.labor,
                totals: computed.medium.totals,
                lean_validation: dummy_val.clone(),
            },
            high: TierEstimate {
                tier: TierKey::High,
                label: "High — Premium".into(),
                description: "Premium".into(),
                materials: computed.high.materials,
                labor: computed.high.labor,
                totals: computed.high.totals,
                lean_validation: dummy_val.clone(),
            },
        };

        let settings = crate::config::get_settings();
        let precomputed = if settings.resolved_lean_exe().is_file() {
            None
        } else {
            let mut m = std::collections::BTreeMap::new();
            m.insert("low".into(), dummy_val.clone());
            m.insert("medium".into(), dummy_val.clone());
            m.insert("high".into(), dummy_val);
            Some(m)
        };
        let cert = verify_report_with_lean(
            "est_inline_golden",
            &bs,
            &loc,
            &tiers,
            precomputed.as_ref(),
            settings,
        )
        .await;
        assert!(cert.verified);
        assert_eq!(cert.report_sha256.len(), 64);
        assert!(cert.certificate_id.starts_with("L4-"));

        let fixture_png = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("tests")
            .join("fixtures")
            .join("sample_house_2story.png");
        let png_bytes = std::fs::read(&fixture_png)
            .unwrap_or_else(|_| BASE64_STD.decode(crate::ollama_provisioner::PROBE_TINY_PNG_B64).unwrap());
        let data_url = format!("data:image/png;base64,{}", BASE64_STD.encode(&png_bytes));

        let req = ExcelReportRequest {
            estimate_id: "est_inline_golden".into(),
            active_tier: "medium".into(),
            building_summary: bs,
            location: loc,
            tiers,
            build_spec_applied: None,
            diagram: Some(json!({
                "filename": "sample_house_2story.png",
                "format": "png",
                "page_count": 1,
                "selected_page": 1,
                "preview_data_url": data_url,
                "room_schedule": [
                    {
                        "code": "RM-101",
                        "name": "Living Room",
                        "floor_level": 1,
                        "zone_type": "living",
                        "approx_sqft": 320.0
                    }
                ]
            })),
            benchmark_comparison: Some(json!({
                "benchmark_year": 2026,
                "region_label": "Austin, TX",
                "benchmark_source": "BuilderCost Regional Cost Benchmark",
                "hard_cost_low_psf": 145.0,
                "hard_cost_high_psf": 265.0,
                "benchmark_total_low_usd": 348000.0,
                "benchmark_total_high_usd": 636000.0,
                "status": "calibrated",
                "five_phase_breakdown": [
                    {
                        "phase": "Site Work, Foundation & Structural Shell",
                        "low_usd": 85000.0,
                        "medium_usd": 100000.0,
                        "high_usd": 125000.0,
                        "share_of_total_pct": 100.0
                    }
                ]
            })),
            rl_learning: Some(json!({
                "arm_id": "schema_2stage",
                "reward": 0.92
            })),
        };

        let xlsx_bytes = build_certified_excel_workbook(&req, &cert).unwrap();
        assert_eq!(&xlsx_bytes[..2], b"PK");

        let entries = unzip_entries(&xlsx_bytes);
        let wb_xml = String::from_utf8(entries["xl/workbook.xml"].clone()).unwrap();
        let mut last_pos = 0_usize;
        for name in EXPECTED_SHEET_NAMES {
            let escaped = name.replace('&', "&amp;");
            let pos = wb_xml
                .find(name)
                .or_else(|| wb_xml.find(&escaped))
                .unwrap_or_else(|| panic!("Missing sheet '{name}' in workbook.xml"));
            assert!(
                pos >= last_pos,
                "Worksheet '{name}' out of expected executive order"
            );
            last_pos = pos;
        }

        let sheet1 = String::from_utf8(entries["xl/worksheets/sheet1.xml"].clone()).unwrap();
        assert!(sheet1.contains("LOW Estimate'!J12"));
        assert!(
            sheet1.contains("Materials &amp; Permits'!I")
                || sheet1.contains("Materials & Permits'!I")
        );
        assert!(sheet1.contains("Trade Labor'!F"));

        let sheet2 = String::from_utf8(entries["xl/worksheets/sheet2.xml"].clone()).unwrap();
        assert!(sheet2.contains("ROUND(ROUND(G10*H10,2)*$K$5,2)"));
        assert!(sheet2.contains("SUM(J10:J11)"));

        let shared_strings = entries
            .get("xl/sharedStrings.xml")
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();
        assert!(
            shared_strings.contains("' =1+1"),
            "Expected CWE-1236 neutralized leading-whitespace formula in sharedStrings.xml"
        );
        assert!(
            shared_strings.contains("'\n=cmd|'/c calc'!A0"),
            "Expected CWE-1236 neutralized newline formula in sharedStrings.xml"
        );

        let png_entry = entries
            .iter()
            .find(|(k, _)| k.starts_with("xl/media/") && k.ends_with(".png"))
            .map(|(_, v)| v)
            .expect("Expected embedded PNG image in xl/media/*.png");
        assert_eq!(
            &png_entry[..8],
            [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'].as_slice(),
            "Embedded xl/media image must have valid PNG magic bytes"
        );
    }
}
