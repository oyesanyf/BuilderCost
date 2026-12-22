//! Diagram upload, validation, multi-page PDF rasterization (`hayro` + `pdf-extract` / `lopdf`),
//! quality inspection/enhancement, permit spec parsing, and street address extraction.
//! Mirrors `backend/app/diagram_loader.py` line-by-line.

use std::io::Cursor;
use std::path::Path;
use std::sync::OnceLock;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE as VELLO_WHITE;
use hayro::vello_cpu::peniko::ImageAlphaType;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use image::codecs::png::{CompressionType, FilterType as PngFilterType, PngEncoder};
use image::imageops::{self, FilterType};
use image::{DynamicImage, GrayImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits, Luma, Rgb, RgbImage};
use regex::Regex;

use crate::estimator::round_dp;
use crate::parallel::map_multiprocess;
use crate::schemas::{DiagramInspectResponse, ImageQualityReport, PermitSpecsDetected};

pub const MAX_DIAGRAM_BYTES: usize = 50 * 1024 * 1024; // 50 MB (supports full multi-page permit sets)
pub const MAX_IMAGE_PIXELS: u64 = 40_000_000; // Decompression bomb protection (SPEC Section 4.4)
pub const MAX_PDF_SCAN_PAGES: usize = 25;
pub const VISION_MAX_EDGE: u32 = 1400;
pub const OLLAMA_VISION_MAX_EDGE: u32 = 768;
pub const PREVIEW_MAX_EDGE: u32 = 1040;
pub const PDF_RENDER_DPI: u32 = 145;

#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct DiagramLoaderError {
    pub message: String,
    pub error_code: String,
    pub status_code: u16,
}

impl DiagramLoaderError {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            error_code: "INVALID_DIAGRAM_FILE".to_string(),
            status_code: 400,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LoadedDiagram {
    pub filename: String,
    pub format: String,
    pub page_count: usize,
    pub vision_png_bytes: Vec<u8>,
    pub vision_base64: String,
    pub preview_data_url: String,
    pub pdf_text: String,
    pub width: u32,
    pub height: u32,
    pub selected_page: usize,
    pub fast_vision_base64: String,
    pub image_quality: Option<ImageQualityReport>,
    pub detected_address: Option<String>,
    pub permit_specs: Option<PermitSpecsDetected>,
    pub preview_image: Option<RgbImage>,
}

pub fn to_inspect_response(loaded: &LoadedDiagram) -> DiagramInspectResponse {
    DiagramInspectResponse {
        filename: loaded.filename.clone(),
        format: loaded.format.clone(),
        page_count: loaded.page_count,
        selected_page: loaded.selected_page,
        preview_data_url: loaded.preview_data_url.clone(),
        image_quality: loaded.image_quality.clone().unwrap_or_default(),
        detected_address: loaded.detected_address.clone(),
        permit_specs: loaded.permit_specs.clone(),
    }
}

// ---------------------------------------------------------------------------
// Regex Patterns (US / International Residential Addresses & Permit Specs)
// ---------------------------------------------------------------------------

const US_STREET_TYPES: &str = concat!(
    r"ST\.?|STREET|AVE\.?|AVENUE|RD\.?|ROAD|DR\.?|DRIVE|LN\.?|LANE|CT\.?|COURT|",
    r"BLVD\.?|BOULEVARD|PL\.?|PLACE|WAY|CIR\.?|CIRCLE|PKWY\.?|PARKWAY|TER\.?|TERRACE|TRL\.?|TRAIL"
);

const US_STATE_RE: &str = concat!(
    r"AL|AK|AZ|AR|CA|CO|CT|DE|FL|GA|HI|ID|IL|IN|IA|KS|KY|LA|ME|MD|MA|MI|MN|MS|MO|MT|NE|NV|NH|NJ|NM|NY|",
    r"NC|ND|OH|OK|OR|PA|RI|SC|SD|TN|TX|UT|VT|VA|WA|WV|WI|WY|DC|",
    r"ALABAMA|ALASKA|ARIZONA|ARKANSAS|CALIFORNIA|COLORADO|CONNECTICUT|DELAWARE|FLORIDA|GEORGIA|HAWAII|",
    r"IDAHO|ILLINOIS|INDIANA|IOWA|KANSAS|KENTUCKY|LOUISIANA|MAINE|MARYLAND|MASSACHUSETTS|MICHIGAN|",
    r"MINNESOTA|MISSISSIPPI|MISSOURI|MONTANA|NEBRASKA|NEVADA|NEW\s+HAMPSHIRE|NEW\s+JERSEY|NEW\s+MEXICO|",
    r"NEW\s+YORK|NORTH\s+CAROLINA|NORTH\s+DAKOTA|OHIO|OKLAHOMA|OREGON|PENNSYLVANIA|RHODE\s+ISLAND|",
    r"SOUTH\s+CAROLINA|SOUTH\s+DAKOTA|TENNESSEE|TEXAS|UTAH|VERMONT|VIRGINIA|WASHINGTON|WEST\s+VIRGINIA|",
    r"WISCONSIN|WYOMING"
);

fn address_us_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let pat = format!(
            r"(?i)\b(\d{{1,6}}\s+[A-Za-z0-9][A-Za-z0-9\s\.\-\']{{2,38}}?\s+(?:{US_STREET_TYPES})[\.,]?(?:\s+|\s*,\s*)[A-Za-z][A-Za-z\s\.\-\']{{1,26}}?(?:\s*,\s*|\s+)(?:{US_STATE_RE})\.?\s+\d{{5}}(?:-\d{{4}})?)\b"
        );
        Regex::new(&pat).expect("valid US address regex")
    })
}

fn address_intl_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)\b((?:Plot|No\.?|House)?\s*\d{1,5}[A-Za-z]?\s+[A-Za-z0-9][A-Za-z0-9\s\.\-\']{3,42}?\s+(?:Street|St|Road|Rd|Avenue|Ave|Close|Crescent|Way|Lane|Drive|Estate|Phase\s+\d)\s*,\s*[A-Za-z][A-Za-z\s\-]{2,30}(?:,\s*[A-Za-z\s0-9\-]{2,25})?)\b",
        )
        .expect("valid intl address regex")
    })
}

fn collapse_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn format_thousands(n: i64) -> String {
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

pub fn extract_permit_specs_from_text(full_text: &str) -> PermitSpecsDetected {
    if full_text.trim().len() < 20 {
        return PermitSpecsDetected::default();
    }

    let low = collapse_whitespace(&full_text.to_lowercase());
    let mut drivers: Vec<String> = Vec::new();

    let has_sprinkler = ["nfpa 13d", "nfpa-13d", "fire sprinkler", "automatic sprinkler", "residential sprinkler"]
        .iter()
        .any(|k| low.contains(k));
    if has_sprinkler {
        drivers.push("Mandatory NFPA 13D Automatic Residential Fire Sprinkler System".to_string());
    }

    let has_wssc = ["wssc", "public water", "water and sewer", "water & sewer", "sewer connection"]
        .iter()
        .any(|k| low.contains(k));
    if has_wssc {
        drivers.push("Public Water & Sewer Connection / WSSC Utility Tap Charges".to_string());
    }

    let has_geotech = [
        "geotechnical engineer",
        "soils engineer",
        "bearing capacity",
        "soil testing",
        "soil certification",
    ]
    .iter()
    .any(|k| low.contains(k));
    if has_geotech {
        drivers.push("Licensed Geotechnical Engineer Soil Testing & Footing Certification".to_string());
    }

    let has_brick = ["brick veneer", "4\" brick", "4-inch brick", "masonry veneer", "steel lintel"]
        .iter()
        .any(|k| low.contains(k));
    if has_brick {
        drivers.push("Front Brick Veneer Facade on Concrete Ledge with Steel Lintels".to_string());
    }

    let has_basement = [
        "lower level plan",
        "finished basement",
        "basement wall",
        "drain tile",
        "sump pump",
        "8\" conc",
        "10\" conc",
    ]
    .iter()
    .any(|k| low.contains(k));
    if has_basement {
        drivers.push("Poured Concrete Basement / Lower-Level Walls, Waterproofing & Drain Tile".to_string());
    }

    static RE_UPPER: OnceLock<Regex> = OnceLock::new();
    static RE_LOWER: OnceLock<Regex> = OnceLock::new();
    static RE_TOTAL: OnceLock<Regex> = OnceLock::new();
    static RE_DIST: OnceLock<Regex> = OnceLock::new();

    let re_upper = RE_UPPER.get_or_init(|| {
        Regex::new(r"(?:upper|main|first)\s+(?:level|floor)[^0-9]{0,25}([1-9],?\d{2,3})\s*(?:sq\.?\s*ft|sf\b)").unwrap()
    });
    let re_lower = RE_LOWER.get_or_init(|| {
        Regex::new(r"(?:lower\s+level|finished\s+basement|basement)[^0-9]{0,25}([1-9],?\d{2,3})\s*(?:sq\.?\s*ft|sf\b)").unwrap()
    });
    let re_total = RE_TOTAL.get_or_init(|| {
        Regex::new(r"(?:total\s+(?:finished|living|conditioned|gross|building)\s*(?:area|sq\.?\s*ft)?|total\s+area)[^0-9]{0,20}([1-9],?\d{3})\s*(?:sq\.?\s*ft|sf\b)").unwrap()
    });
    let re_dist = RE_DIST.get_or_init(|| {
        Regex::new(r"(?:disturbed\s+area|area\s+of\s+disturbance)[^0-9]{0,20}([1-9],?\d{3,4})\s*(?:sq\.?\s*ft|sf\b)").unwrap()
    });

    let upper_sf = re_upper
        .captures(&low)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().replace(',', "").parse::<f64>().ok());

    let lower_sf = re_lower
        .captures(&low)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().replace(',', "").parse::<f64>().ok());

    let total_sf = re_total
        .captures(&low)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().replace(',', "").parse::<f64>().ok())
        .or_else(|| match (upper_sf, lower_sf) {
            (Some(u), Some(l)) if u > 0.0 && l > 0.0 => Some(round_dp(u + l, 1)),
            _ => None,
        });

    let disturbed_sf = re_dist
        .captures(&low)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().replace(',', "").parse::<f64>().ok());
    if let Some(dist) = disturbed_sf {
        drivers.push(format!(
            "Site Clearing & Sediment Control ({} sq ft disturbed area)",
            format_thousands(dist as i64)
        ));
    }

    PermitSpecsDetected {
        detected_sqft: total_sf,
        upper_sqft: upper_sf,
        lower_sqft: lower_sf,
        disturbed_area_sqft: disturbed_sf,
        has_fire_sprinkler_nfpa13d: has_sprinkler,
        has_wssc_or_public_utility_tap: has_wssc,
        has_geotech_certification: has_geotech,
        has_brick_veneer: has_brick,
        has_finished_basement: has_basement,
        detected_drivers: drivers,
    }
}

pub fn extract_residential_address_from_text(raw_text: &str) -> Option<String> {
    if raw_text.trim().len() < 10 {
        return None;
    }

    let lines: Vec<String> = raw_text
        .lines()
        .map(collapse_whitespace)
        .filter(|ln| !ln.is_empty())
        .collect();
    let joined_lines = lines.join(" ");

    static COMMA_RE: OnceLock<Regex> = OnceLock::new();
    let comma_re = COMMA_RE.get_or_init(|| Regex::new(r"\s*,\s*").unwrap());

    for candidate_blob in [&joined_lines, raw_text] {
        if let Some(caps) = address_us_re().captures(candidate_blob) {
            if let Some(m) = caps.get(1) {
                let collapsed = collapse_whitespace(m.as_str());
                let addr = comma_re
                    .replace_all(&collapsed, ", ")
                    .trim_matches(&[' ', ',', '.', '-'][..])
                    .to_string();
                let addr_low = addr.to_lowercase();
                if !["license", "expiration", "www.", "http", "copyright"]
                    .iter()
                    .any(|bad| addr_low.contains(bad))
                {
                    return Some(addr);
                }
            }
        }
    }

    if let Some(caps) = address_intl_re().captures(&joined_lines) {
        if let Some(m) = caps.get(1) {
            let addr = collapse_whitespace(m.as_str())
                .trim_matches(&[' ', ',', '.', '-'][..])
                .to_string();
            let addr_low = addr.to_lowercase();
            if !["license", "expiration", "www.", "http"]
                .iter()
                .any(|bad| addr_low.contains(bad))
            {
                return Some(addr);
            }
        }
    }

    None
}

// ---------------------------------------------------------------------------
// Image Quality Assessment & Auto-Enhancement
// ---------------------------------------------------------------------------

fn rgb_to_gray_luma(img: &RgbImage) -> GrayImage {
    let (w, h) = img.dimensions();
    let mut out = GrayImage::new(w, h);
    for (p_in, p_out) in img.pixels().zip(out.pixels_mut()) {
        // Matches PIL .convert("L") ITU-R 601-2 luma weights
        let luma = ((299_u32 * u32::from(p_in[0])
            + 587_u32 * u32::from(p_in[1])
            + 114_u32 * u32::from(p_in[2])
            + 500)
            / 1000)
            .min(255) as u8;
        *p_out = Luma([luma]);
    }
    out
}

fn gray_stddev(img: &GrayImage) -> f64 {
    let n = img.as_raw().len();
    if n == 0 {
        return 0.0;
    }
    let sum: f64 = img.as_raw().iter().map(|&v| f64::from(v)).sum();
    let mean = sum / (n as f64);
    let var: f64 = img
        .as_raw()
        .iter()
        .map(|&v| {
            let d = f64::from(v) - mean;
            d * d
        })
        .sum::<f64>()
        / (n as f64);
    var.sqrt()
}

fn laplacian_stddev(gray: &GrayImage) -> f64 {
    let (w, h) = gray.dimensions();
    if w < 3 || h < 3 {
        return 0.0;
    }
    let mut filtered = GrayImage::new(w, h);
    let w_i = w as i32;
    let h_i = h as i32;
    for y in 0..h_i {
        for x in 0..w_i {
            // Border pixels match PIL edge handling conservatively (clamp indices)
            let mut acc: i32 = 0;
            for ky in -1..=1 {
                let py = (y + ky).clamp(0, h_i - 1) as u32;
                for kx in -1..=1 {
                    let px = (x + kx).clamp(0, w_i - 1) as u32;
                    let val = i32::from(gray.get_pixel(px, py)[0]);
                    if kx == 0 && ky == 0 {
                        acc += 8 * val;
                    } else {
                        acc -= val;
                    }
                }
            }
            let clamped = acc.clamp(0, 255) as u8;
            filtered.put_pixel(x as u32, y as u32, Luma([clamped]));
        }
    }
    gray_stddev(&filtered)
}

fn resize_gray_max_edge(img: &GrayImage, max_edge: u32) -> GrayImage {
    let (w, h) = img.dimensions();
    let longest = w.max(h);
    if longest <= max_edge {
        return img.clone();
    }
    let scale = f64::from(max_edge) / f64::from(longest);
    let nw = ((f64::from(w) * scale).round() as u32).max(1);
    let nh = ((f64::from(h) * scale).round() as u32).max(1);
    imageops::resize(img, nw, nh, FilterType::Lanczos3)
}

pub fn resize_max_edge(img: &RgbImage, max_edge: u32) -> RgbImage {
    let (w, h) = img.dimensions();
    let longest = w.max(h);
    if longest <= max_edge {
        return img.clone();
    }
    let scale = f64::from(max_edge) / f64::from(longest);
    let nw = ((f64::from(w) * scale).round() as u32).max(1);
    let nh = ((f64::from(h) * scale).round() as u32).max(1);
    imageops::resize(img, nw, nh, FilterType::Lanczos3)
}

fn score_image_quality(img: &RgbImage) -> (f64, f64, f64, &'static str) {
    let (w, h) = img.dimensions();
    let max_edge = w.max(h) as f64;
    let min_edge = w.min(h) as f64;
    let res_score = ((max_edge / 1200.0) * 65.0 + (min_edge / 700.0) * 35.0).min(100.0);

    let mut sample = rgb_to_gray_luma(img);
    if sample.width().max(sample.height()) > 720 {
        sample = resize_gray_max_edge(&sample, 720);
    }

    let mut hist = [0_usize; 256];
    for &px in sample.as_raw() {
        hist[usize::from(px)] += 1;
    }
    let total_px = sample.as_raw().len().max(1);
    let mut cum = 0_usize;
    let mut p5 = 0_usize;
    let mut p95 = 255_usize;
    let mut found_p5 = false;
    for (lvl, &cnt) in hist.iter().enumerate() {
        cum += cnt;
        let frac = (cum as f64) / (total_px as f64);
        if !found_p5 && frac >= 0.03 {
            p5 = lvl;
            found_p5 = true;
        }
        if frac >= 0.97 {
            p95 = lvl;
            break;
        }
    }
    let dyn_range = p95.saturating_sub(p5) as f64;
    let std_val = gray_stddev(&sample);
    let contrast_score = ((dyn_range / 210.0) * 65.0 + ((std_val / 48.0) * 35.0).min(35.0)).min(100.0);

    let edge_std = laplacian_stddev(&sample);
    let sharpness_score = ((edge_std / 28.0) * 100.0).min(100.0);

    let overall = round_dp(0.35 * res_score + 0.35 * contrast_score + 0.30 * sharpness_score, 1);
    let grade = if overall < 58.0 {
        "poor"
    } else if overall < 78.0 {
        "fair"
    } else {
        "good"
    };
    (
        overall,
        round_dp(contrast_score, 1),
        round_dp(sharpness_score, 1),
        grade,
    )
}

fn autocontrast_rgb_cutoff_1(img: &RgbImage) -> RgbImage {
    let total_px = (img.width() as usize) * (img.height() as usize);
    if total_px == 0 {
        return img.clone();
    }
    let cut = total_px / 100;
    let mut luts = [[0_u8; 256]; 3];

    for ch in 0..3 {
        let mut hist = [0_usize; 256];
        for px in img.pixels() {
            hist[usize::from(px[ch])] += 1;
        }
        let mut lo = 0_usize;
        let mut hi = 255_usize;
        let mut acc = 0_usize;
        for (i, &c) in hist.iter().enumerate() {
            acc += c;
            if acc > cut {
                lo = i;
                break;
            }
        }
        acc = 0;
        for (i, &c) in hist.iter().enumerate().rev() {
            acc += c;
            if acc > cut {
                hi = i;
                break;
            }
        }
        if hi <= lo {
            for (v, slot) in luts[ch].iter_mut().enumerate() {
                *slot = v as u8;
            }
        } else {
            let scale = 255.0 / ((hi - lo) as f64);
            for (v, slot) in luts[ch].iter_mut().enumerate() {
                let mapped = if v <= lo {
                    0
                } else if v >= hi {
                    255
                } else {
                    (((v - lo) as f64) * scale).round() as i32
                };
                *slot = mapped.clamp(0, 255) as u8;
            }
        }
    }

    let mut out = img.clone();
    for px in out.pixels_mut() {
        px[0] = luts[0][usize::from(px[0])];
        px[1] = luts[1][usize::from(px[1])];
        px[2] = luts[2][usize::from(px[2])];
    }
    out
}

fn enhance_contrast_rgb(img: &RgbImage, factor: f64) -> RgbImage {
    let px_count = (img.width() as usize) * (img.height() as usize);
    if px_count == 0 {
        return img.clone();
    }
    // PIL ImageEnhance.Contrast blends with solid mean-luma image
    let mut sum_luma = 0.0_f64;
    for px in img.pixels() {
        sum_luma += (299.0 * f64::from(px[0]) + 587.0 * f64::from(px[1]) + 114.0 * f64::from(px[2])) / 1000.0;
    }
    let mean = sum_luma / (px_count as f64);

    let mut out = img.clone();
    for px in out.pixels_mut() {
        for c in 0..3 {
            let v = mean + factor * (f64::from(px[c]) - mean);
            px[c] = v.round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn darken_faint_blueprint_lines(img: &RgbImage) -> RgbImage {
    let mut lut = [0_u8; 256];
    for (v, slot) in lut.iter_mut().enumerate() {
        *slot = if v >= 238 {
            255
        } else if v >= 130 {
            let mapped = (130.0 + ((v - 130) as f64) * 0.78).round() as i32;
            mapped.clamp(0, 255) as u8
        } else {
            let mapped = ((v as f64) * 0.85).round() as i32;
            mapped.clamp(0, 255) as u8
        };
    }

    let mut out = img.clone();
    for px in out.pixels_mut() {
        px[0] = lut[usize::from(px[0])];
        px[1] = lut[usize::from(px[1])];
        px[2] = lut[usize::from(px[2])];
    }
    out
}

fn unsharp_mask_rgb(img: &RgbImage, radius: f32, percent: i32, threshold: i32) -> RgbImage {
    let blurred = imageops::blur(img, radius);
    let mut out = img.clone();
    let scale = (percent as f64) / 100.0;
    for (p_out, p_blur) in out.pixels_mut().zip(blurred.pixels()) {
        for c in 0..3 {
            let orig = i32::from(p_out[c]);
            let bl = i32::from(p_blur[c]);
            let diff = orig - bl;
            if diff.abs() >= threshold {
                let sharpened = (f64::from(orig) + f64::from(diff) * scale).round() as i32;
                p_out[c] = sharpened.clamp(0, 255) as u8;
            }
        }
    }
    out
}

pub fn assess_and_enhance_diagram(base_rgb: &RgbImage) -> (RgbImage, ImageQualityReport) {
    let (score_before, contrast_b, sharp_b, grade_before) = score_image_quality(base_rgb);
    let (w, h) = base_rgb.dimensions();
    let mut enhancements: Vec<String> = Vec::new();
    let mut out = base_rgb.clone();

    let needs_upscale = w.max(h) < 1200;
    let needs_contrast = contrast_b < 72.0 || grade_before == "poor" || grade_before == "fair";
    let needs_sharpen = sharp_b < 70.0 || grade_before == "poor" || grade_before == "fair";

    if needs_upscale {
        let longest = w.max(h).max(1);
        let target_edge = (longest * 2).clamp(1280, 1600);
        let scale = f64::from(target_edge) / f64::from(longest);
        let nw = ((f64::from(w) * scale).round() as u32).max(1);
        let nh = ((f64::from(h) * scale).round() as u32).max(1);
        out = imageops::resize(&out, nw, nh, FilterType::Lanczos3);
        enhancements.push(format!("upscaled_{w}x{h}_to_{nw}x{nh}"));
    }

    if grade_before == "poor" {
        out = imageproc::filter::median_filter(&out, 1, 1);
        enhancements.push("denoise_speckle_filter".to_string());
    }

    if needs_contrast {
        out = autocontrast_rgb_cutoff_1(&out);
        out = enhance_contrast_rgb(&out, 1.22);
        out = darken_faint_blueprint_lines(&out);
        enhancements.push("auto_contrast_and_cad_line_boost".to_string());
    }

    if needs_sharpen {
        out = unsharp_mask_rgb(&out, 1.6, 170, 2);
        enhancements.push("unsharp_mask_sharpen".to_string());
    }

    let (score_after, contrast_a, sharp_a, grade_after) = if !enhancements.is_empty() {
        let (sa, ca, sha, ga) = score_image_quality(&out);
        if sa < score_before - 2.0 {
            out = base_rgb.clone();
            enhancements.clear();
            (score_before, contrast_b, sharp_b, grade_before)
        } else {
            (sa, ca, sha, ga)
        }
    } else {
        (score_before, contrast_b, sharp_b, grade_before)
    };

    let report = ImageQualityReport {
        quality_score_before: score_before,
        quality_score_after: score_after,
        quality_grade_before: grade_before.to_string(),
        quality_grade_after: grade_after.to_string(),
        resolution_px: format!("{}x{}", out.width(), out.height()),
        contrast_score: contrast_a,
        sharpness_score: sharp_a,
        was_enhanced: !enhancements.is_empty(),
        enhancements_applied: enhancements,
    };

    (out, report)
}

// ---------------------------------------------------------------------------
// PDF Scoring & Text/Image Helpers
// ---------------------------------------------------------------------------

pub fn score_pdf_page_for_floorplan(page_idx: usize, raw_text: &str) -> i32 {
    let t = collapse_whitespace(&raw_text.to_uppercase());
    let mut score = 0;
    if [
        "FLOOR PLAN",
        "LOWER LEVEL PLAN",
        "UPPER LEVEL PLAN",
        "FIRST FLOOR",
        "GROUND FLOOR",
        "MAIN LEVEL PLAN",
        "SECOND FLOOR PLAN",
    ]
    .iter()
    .any(|k| t.contains(k))
    {
        score += 120;
    }
    if ["BEDROOM", "KITCHEN", "LIVING", "BATH", "GARAGE"]
        .iter()
        .any(|k| t.contains(k))
    {
        score += 35;
    }
    if [
        "FOUNDATION PLAN",
        "FLOOR FRAMING PLAN",
        "ROOF PLAN",
        "ELEVATION PLAN",
    ]
    .iter()
    .any(|k| t.contains(k))
    {
        score += 25;
    }
    if [
        "COVER SHEET",
        "A00",
        "GENERAL NOTES",
        "CODE NOTES",
        "GEOTECHNICAL ENGINEER",
    ]
    .iter()
    .any(|k| t.contains(k))
    {
        score -= 40;
    }
    if t.len() > 4500 {
        score -= 30;
    }
    if page_idx == 0 {
        score += 5;
    }
    score
}

fn extract_pdf_texts_with_fallback(data: &[u8], page_count: usize) -> Vec<(usize, String)> {
    let scan_limit = page_count.min(MAX_PDF_SCAN_PAGES);
    if scan_limit == 0 {
        return Vec::new();
    }

    // Primary: `pdf-extract` per page wrapped in `catch_unwind` against malformed MediaBoxes.
    if let Ok(Ok(pages)) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pdf_extract::extract_text_from_mem_by_pages(data)
    })) {
        if !pages.is_empty() {
            return (0..scan_limit)
                .map(|idx| {
                    let txt = pages
                        .get(idx)
                        .map(|s| s.trim().to_string())
                        .unwrap_or_default();
                    (idx, txt)
                })
                .collect();
        }
    }

    // Fallback: `lopdf` page-by-page parallel extraction.
    if let Ok(doc) = lopdf::Document::load_mem(data) {
        let mut page_nums: Vec<u32> = doc.get_pages().keys().copied().collect();
        page_nums.sort_unstable();
        page_nums.truncate(scan_limit);

        let indices: Vec<(usize, u32)> = page_nums.into_iter().enumerate().collect();
        let mut extracted = map_multiprocess(indices, 6, |(idx, pnum)| {
            let txt = doc
                .extract_text(&[pnum])
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            (idx, txt)
        });
        extracted.sort_by_key(|(idx, _)| *idx);
        if !extracted.is_empty() {
            return extracted;
        }
    }

    (0..scan_limit).map(|idx| (idx, String::new())).collect()
}

fn detect_magic_format(data: &[u8]) -> Option<&'static str> {
    if data.len() >= 8 && data[..8] == [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'] {
        return Some("png");
    }
    if data.len() >= 3 && data[..3] == [0xff, 0xd8, 0xff] {
        return Some("jpg");
    }
    if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return Some("webp");
    }
    if data.len() >= 5 && &data[..5] == b"%PDF-" {
        return Some("pdf");
    }
    None
}

fn dynamic_image_to_rgb_white_bg(img: DynamicImage) -> RgbImage {
    match img {
        DynamicImage::ImageRgb8(rgb) => rgb,
        other => {
            let rgba = other.to_rgba8();
            let (w, h) = rgba.dimensions();
            let mut rgb = RgbImage::new(w, h);
            for (p_in, p_out) in rgba.pixels().zip(rgb.pixels_mut()) {
                let a = u16::from(p_in[3]);
                if a == 255 {
                    *p_out = Rgb([p_in[0], p_in[1], p_in[2]]);
                } else if a == 0 {
                    *p_out = Rgb([255, 255, 255]);
                } else {
                    let inv = 255 - a;
                    let r = ((u16::from(p_in[0]) * a + 255 * inv) / 255) as u8;
                    let g = ((u16::from(p_in[1]) * a + 255 * inv) / 255) as u8;
                    let b = ((u16::from(p_in[2]) * a + 255 * inv) / 255) as u8;
                    *p_out = Rgb([r, g, b]);
                }
            }
            rgb
        }
    }
}

pub fn encode_png(img: &RgbImage) -> Result<Vec<u8>, DiagramLoaderError> {
    let mut buf = Vec::new();
    let encoder = PngEncoder::new_with_quality(&mut buf, CompressionType::Default, PngFilterType::Adaptive);
    encoder
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| DiagramLoaderError::invalid(format!("Failed to encode PNG diagram: {e}")))?;
    Ok(buf)
}

pub fn load_diagram_bytes(filename: &str, data: &[u8]) -> Result<LoadedDiagram, DiagramLoaderError> {
    let safe_name = Path::new(if filename.trim().is_empty() {
        "diagram"
    } else {
        filename
    })
    .file_name()
    .and_then(|s| s.to_str())
    .unwrap_or("diagram")
    .to_string();

    let ext = Path::new(&safe_name)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| format!(".{}", s.to_lowercase()))
        .unwrap_or_default();

    let expected_fmt = match ext.as_str() {
        ".png" => "png",
        ".jpg" | ".jpeg" => "jpg",
        ".webp" => "webp",
        ".pdf" => "pdf",
        _ => {
            return Err(DiagramLoaderError::invalid(format!(
                "Unsupported diagram extension '{ext}'. Allowed: .png, .jpg, .jpeg, .webp, .pdf."
            )));
        }
    };

    if data.is_empty() {
        return Err(DiagramLoaderError::invalid("Uploaded diagram file is empty."));
    }
    if data.len() > MAX_DIAGRAM_BYTES {
        return Err(DiagramLoaderError::invalid(format!(
            "Diagram file exceeds maximum size of {} MB.",
            MAX_DIAGRAM_BYTES / (1024 * 1024)
        )));
    }

    let actual_fmt = detect_magic_format(data);
    if actual_fmt != Some(expected_fmt) {
        return Err(DiagramLoaderError::invalid(format!(
            "File content magic bytes ({}) do not match '{ext}' extension.",
            actual_fmt.unwrap_or("unknown")
        )));
    }

    let mut pdf_text = String::new();
    let mut detected_address: Option<String> = None;
    let mut permit_specs: Option<PermitSpecsDetected> = None;
    let page_count: usize;
    let mut selected_page: usize = 1;
    let base_rgb: RgbImage;

    if expected_fmt == "pdf" {
        let pdf = Pdf::new(data.to_vec()).map_err(|e| {
            DiagramLoaderError::invalid(format!("Failed to parse or rasterize PDF diagram: {e}"))
        })?;
        let pages = pdf.pages();
        page_count = pages.len();
        if page_count < 1 {
            return Err(DiagramLoaderError::invalid("Uploaded PDF contains zero pages."));
        }

        let mut page_texts = extract_pdf_texts_with_fallback(data, page_count);
        page_texts.sort_by_key(|(idx, _)| *idx);

        let mut best_idx = 0_usize;
        let mut best_score = -10_000_i32;
        for (idx, txt) in &page_texts {
            let sc = score_pdf_page_for_floorplan(*idx, txt);
            if sc > best_score {
                best_score = sc;
                best_idx = *idx;
            }
        }
        selected_page = best_idx + 1;

        let best_text = page_texts
            .iter()
            .find(|(idx, _)| *idx == best_idx)
            .map(|(_, t)| t.clone())
            .unwrap_or_default();

        let mut prioritized: Vec<&str> = Vec::with_capacity(page_texts.len());
        prioritized.push(&best_text);
        for (idx, txt) in &page_texts {
            if *idx != best_idx {
                prioritized.push(txt);
            }
        }
        for sheet_txt in &prioritized {
            if let Some(addr) = extract_residential_address_from_text(sheet_txt) {
                detected_address = Some(addr);
                break;
            }
        }

        let all_sheets_joined = page_texts
            .iter()
            .filter(|(_, t)| !t.is_empty())
            .map(|(_, t)| t.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        permit_specs = Some(extract_permit_specs_from_text(&all_sheets_joined));

        let target_page = pages.get(best_idx).ok_or_else(|| {
            DiagramLoaderError::invalid("Selected PDF page index out of bounds.")
        })?;
        let (pw_pt, ph_pt) = target_page.render_dimensions();
        let max_pt = f64::from(pw_pt).max(f64::from(ph_pt)).max(1.0);
        let safe_scale = ((f64::from(PDF_RENDER_DPI) / 72.0).min(2600.0 / max_pt)).max(0.5);
        // Match pypdfium2's half-away-from-zero rounding (`612 * 145 / 72 = 1232.5 -> 1233`)
        // instead of hayro's truncation/ties-even rounding (`1232.5 -> 1232`).
        let target_w = (f64::from(pw_pt) * safe_scale).round().max(1.0);
        let target_h = (f64::from(ph_pt) * safe_scale).round().max(1.0);
        let x_scale = ((target_w + 0.001) / f64::from(pw_pt.max(1.0))) as f32;
        let y_scale = ((target_h + 0.001) / f64::from(ph_pt.max(1.0))) as f32;

        let cache = RenderCache::new();
        let pixmap = hayro::render(
            target_page,
            &cache,
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale,
                y_scale,
                bg_color: VELLO_WHITE,
            },
        );
        let pw = u32::from(pixmap.width());
        let ph = u32::from(pixmap.height());
        if pw < 16 || ph < 16 {
            return Err(DiagramLoaderError::invalid(
                "Rendered PDF page dimensions are too small (minimum 16x16).",
            ));
        }
        let rgba_bytes = pixmap.take_rgba8(ImageAlphaType::Alpha);
        let mut rgb = RgbImage::new(pw, ph);
        for (chunk, px_out) in rgba_bytes.as_chunks::<4>().0.iter().zip(rgb.pixels_mut()) {
            let a = u16::from(chunk[3]);
            if a == 255 {
                *px_out = Rgb([chunk[0], chunk[1], chunk[2]]);
            } else if a == 0 {
                *px_out = Rgb([255, 255, 255]);
            } else {
                let inv = 255 - a;
                *px_out = Rgb([
                    ((u16::from(chunk[0]) * a + 255 * inv) / 255) as u8,
                    ((u16::from(chunk[1]) * a + 255 * inv) / 255) as u8,
                    ((u16::from(chunk[2]) * a + 255 * inv) / 255) as u8,
                ]);
            }
        }
        base_rgb = rgb;

        let per_page_budget = (2200 / page_texts.len().max(1)).max(180);
        let mut extracted_chunks = vec![format!(
            "[Selected Primary Drawing Sheet: Page {selected_page} of {page_count}]"
        )];
        let mut ordered_pages: Vec<(usize, &str)> = vec![(best_idx, &best_text)];
        for (idx, txt) in &page_texts {
            if *idx != best_idx {
                ordered_pages.push((*idx, txt.as_str()));
            }
        }
        for (pos, (idx, txt)) in ordered_pages.into_iter().enumerate() {
            if !txt.is_empty() {
                let compact = collapse_whitespace(txt);
                let budget = if pos == 0 { 700 } else { per_page_budget };
                let snippet: String = compact.chars().take(budget).collect();
                extracted_chunks.push(format!("[Page {}] {snippet}", idx + 1));
            }
        }
        pdf_text = extracted_chunks.join("\n\n").chars().take(2800).collect();
    } else {
        page_count = 1;
        let img_fmt = match expected_fmt {
            "png" => ImageFormat::Png,
            "jpg" => ImageFormat::Jpeg,
            "webp" => ImageFormat::WebP,
            _ => unreachable!(),
        };

        let mut limits = Limits::default();
        limits.max_alloc = Some(MAX_IMAGE_PIXELS * 4 + 16 * 1024 * 1024);

        let mut dim_reader = ImageReader::with_format(Cursor::new(data), img_fmt);
        dim_reader.limits(limits.clone());
        let (dw, dh) = dim_reader.into_dimensions().map_err(|e| {
            DiagramLoaderError::invalid(format!("Corrupt or unreadable image diagram: {e}"))
        })?;
        if u64::from(dw) * u64::from(dh) > MAX_IMAGE_PIXELS {
            return Err(DiagramLoaderError::invalid(format!(
                "Diagram image pixel count ({}x{}) exceeds maximum of {} pixels.",
                dw, dh, MAX_IMAGE_PIXELS
            )));
        }
        if dw < 16 || dh < 16 {
            return Err(DiagramLoaderError::invalid(
                "Diagram image dimensions are too small (minimum 16x16).",
            ));
        }

        let mut reader = ImageReader::with_format(Cursor::new(data), img_fmt);
        reader.limits(limits);
        let mut decoder = reader.into_decoder().map_err(|e| {
            DiagramLoaderError::invalid(format!("Corrupt or unreadable image diagram: {e}"))
        })?;
        let orientation = decoder.orientation().ok();
        let mut dyn_img = DynamicImage::from_decoder(decoder).map_err(|e| {
            DiagramLoaderError::invalid(format!("Corrupt or unreadable image diagram: {e}"))
        })?;
        if let Some(orient) = orientation {
            dyn_img.apply_orientation(orient);
        }
        base_rgb = dynamic_image_to_rgb_white_bg(dyn_img);
    }

    let (enhanced_rgb, quality_report) = assess_and_enhance_diagram(&base_rgb);

    let vision_img = resize_max_edge(&enhanced_rgb, VISION_MAX_EDGE);
    let fast_vision_img = resize_max_edge(&enhanced_rgb, OLLAMA_VISION_MAX_EDGE);
    let preview_img = resize_max_edge(&enhanced_rgb, PREVIEW_MAX_EDGE);

    let vision_png = encode_png(&vision_img)?;
    let fast_vision_png = encode_png(&fast_vision_img)?;
    let preview_png = encode_png(&preview_img)?;

    let vision_base64 = BASE64_STD.encode(&vision_png);
    let fast_vision_base64 = BASE64_STD.encode(&fast_vision_png);
    let preview_data_url = format!("data:image/png;base64,{}", BASE64_STD.encode(&preview_png));

    Ok(LoadedDiagram {
        filename: safe_name,
        format: expected_fmt.to_string(),
        page_count,
        vision_png_bytes: vision_png,
        vision_base64,
        preview_data_url,
        pdf_text,
        width: vision_img.width(),
        height: vision_img.height(),
        selected_page,
        fast_vision_base64,
        image_quality: Some(quality_report),
        detected_address,
        permit_specs,
        preview_image: Some(preview_img),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture_path(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("tests")
            .join("fixtures")
            .join(name)
    }

    #[test]
    fn smoke_check_hayro_and_pdf_extract_on_sample_house_plan_pdf() {
        let bytes = std::fs::read(fixture_path("sample_house_plan.pdf")).unwrap();
        let loaded = load_diagram_bytes("sample_house_plan.pdf", &bytes).unwrap();
        assert_eq!(loaded.format, "pdf");
        assert!(loaded.page_count >= 1);
        assert!(loaded.width >= 100);
        assert!(loaded.height >= 100);
        assert!(!loaded.vision_png_bytes.is_empty());
        assert!(loaded.preview_data_url.starts_with("data:image/png;base64,"));
        assert!(
            !loaded.pdf_text.is_empty(),
            "expected extracted text from sample_house_plan.pdf"
        );
        let quality = loaded.image_quality.as_ref().unwrap();
        assert!(quality.quality_score_after > 0.0);
    }

    #[test]
    fn raster_fixtures_and_corrupt_fake_png_match_golden() {
        for fname in [
            "sample_house_2story.png",
            "sample_cottage_1story.jpg",
            "sample_modern_townhome.webp",
        ] {
            let bytes = std::fs::read(fixture_path(fname)).unwrap();
            let loaded = load_diagram_bytes(fname, &bytes).unwrap();
            assert_eq!(loaded.page_count, 1);
            assert!(loaded.width >= 16 && loaded.height >= 16);
            assert!(loaded.preview_image.is_some());
        }

        let bad_bytes = std::fs::read(fixture_path("corrupt_fake.png")).unwrap();
        let err = load_diagram_bytes("corrupt_fake.png", &bad_bytes).unwrap_err();
        assert_eq!(err.error_code, "INVALID_DIAGRAM_FILE");
        assert_eq!(err.status_code, 400);
        assert_eq!(
            err.message,
            "File content magic bytes (unknown) do not match '.png' extension."
        );
    }

    #[test]
    fn address_and_permit_specs_extraction() {
        let txt = "SITE PLAN\n742 Evergreen Terrace, Austin, TX 78701\nUpper Level: 1,211 sq ft\nLower Level: 1,080 sq ft\nNFPA 13D Automatic Residential Sprinkler\nGeotechnical Engineer Soil Certification";
        let addr = extract_residential_address_from_text(txt);
        assert_eq!(addr.as_deref(), Some("742 Evergreen Terrace, Austin, TX 78701"));
        let specs = extract_permit_specs_from_text(txt);
        assert_eq!(specs.upper_sqft, Some(1211.0));
        assert_eq!(specs.lower_sqft, Some(1080.0));
        assert_eq!(specs.detected_sqft, Some(2291.0));
        assert!(specs.has_fire_sprinkler_nfpa13d);
        assert!(specs.has_geotech_certification);
    }
}
