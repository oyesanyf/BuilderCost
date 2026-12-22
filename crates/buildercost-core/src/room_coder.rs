//! Architectural Room Coder & Annotated Floor-Plan Renderer.
//! Mirrors `backend/app/room_coder.py`: assigns deterministic architectural Room Codes
//! (`RM-101`, `RM-102`, `RM-201`, ...), detects enclosed rooms via 220x150 grayscale flood-fill
//! with an architectural grid fallback, reconciles room square footage, and renders high-contrast
//! pill badges + bottom legend strip using `imageproc` + `ab_glyph` with a pure-Rust 5x7
//! bitmap glyph fallback when system TTF fonts are unavailable.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::OnceLock;

use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use image::imageops::{self, FilterType};
use image::{GrayImage, Luma, Rgb, RgbImage};
use imageproc::drawing::{draw_filled_rect_mut, draw_line_segment_mut, draw_text_mut};
use imageproc::rect::Rect;
use regex::Regex;

use crate::diagram_loader::encode_png;
use crate::schemas::RoomCodeItem;

pub type RoomSchedule = Vec<RoomCodeItem>;

/// Floor-level badge accent colors: Floor 1 (Blue), Floor 2 (Teal), Floor 3+ (Purple)
fn floor_palette(floor_level: i64) -> ([u8; 3], [u8; 3]) {
    match floor_level {
        1 => ([29, 78, 216], [239, 246, 255]),   // Sapphire Blue border, Ice Blue fill
        2 => ([15, 118, 110], [240, 253, 250]),  // Emerald Teal border, Mint fill
        _ => ([109, 40, 217], [245, 243, 255]),  // Royal Indigo border, Lavender fill
    }
}

const ROOM_ZONE_RULES: &[(&[&str], &str, i64, f64)] = &[
    (
        &["master bedroom", "primary bedroom", "primary suite", "owner", "master suite"],
        "sleeping",
        2,
        1.45,
    ),
    (&["bedroom", "bed ", "guest room", "nursery"], "sleeping", 2, 1.05),
    (
        &["living", "great room", "family", "rec room", "recreation", "lounge"],
        "living",
        1,
        1.65,
    ),
    (&["kitchen", "pantry"], "kitchen", 1, 1.25),
    (&["dining", "breakfast", "nook", "dinette"], "dining", 1, 1.00),
    (&["garage", "carport"], "utility", 1, 1.55),
    (
        &["bath", "ensuite", "en-suite", "powder", "wc", "toilet", "restroom"],
        "wet_area",
        2,
        0.55,
    ),
    (
        &["laundry", "utility", "mechanical", "mech", "mudroom", "storage", "closet"],
        "utility",
        1,
        0.55,
    ),
    (
        &["foyer", "entry", "hall", "corridor", "lobby", "stair"],
        "circulation",
        1,
        0.65,
    ),
    (&["office", "study", "den", "library"], "living", 1, 0.90),
    (
        &["porch", "patio", "deck", "balcony", "veranda", "terrace", "driveway"],
        "exterior",
        1,
        0.70,
    ),
];

const DEFAULT_RESIDENTIAL_ROOMS: &[&str] = &[
    "Living / Great Room",
    "Kitchen & Nook",
    "Dining Room",
    "Primary Bedroom",
    "Bedroom 2",
    "Bedroom 3",
    "Primary Bathroom",
    "Full Hall Bath",
    "Utility / Laundry Room",
    "Entry Foyer & Porch",
];

/// Map a descriptive room name to a concise architectural short tag (`LR`, `DR`, `KT`, `MB`, etc.).
pub fn canonical_room_short_code(name: &str) -> &'static str {
    let low = name.to_lowercase();
    if low.contains("master bed") || low.contains("primary bed") || low.contains("primary suite") || low.contains("master suite") {
        "MB"
    } else if low.contains("bedroom") || low.contains("guest room") || low.contains("nursery") {
        "BR"
    } else if low.contains("living") || low.contains("great room") || low.contains("family") || low.contains("lounge") {
        "LR"
    } else if low.contains("dining") || low.contains("breakfast") || low.contains("nook") {
        "DR"
    } else if low.contains("kitchen") || low.contains("pantry") {
        "KT"
    } else if low.contains("bath") || low.contains("powder") || low.contains("wc") || low.contains("toilet") {
        "BA"
    } else if low.contains("garage") || low.contains("carport") {
        "GAR"
    } else if low.contains("laundry") || low.contains("utility") || low.contains("mechanical") || low.contains("mudroom") {
        "UTIL"
    } else if low.contains("foyer") || low.contains("entry") || low.contains("hall") || low.contains("corridor") {
        "HAL"
    } else if low.contains("office") || low.contains("study") || low.contains("den") || low.contains("library") {
        "OFF"
    } else if low.contains("stair") {
        "STR"
    } else if low.contains("porch") || low.contains("patio") || low.contains("deck") || low.contains("balcony") {
        "EXT"
    } else {
        "RM"
    }
}

pub fn classify_room(name: &str, stories: i64) -> (&'static str, i64, f64) {
    let low = name.to_lowercase();
    let mut zone = "living";
    let mut pref_floor: i64 = 1;
    let mut weight: f64 = 1.0;

    for (keywords, z, f, w) in ROOM_ZONE_RULES {
        if keywords.iter().any(|k| low.contains(k)) {
            zone = z;
            pref_floor = *f;
            weight = *w;
            break;
        }
    }

    if [
        "lower", "basement", "ground", "1st", "first", "garage", "foyer", "porch", "kitchen",
        "living", "dining",
    ]
    .iter()
    .any(|k| low.contains(k))
    {
        pref_floor = 1;
    } else if ["upper", "2nd", "second", "loft", "attic"]
        .iter()
        .any(|k| low.contains(k))
    {
        pref_floor = stories.min(2);
    } else if ["3rd", "third"].iter().any(|k| low.contains(k)) {
        pref_floor = stories.min(3);
    }

    if stories <= 1 {
        pref_floor = 1;
    } else {
        pref_floor = pref_floor.clamp(1, stories);
    }

    (zone, pref_floor, weight)
}

fn push_unique_room(expanded: &mut Vec<String>, seen_lower: &mut HashSet<String>, label: &str) {
    let clean = label.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        return;
    }
    let key = clean.to_lowercase();
    if seen_lower.insert(key) {
        expanded.push(clean);
    }
}

pub fn expand_room_names(raw_rooms: &[String], conditioned_sqft: f64, _stories: i64) -> Vec<String> {
    let mut expanded: Vec<String> = Vec::new();
    let mut seen_lower: HashSet<String> = HashSet::new();

    static RE_BED: OnceLock<Regex> = OnceLock::new();
    static RE_BATH: OnceLock<Regex> = OnceLock::new();
    let re_bed = RE_BED.get_or_init(|| Regex::new(r"(?i)^(\d+)\s+bedrooms?$").unwrap());
    let re_bath = RE_BATH.get_or_init(|| Regex::new(r"(?i)^(\d+)(?:\.5)?\s+bath(?:room)?s?$").unwrap());

    for raw in raw_rooms {
        let text = raw.trim();
        if text.is_empty() {
            continue;
        }
        if let Some(caps) = re_bed.captures(text) {
            if let Ok(n) = caps[1].parse::<usize>() {
                let cnt = n.clamp(1, 8);
                push_unique_room(&mut expanded, &mut seen_lower, "Primary Bedroom");
                for i in 2..=cnt {
                    push_unique_room(&mut expanded, &mut seen_lower, &format!("Bedroom {i}"));
                }
                continue;
            }
        }
        if let Some(caps) = re_bath.captures(text) {
            if let Ok(n) = caps[1].parse::<usize>() {
                let full_cnt = n.clamp(1, 6);
                let has_half = text.contains(".5");
                push_unique_room(&mut expanded, &mut seen_lower, "Primary Bathroom");
                for i in 2..=full_cnt {
                    push_unique_room(&mut expanded, &mut seen_lower, &format!("Full Bathroom {i}"));
                }
                if has_half {
                    push_unique_room(&mut expanded, &mut seen_lower, "Powder Room (Half Bath)");
                }
                continue;
            }
        }
        push_unique_room(&mut expanded, &mut seen_lower, text);
    }

    let target_min = if conditioned_sqft >= 1400.0 { 6 } else { 4 };
    if expanded.len() < target_min {
        let cap = target_min.max(if conditioned_sqft >= 2000.0 { 8 } else { 6 });
        for &fallback_room in DEFAULT_RESIDENTIAL_ROOMS {
            if expanded.len() >= cap {
                break;
            }
            push_unique_room(&mut expanded, &mut seen_lower, fallback_room);
        }
    }

    expanded.truncate(16);
    expanded
}

fn rgb_to_gray_resized(img: &RgbImage, gw: u32, gh: u32) -> GrayImage {
    let mut gray = GrayImage::new(img.width(), img.height());
    for (p_in, p_out) in img.pixels().zip(gray.pixels_mut()) {
        let luma = ((299_u32 * u32::from(p_in[0])
            + 587_u32 * u32::from(p_in[1])
            + 114_u32 * u32::from(p_in[2])
            + 500)
            / 1000)
            .min(255) as u8;
        *p_out = Luma([luma]);
    }
    imageops::resize(&gray, gw, gh, FilterType::Triangle)
}

pub fn detect_enclosed_room_centroids(img: &RgbImage) -> Vec<(f64, f64, f64)> {
    const GW: usize = 220;
    const GH: usize = 150;
    if img.width() == 0 || img.height() == 0 {
        return Vec::new();
    }

    let gray = rgb_to_gray_resized(img, GW as u32, GH as u32);
    let x_min = (GW as f64 * 0.05) as usize;
    let x_max = (GW as f64 * 0.86) as usize;
    let y_min = (GH as f64 * 0.06) as usize;
    let y_max = (GH as f64 * 0.90) as usize;

    let mut wall = vec![false; GW * GH];
    for y in 0..GH {
        for x in 0..GW {
            if gray.get_pixel(x as u32, y as u32)[0] < 200 {
                wall[y * GW + x] = true;
            }
        }
    }

    let mut thick = vec![false; GW * GH];
    for y in 1..(GH - 1) {
        for x in 1..(GW - 1) {
            let idx = y * GW + x;
            if wall[idx]
                || wall[(y - 1) * GW + x]
                || wall[(y + 1) * GW + x]
                || wall[y * GW + (x - 1)]
                || wall[y * GW + (x + 1)]
            {
                thick[idx] = true;
            }
        }
    }

    let mut visited = vec![false; GW * GH];
    let mut q: VecDeque<(usize, usize)> = VecDeque::new();

    for x in x_min..x_max {
        for y in [y_min, y_max - 1] {
            let idx = y * GW + x;
            if !thick[idx] && !visited[idx] {
                visited[idx] = true;
                q.push_back((x, y));
            }
        }
    }
    for y in y_min..y_max {
        for x in [x_min, x_max - 1] {
            let idx = y * GW + x;
            if !thick[idx] && !visited[idx] {
                visited[idx] = true;
                q.push_back((x, y));
            }
        }
    }

    while let Some((cx, cy)) = q.pop_front() {
        let neighbors = [
            (cx + 1, cy),
            (cx.saturating_sub(1), cy),
            (cx, cy + 1),
            (cx, cy.saturating_sub(1)),
        ];
        for (nx, ny) in neighbors {
            if nx >= x_min && nx < x_max && ny >= y_min && ny < y_max {
                let nidx = ny * GW + nx;
                if !visited[nidx] && !thick[nidx] {
                    visited[nidx] = true;
                    q.push_back((nx, ny));
                }
            }
        }
    }

    let mut regions: Vec<(f64, f64, f64)> = Vec::new();
    let crop_area = ((x_max - x_min) * (y_max - y_min)).max(1) as f64;
    let min_cells = ((crop_area * 0.0008) as usize).max(14);
    let max_cells = (crop_area * 0.28) as usize;

    for y in (y_min + 1)..(y_max - 1) {
        for x in (x_min + 1)..(x_max - 1) {
            let idx = y * GW + x;
            if visited[idx] || thick[idx] {
                continue;
            }
            let mut comp_q: VecDeque<(usize, usize)> = VecDeque::new();
            visited[idx] = true;
            comp_q.push_back((x, y));
            let mut sx = 0_usize;
            let mut sy = 0_usize;
            let mut cnt = 0_usize;
            while let Some((cx, cy)) = comp_q.pop_front() {
                sx += cx;
                sy += cy;
                cnt += 1;
                let neighbors = [
                    (cx + 1, cy),
                    (cx.saturating_sub(1), cy),
                    (cx, cy + 1),
                    (cx, cy.saturating_sub(1)),
                ];
                for (nx, ny) in neighbors {
                    if nx >= x_min && nx < x_max && ny >= y_min && ny < y_max {
                        let nidx = ny * GW + nx;
                        if !visited[nidx] && !thick[nidx] {
                            visited[nidx] = true;
                            comp_q.push_back((nx, ny));
                        }
                    }
                }
            }
            if cnt >= min_cells && cnt <= max_cells {
                let cx_pct = (sx as f64 / cnt as f64) / (GW as f64);
                let cy_pct = (sy as f64 / cnt as f64) / (GH as f64);
                regions.push((cx_pct, cy_pct, (cnt as f64) / crop_area));
            }
        }
    }

    regions.sort_by(|a, b| b.2.total_cmp(&a.2));
    let mut kept: Vec<(f64, f64, f64)> = Vec::new();
    for (rx, ry, area) in regions {
        if kept
            .iter()
            .all(|(kx, ky, _)| ((rx - kx).powi(2) + (ry - ky).powi(2)).sqrt() >= 0.068)
        {
            kept.push((rx, ry, area));
        }
        if kept.len() >= 24 {
            break;
        }
    }

    kept.sort_by_key(|r| ((r.0 * 4.0).round() as i64, (r.1 * 6.0).round() as i64));
    kept
}

fn fallback_architectural_grid(
    classified: &[(&str, &str, i64, f64)],
    stories: i64,
) -> Vec<(f64, f64)> {
    if classified.is_empty() {
        return Vec::new();
    }
    let floor1_idxs: Vec<usize> = classified
        .iter()
        .enumerate()
        .filter_map(|(i, (_, _, fl, _))| if *fl == 1 { Some(i) } else { None })
        .collect();
    let floor2_idxs: Vec<usize> = classified
        .iter()
        .enumerate()
        .filter_map(|(i, (_, _, fl, _))| if *fl >= 2 { Some(i) } else { None })
        .collect();
    let mut coords = vec![(0.5_f64, 0.4_f64); classified.len()];

    let fill_box = |coords: &mut [(f64, f64)], idxs: &[usize], x0: f64, x1: f64, y0: f64, y1: f64| {
        let n = idxs.len();
        if n == 0 {
            return;
        }
        let cols = if n <= 6 { 2 } else { 3 };
        let rows = n.div_ceil(cols).max(1);
        for (pos, &orig_idx) in idxs.iter().enumerate() {
            let c = pos % cols;
            let r = pos / cols;
            let xp = x0 + ((c as f64) + 0.5) * ((x1 - x0) / (cols as f64));
            let yp = y0 + ((r as f64) + 0.5) * ((y1 - y0) / (rows as f64));
            coords[orig_idx] = ((xp * 10000.0).round() / 10000.0, (yp * 10000.0).round() / 10000.0);
        }
    };

    if stories >= 2 && !floor1_idxs.is_empty() && !floor2_idxs.is_empty() {
        fill_box(&mut coords, &floor1_idxs, 0.16, 0.40, 0.26, 0.52);
        fill_box(&mut coords, &floor2_idxs, 0.54, 0.78, 0.25, 0.53);
    } else {
        let all: Vec<usize> = (0..classified.len()).collect();
        fill_box(&mut coords, &all, 0.16, 0.76, 0.24, 0.58);
    }
    coords
}

pub fn build_room_schedule(
    raw_rooms: &[String],
    conditioned_sqft: f64,
    stories: i64,
    diagram_image: &RgbImage,
) -> RoomSchedule {
    let room_names = expand_room_names(raw_rooms, conditioned_sqft, stories);
    let detected = detect_enclosed_room_centroids(diagram_image);

    let mut left_pts: Vec<(f64, f64, f64)> = detected
        .iter()
        .copied()
        .filter(|p| p.0 >= 0.13 && p.0 <= 0.44 && p.1 >= 0.20 && p.1 <= 0.58)
        .collect();
    let mut right_pts: Vec<(f64, f64, f64)> = detected
        .iter()
        .copied()
        .filter(|p| p.0 >= 0.50 && p.0 <= 0.82 && p.1 >= 0.20 && p.1 <= 0.58)
        .collect();
    let dual_plan_detected = stories >= 2 && left_pts.len() >= 2 && right_pts.len() >= 2;

    let classified: Vec<(&str, &str, i64, f64)> = room_names
        .iter()
        .map(|name| {
            let (z, fl, w) = classify_room(name, stories);
            (name.as_str(), z, fl, w)
        })
        .collect();

    let total_weight = {
        let s: f64 = classified.iter().map(|(_, _, _, w)| *w).sum();
        if s > 0.0 { s } else { 1.0 }
    };

    let mut floor_seq: HashMap<i64, i64> = HashMap::new();
    let mut used_pts: Vec<(f64, f64)> = Vec::new();
    let grid_fallback = fallback_architectural_grid(&classified, stories);

    let mut pop_point = |idx: usize, floor: i64| -> (f64, f64, &'static str) {
        let pool = if dual_plan_detected {
            if floor == 1 {
                Some(&mut left_pts)
            } else {
                Some(&mut right_pts)
            }
        } else {
            None
        };
        if let Some(pool) = pool {
            while !pool.is_empty() {
                let (px, py, _) = pool.remove(0);
                if used_pts
                    .iter()
                    .all(|(ux, uy)| ((px - ux).powi(2) + (py - uy).powi(2)).sqrt() >= 0.065)
                {
                    used_pts.push((px, py));
                    return (
                        (px * 10000.0).round() / 10000.0,
                        (py * 10000.0).round() / 10000.0,
                        "detected_room_polygon",
                    );
                }
            }
        }
        let (gx, gy) = grid_fallback[idx];
        used_pts.push((gx, gy));
        (gx, gy, "architectural_grid")
    };

    let mut schedule: RoomSchedule = Vec::with_capacity(classified.len());
    for (idx, (name, zone, floor, weight)) in classified.iter().enumerate() {
        let seq = *floor_seq.get(floor).unwrap_or(&0) + 1;
        floor_seq.insert(*floor, seq);
        let code = format!("RM-{floor}{seq:02}");
        let approx_sf = (conditioned_sqft * (*weight / total_weight)).round().max(35.0);
        let (x_pct, y_pct, src) = pop_point(idx, *floor);
        schedule.push(RoomCodeItem {
            code,
            name: (*name).to_string(),
            floor_level: *floor,
            zone_type: (*zone).to_string(),
            approx_sqft: approx_sf,
            x_pct,
            y_pct,
            coord_source: src.to_string(),
        });
    }

    schedule.sort_by(|a, b| a.floor_level.cmp(&b.floor_level).then_with(|| a.code.cmp(&b.code)));
    schedule
}

// ---------------------------------------------------------------------------
// Font Loading (`ab_glyph` system TTFs + Pure-Rust 5x7 Bitmap Glyph Fallback)
// ---------------------------------------------------------------------------

fn load_system_font(bold: bool) -> Option<FontArc> {
    let candidates: &[&str] = if bold {
        &[
            "C:/Windows/Fonts/segoeuib.ttf",
            "C:/Windows/Fonts/arialbd.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
        ]
    } else {
        &[
            "C:/Windows/Fonts/segoeui.ttf",
            "C:/Windows/Fonts/arial.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
        ]
    };
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(font) = FontArc::try_from_vec(bytes) {
                return Some(font);
            }
        }
    }
    None
}

/// Compact pure-Rust 5x7 bitmap font (5 columns, 7 rows; LSB = top row).
/// Used automatically when no system TTF font is installed (e.g., minimal headless containers).
fn glyph_5x7(ch: char) -> [u8; 5] {
    match ch {
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00],
        '!' => [0x00, 0x00, 0x5F, 0x00, 0x00],
        '"' => [0x00, 0x07, 0x00, 0x07, 0x00],
        '#' => [0x14, 0x7F, 0x14, 0x7F, 0x14],
        '$' => [0x24, 0x2A, 0x7F, 0x2A, 0x12],
        '%' => [0x23, 0x13, 0x08, 0x64, 0x62],
        '&' => [0x36, 0x49, 0x55, 0x22, 0x50],
        '\'' => [0x00, 0x05, 0x03, 0x00, 0x00],
        '(' => [0x00, 0x1C, 0x22, 0x41, 0x00],
        ')' => [0x00, 0x41, 0x22, 0x1C, 0x00],
        '*' => [0x14, 0x08, 0x3E, 0x08, 0x14],
        '+' => [0x08, 0x08, 0x3E, 0x08, 0x08],
        ',' => [0x00, 0x50, 0x30, 0x00, 0x00],
        '-' => [0x08, 0x08, 0x08, 0x08, 0x08],
        '.' => [0x00, 0x60, 0x60, 0x00, 0x00],
        '/' => [0x20, 0x10, 0x08, 0x04, 0x02],
        '0' => [0x3E, 0x51, 0x49, 0x45, 0x3E],
        '1' => [0x00, 0x42, 0x7F, 0x40, 0x00],
        '2' => [0x42, 0x61, 0x51, 0x49, 0x46],
        '3' => [0x21, 0x41, 0x45, 0x4B, 0x31],
        '4' => [0x18, 0x14, 0x12, 0x7F, 0x10],
        '5' => [0x27, 0x45, 0x45, 0x45, 0x39],
        '6' => [0x3C, 0x4A, 0x49, 0x49, 0x30],
        '7' => [0x01, 0x71, 0x09, 0x05, 0x03],
        '8' => [0x36, 0x49, 0x49, 0x49, 0x36],
        '9' => [0x06, 0x49, 0x49, 0x29, 0x1E],
        ':' => [0x00, 0x36, 0x36, 0x00, 0x00],
        ';' => [0x00, 0x56, 0x36, 0x00, 0x00],
        '=' => [0x14, 0x14, 0x14, 0x14, 0x14],
        'A' => [0x7E, 0x11, 0x11, 0x11, 0x7E],
        'B' => [0x7F, 0x49, 0x49, 0x49, 0x36],
        'C' => [0x3E, 0x41, 0x41, 0x41, 0x22],
        'D' => [0x7F, 0x41, 0x41, 0x22, 0x1C],
        'E' => [0x7F, 0x49, 0x49, 0x49, 0x41],
        'F' => [0x7F, 0x09, 0x09, 0x09, 0x01],
        'G' => [0x3E, 0x41, 0x49, 0x49, 0x7A],
        'H' => [0x7F, 0x08, 0x08, 0x08, 0x7F],
        'I' => [0x00, 0x41, 0x7F, 0x41, 0x00],
        'J' => [0x20, 0x40, 0x41, 0x3F, 0x01],
        'K' => [0x7F, 0x08, 0x14, 0x22, 0x41],
        'L' => [0x7F, 0x40, 0x40, 0x40, 0x40],
        'M' => [0x7F, 0x02, 0x0C, 0x02, 0x7F],
        'N' => [0x7F, 0x04, 0x08, 0x10, 0x7F],
        'O' => [0x3E, 0x41, 0x41, 0x41, 0x3E],
        'P' => [0x7F, 0x09, 0x09, 0x09, 0x06],
        'Q' => [0x3E, 0x41, 0x51, 0x21, 0x5E],
        'R' => [0x7F, 0x09, 0x19, 0x29, 0x46],
        'S' => [0x46, 0x49, 0x49, 0x49, 0x31],
        'T' => [0x01, 0x01, 0x7F, 0x01, 0x01],
        'U' => [0x3F, 0x40, 0x40, 0x40, 0x3F],
        'V' => [0x1F, 0x20, 0x40, 0x20, 0x1F],
        'W' => [0x3F, 0x40, 0x38, 0x40, 0x3F],
        'X' => [0x63, 0x14, 0x08, 0x14, 0x63],
        'Y' => [0x07, 0x08, 0x70, 0x08, 0x07],
        'Z' => [0x61, 0x51, 0x49, 0x45, 0x43],
        '[' => [0x00, 0x7F, 0x41, 0x41, 0x00],
        ']' => [0x00, 0x41, 0x41, 0x7F, 0x00],
        '_' => [0x40, 0x40, 0x40, 0x40, 0x40],
        'a' => [0x20, 0x54, 0x54, 0x54, 0x78],
        'b' => [0x7F, 0x48, 0x44, 0x44, 0x38],
        'c' => [0x38, 0x44, 0x44, 0x44, 0x20],
        'd' => [0x38, 0x44, 0x44, 0x48, 0x7F],
        'e' => [0x38, 0x54, 0x54, 0x54, 0x18],
        'f' => [0x08, 0x7E, 0x09, 0x01, 0x02],
        'g' => [0x0C, 0x52, 0x52, 0x52, 0x3E],
        'h' => [0x7F, 0x08, 0x04, 0x04, 0x78],
        'i' => [0x00, 0x44, 0x7D, 0x40, 0x00],
        'j' => [0x20, 0x40, 0x44, 0x3D, 0x00],
        'k' => [0x7F, 0x10, 0x28, 0x44, 0x00],
        'l' => [0x00, 0x41, 0x7F, 0x40, 0x00],
        'm' => [0x7C, 0x04, 0x18, 0x04, 0x78],
        'n' => [0x7C, 0x08, 0x04, 0x04, 0x78],
        'o' => [0x38, 0x44, 0x44, 0x44, 0x38],
        'p' => [0x7C, 0x14, 0x14, 0x14, 0x08],
        'q' => [0x08, 0x14, 0x14, 0x18, 0x7C],
        'r' => [0x7C, 0x08, 0x04, 0x04, 0x08],
        's' => [0x48, 0x54, 0x54, 0x54, 0x20],
        't' => [0x04, 0x3F, 0x44, 0x40, 0x20],
        'u' => [0x3C, 0x40, 0x40, 0x20, 0x7C],
        'v' => [0x1C, 0x20, 0x40, 0x20, 0x1C],
        'w' => [0x3C, 0x40, 0x30, 0x40, 0x3C],
        'x' => [0x44, 0x28, 0x10, 0x28, 0x44],
        'y' => [0x0C, 0x50, 0x50, 0x50, 0x3C],
        'z' => [0x44, 0x64, 0x54, 0x4C, 0x44],
        '·' | '•' => [0x00, 0x00, 0x18, 0x18, 0x00],
        '…' => [0x00, 0x40, 0x00, 0x40, 0x40],
        _ => [0x3E, 0x22, 0x22, 0x22, 0x3E],
    }
}

fn measure_bitmap_text(text: &str, px_height: f32) -> (i32, i32) {
    let scale = ((px_height / 7.0).round() as i32).max(1);
    let chars = text.chars().count() as i32;
    if chars == 0 {
        return (0, 7 * scale);
    }
    ((chars * 6 - 1) * scale, 7 * scale)
}

fn draw_bitmap_text_mut(img: &mut RgbImage, color: Rgb<u8>, x: i32, y: i32, px_height: f32, text: &str) {
    let scale = ((px_height / 7.0).round() as i32).max(1);
    let w = img.width() as i32;
    let h = img.height() as i32;
    let mut cursor_x = x;

    for ch in text.chars() {
        let cols = glyph_5x7(ch);
        for (col_idx, &bits) in cols.iter().enumerate() {
            for row_idx in 0..7 {
                if (bits & (1 << row_idx)) != 0 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let px = cursor_x + (col_idx as i32) * scale + sx;
                            let py = y + row_idx * scale + sy;
                            if px >= 0 && px < w && py >= 0 && py < h {
                                img.put_pixel(px as u32, py as u32, color);
                            }
                        }
                    }
                }
            }
        }
        cursor_x += 6 * scale;
    }
}

fn measure_text_px(font: Option<&FontArc>, px_height: f32, text: &str) -> (i32, i32) {
    if let Some(f) = font {
        let scaled = f.as_scaled(PxScale::from(px_height));
        let mut width = 0.0_f32;
        let mut prev = None;
        for c in text.chars() {
            let gid = f.glyph_id(c);
            if let Some(p) = prev {
                width += scaled.kern(p, gid);
            }
            width += scaled.h_advance(gid);
            prev = Some(gid);
        }
        return (width.ceil() as i32, px_height.ceil() as i32);
    }
    measure_bitmap_text(text, px_height)
}

fn render_text(
    img: &mut RgbImage,
    font: Option<&FontArc>,
    color: Rgb<u8>,
    x: i32,
    y: i32,
    px_height: f32,
    text: &str,
) {
    if let Some(f) = font {
        draw_text_mut(img, color, x, y, PxScale::from(px_height), f, text);
    } else {
        draw_bitmap_text_mut(img, color, x, y, px_height, text);
    }
}

fn draw_filled_rounded_rect_mut(
    img: &mut RgbImage,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    radius: i32,
    color: Rgb<u8>,
) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let r = radius.max(0);
    let r2 = r * r;
    for py in y1.max(0)..=y2.min(h - 1) {
        for px in x1.max(0)..=x2.min(w - 1) {
            let inside = if px < x1 + r && py < y1 + r {
                let dx = (x1 + r) - px;
                let dy = (y1 + r) - py;
                dx * dx + dy * dy <= r2
            } else if px > x2 - r && py < y1 + r {
                let dx = px - (x2 - r);
                let dy = (y1 + r) - py;
                dx * dx + dy * dy <= r2
            } else if px < x1 + r && py > y2 - r {
                let dx = (x1 + r) - px;
                let dy = py - (y2 - r);
                dx * dx + dy * dy <= r2
            } else if px > x2 - r && py > y2 - r {
                let dx = px - (x2 - r);
                let dy = py - (y2 - r);
                dx * dx + dy * dy <= r2
            } else {
                true
            };
            if inside {
                img.put_pixel(px as u32, py as u32, color);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_rounded_pill_with_border(
    img: &mut RgbImage,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    radius: i32,
    fill: Rgb<u8>,
    border: Rgb<u8>,
    border_width: i32,
) {
    draw_filled_rounded_rect_mut(img, x1, y1, x2, y2, radius, border);
    let inner_x1 = x1 + border_width;
    let inner_y1 = y1 + border_width;
    let inner_x2 = x2 - border_width;
    let inner_y2 = y2 - border_width;
    if inner_x2 > inner_x1 && inner_y2 > inner_y1 {
        draw_filled_rounded_rect_mut(
            img,
            inner_x1,
            inner_y1,
            inner_x2,
            inner_y2,
            (radius - border_width).max(1),
            fill,
        );
    }
}

/// Stamp crisp architectural room-code pill badges and bottom Room Code Key strip.
/// Returns `data:image/png;base64,...` URL.
pub fn annotate_diagram_with_room_codes(
    base_image: &RgbImage,
    room_schedule: &[RoomCodeItem],
) -> Result<String, crate::diagram_loader::DiagramLoaderError> {
    let w = base_image.width();
    let h = base_image.height();
    let legend_rows = room_schedule.len().div_ceil(4).max(1) as u32;
    let legend_h = 28 + legend_rows * 22;

    let mut canvas = RgbImage::from_pixel(w, h + legend_h, Rgb([248, 250, 252]));
    imageops::overlay(&mut canvas, base_image, 0, 0);

    let font_regular = load_system_font(false);
    let font_bold = load_system_font(true);

    let badge_sz = ((w as f32 / 82.0).round()).clamp(10.0, 13.0);
    let legend_sz = ((w as f32 / 80.0).round()).clamp(11.0, 13.0);

    let w_i = w as i32;
    let h_i = h as i32;

    for room in room_schedule {
        let cx = (room.x_pct * (w as f64)).round() as i32;
        let cy = (room.y_pct * (h as f64)).round() as i32;
        let (border_rgb, fill_rgb) = floor_palette(room.floor_level);
        let border = Rgb(border_rgb);
        let fill = Rgb(fill_rgb);

        let (tw, th) = measure_text_px(font_bold.as_ref(), badge_sz, &room.code);
        let pad_x = 6_i32;
        let pad_y = 3_i32;
        let bw = tw + pad_x * 2;
        let bh = th + pad_y * 2;

        let bx1 = (cx - bw / 2).clamp(6, (w_i - bw - 6).max(6));
        let by1 = (cy - bh / 2).clamp(6, (h_i - bh - 6).max(6));
        let bx2 = bx1 + bw;
        let by2 = by1 + bh;

        draw_filled_rounded_rect_mut(&mut canvas, bx1 + 1, by1 + 1, bx2 + 1, by2 + 1, 5, Rgb([30, 41, 59]));
        draw_rounded_pill_with_border(&mut canvas, bx1, by1, bx2, by2, 5, fill, border, 2);
        render_text(
            &mut canvas,
            font_bold.as_ref(),
            border,
            bx1 + pad_x,
            by1 + pad_y - 1,
            badge_sz,
            &room.code,
        );
    }

    // Divider line + legend header
    draw_line_segment_mut(
        &mut canvas,
        (0.0, h as f32),
        (w as f32, h as f32),
        Rgb([148, 163, 184]),
    );
    draw_line_segment_mut(
        &mut canvas,
        (0.0, (h + 1) as f32),
        (w as f32, (h + 1) as f32),
        Rgb([148, 163, 184]),
    );

    render_text(
        &mut canvas,
        font_bold.as_ref(),
        Rgb([15, 23, 42]),
        12,
        h_i + 6,
        legend_sz,
        "ARCHITECTURAL ROOM CODE SCHEDULE (FLOOR 1 = RM-1xx · FLOOR 2 = RM-2xx)",
    );

    let cols = 4_i32;
    let col_w = ((w_i - 24) / cols).max(160);
    for (idx, room) in room_schedule.iter().enumerate() {
        let c = (idx as i32) % cols;
        let r = (idx as i32) / cols;
        let lx = 12 + c * col_w;
        let ly = h_i + 26 + r * 22;
        let (border_rgb, _) = floor_palette(room.floor_level);
        draw_filled_rect_mut(&mut canvas, Rect::at(lx, ly + 3).of_size(9, 9), Rgb(border_rgb));
        let char_count = room.name.chars().count();
        let short_name = if char_count > 22 {
            let prefix: String = room.name.chars().take(22).collect();
            format!("{prefix}…")
        } else {
            room.name.clone()
        };
        let legend_entry = format!("{}: {} ({} sf)", room.code, short_name, room.approx_sqft.round() as i64);
        render_text(
            &mut canvas,
            font_regular.as_ref(),
            Rgb([30, 41, 59]),
            lx + 13,
            ly,
            legend_sz,
            &legend_entry,
        );
    }

    let png_bytes = encode_png(&canvas)?;
    Ok(format!("data:image/png;base64,{}", BASE64_STD.encode(&png_bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_and_schedule_deterministic_codes() {
        let raw = vec![
            "Living Room".to_string(),
            "Kitchen".to_string(),
            "3 Bedrooms".to_string(),
            "2.5 Baths".to_string(),
        ];
        let expanded = expand_room_names(&raw, 2200.0, 2);
        assert!(expanded.iter().any(|r| r == "Primary Bedroom"));
        assert!(expanded.iter().any(|r| r == "Bedroom 2"));
        assert!(expanded.iter().any(|r| r == "Bedroom 3"));
        assert!(expanded.iter().any(|r| r == "Powder Room (Half Bath)"));
        assert_eq!(canonical_room_short_code("Primary Bedroom"), "MB");
        assert_eq!(canonical_room_short_code("Kitchen"), "KT");
        assert_eq!(canonical_room_short_code("Garage"), "GAR");

        // Synthetic floorplan with enclosed white rectangle surrounded by dark walls
        let mut img = RgbImage::from_pixel(440, 300, Rgb([255, 255, 255]));
        for x in 80..200 {
            img.put_pixel(x, 60, Rgb([20, 20, 20]));
            img.put_pixel(x, 220, Rgb([20, 20, 20]));
        }
        for y in 60..220 {
            img.put_pixel(80, y, Rgb([20, 20, 20]));
            img.put_pixel(200, y, Rgb([20, 20, 20]));
        }

        let schedule = build_room_schedule(&raw, 2200.0, 2, &img);
        assert!(schedule.len() >= 8);
        assert!(schedule.iter().any(|r| r.code == "RM-101"));
        assert!(schedule.iter().any(|r| r.code == "RM-201"));

        let data_url = annotate_diagram_with_room_codes(&img, &schedule).unwrap();
        assert!(data_url.starts_with("data:image/png;base64,"));

        // Explicitly exercise pure-Rust 5x7 bitmap fallback directly
        let mut bmp_img = RgbImage::from_pixel(200, 60, Rgb([255, 255, 255]));
        draw_bitmap_text_mut(&mut bmp_img, Rgb([0, 0, 0]), 5, 5, 14.0, "RM-101: LR");
        let changed = bmp_img.pixels().any(|p| p[0] < 255);
        assert!(changed);
    }
}
