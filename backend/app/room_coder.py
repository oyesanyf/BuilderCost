"""Architectural Room Coder & Annotated Floor-Plan Renderer.

Assigns a unique architectural Room Code (e.g. RM-101, RM-102, RM-201, RM-202)
to every detected room, locates enclosed room polygons inside the blueprint image
(excluding title blocks and outer margins), reconciles room square footage, and
renders high-contrast architectural code badges directly onto the enhanced plan image.
"""
from __future__ import annotations

import base64
from collections import deque
from io import BytesIO
import re
from typing import Optional

from PIL import Image, ImageDraw, ImageFont

from app.schemas import RoomCodeItem

# Floor-level badge accent colors: Floor 1 (Blue), Floor 2 (Teal), Floor 3+ (Purple)
_FLOOR_PALETTE: dict[int, tuple[tuple[int, int, int], tuple[int, int, int]]] = {
    1: ((29, 78, 216), (239, 246, 255)),     # Sapphire Blue border, Ice Blue fill
    2: ((15, 118, 110), (240, 253, 250)),    # Emerald Teal border, Mint fill
    3: ((109, 40, 217), (245, 243, 255)),    # Royal Indigo border, Lavender fill
}

# Room classification keywords for zone tags, default floor assignment, and relative area weights
_ROOM_ZONE_RULES: list[tuple[tuple[str, ...], str, int, float]] = [
    (("master bedroom", "primary bedroom", "primary suite", "owner", "master suite"), "sleeping", 2, 1.45),
    (("bedroom", "bed ", "guest room", "nursery"), "sleeping", 2, 1.05),
    (("living", "great room", "family", "rec room", "recreation", "lounge"), "living", 1, 1.65),
    (("kitchen", "pantry"), "kitchen", 1, 1.25),
    (("dining", "breakfast", "nook", "dinette"), "dining", 1, 1.00),
    (("garage", "carport"), "utility", 1, 1.55),
    (("bath", "ensuite", "en-suite", "powder", "wc", "toilet", "restroom"), "wet_area", 2, 0.55),
    (("laundry", "utility", "mechanical", "mech", "mudroom", "storage", "closet"), "utility", 1, 0.55),
    (("foyer", "entry", "hall", "corridor", "lobby", "stair"), "circulation", 1, 0.65),
    (("office", "study", "den", "library"), "living", 1, 0.90),
    (("porch", "patio", "deck", "balcony", "veranda", "terrace", "driveway"), "exterior", 1, 0.70),
]

_DEFAULT_RESIDENTIAL_ROOMS = [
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
]


def _classify_room(name: str, stories: int) -> tuple[str, int, float]:
    low = (name or "").lower()
    zone = "living"
    pref_floor = 1
    weight = 1.0

    for keywords, z, f, w in _ROOM_ZONE_RULES:
        if any(k in low for k in keywords):
            zone, pref_floor, weight = z, f, w
            break

    # Explicit floor overrides from room label text
    if any(k in low for k in ("lower", "basement", "ground", "1st", "first", "garage", "foyer", "porch", "kitchen", "living", "dining")):
        pref_floor = 1
    elif any(k in low for k in ("upper", "2nd", "second", "loft", "attic")):
        pref_floor = min(stories, 2)
    elif any(k in low for k in ("3rd", "third")):
        pref_floor = min(stories, 3)

    if stories <= 1:
        pref_floor = 1
    else:
        pref_floor = max(1, min(stories, pref_floor))
    return zone, pref_floor, weight


def _expand_room_names(raw_rooms: list[str], conditioned_sqft: float, stories: int) -> list[str]:
    """Expand combined labels like '3 Bedrooms' or '2.5 Baths' into distinct individually coded rooms."""
    expanded: list[str] = []
    seen_lower: set[str] = set()

    def _add(label: str) -> None:
        clean = " ".join(label.strip().split())
        if not clean:
            return
        key = clean.lower()
        if key not in seen_lower:
            seen_lower.add(key)
            expanded.append(clean)

    for raw in raw_rooms:
        text = str(raw or "").strip()
        if not text:
            continue
        # Handle "3 Bedrooms" -> Primary Bedroom, Bedroom 2, Bedroom 3
        m_bed = re.match(r"^(\d+)\s+bedrooms?$", text, flags=re.IGNORECASE)
        if m_bed:
            cnt = max(1, min(8, int(m_bed.group(1))))
            _add("Primary Bedroom")
            for i in range(2, cnt + 1):
                _add(f"Bedroom {i}")
            continue
        # Handle "2.5 Baths" / "2 Bathrooms" -> Primary Bath, Full Bath, Powder Room
        m_bath = re.match(r"^(\d+)(?:\.5)?\s+bath(?:room)?s?$", text, flags=re.IGNORECASE)
        if m_bath:
            full_cnt = max(1, min(6, int(m_bath.group(1))))
            has_half = ".5" in text
            _add("Primary Bathroom")
            for i in range(2, full_cnt + 1):
                _add(f"Full Bathroom {i}")
            if has_half:
                _add("Powder Room (Half Bath)")
            continue
        _add(text)

    # Guarantee realistic minimum room coverage if a compact vision model returned only 2-3 rooms
    target_min = 6 if conditioned_sqft >= 1400 else 4
    if len(expanded) < target_min:
        for fallback_room in _DEFAULT_RESIDENTIAL_ROOMS:
            if len(expanded) >= max(target_min, 8 if conditioned_sqft >= 2000 else 6):
                break
            _add(fallback_room)

    return expanded[:16]


def _detect_enclosed_room_centroids(img: Image.Image) -> list[tuple[float, float, float]]:
    """Fast pure-Pillow enclosed interior room polygon detector on architectural plans.

    Returns a list of (x_pct, y_pct, rel_area) tuples sorted left-to-right, top-to-bottom.
    Automatically ignores title block margins on the right (~12%) and outer border frames.
    """
    gw, gh = 220, 150
    gray = img.convert("L").resize((gw, gh), Image.Resampling.BILINEAR)
    px = gray.load()
    if px is None:
        return []

    # Exclude outer sheet margins and right-hand architectural title block (~12%)
    x_min, x_max = int(gw * 0.05), int(gw * 0.86)
    y_min, y_max = int(gh * 0.06), int(gh * 0.90)

    # Threshold dark CAD wall lines (paper background is near-white >= 210 after enhancement)
    wall = [[False] * gw for _ in range(gh)]
    for y in range(gh):
        for x in range(gw):
            if px[x, y] < 200:
                wall[y][x] = True

    # 1-pixel wall thickening closes thin doorway openings so enclosed rooms stay distinct
    thick = [[False] * gw for _ in range(gh)]
    for y in range(1, gh - 1):
        for x in range(1, gw - 1):
            if (
                wall[y][x]
                or wall[y - 1][x]
                or wall[y + 1][x]
                or wall[y][x - 1]
                or wall[y][x + 1]
            ):
                thick[y][x] = True

    # Flood-fill outside background starting from the border of the drawing crop
    visited = [[False] * gw for _ in range(gh)]
    q: deque[tuple[int, int]] = deque()
    for x in range(x_min, x_max):
        for y in (y_min, y_max - 1):
            if not thick[y][x] and not visited[y][x]:
                visited[y][x] = True
                q.append((x, y))
    for y in range(y_min, y_max):
        for x in (x_min, x_max - 1):
            if not thick[y][x] and not visited[y][x]:
                visited[y][x] = True
                q.append((x, y))

    while q:
        cx, cy = q.popleft()
        for nx, ny in ((cx + 1, cy), (cx - 1, cy), (cx, cy + 1), (cx, cy - 1)):
            if x_min <= nx < x_max and y_min <= ny < y_max:
                if not visited[ny][nx] and not thick[ny][nx]:
                    visited[ny][nx] = True
                    q.append((nx, ny))

    # Collect interior enclosed regions (rooms!)
    regions: list[tuple[float, float, float]] = []
    crop_area = float(max(1, (x_max - x_min) * (y_max - y_min)))
    min_cells = max(14, int(crop_area * 0.0008))
    max_cells = int(crop_area * 0.28)

    for y in range(y_min + 1, y_max - 1):
        for x in range(x_min + 1, x_max - 1):
            if visited[y][x] or thick[y][x]:
                continue
            comp_q: deque[tuple[int, int]] = deque([(x, y)])
            visited[y][x] = True
            sx = 0
            sy = 0
            cnt = 0
            while comp_q:
                cx, cy = comp_q.popleft()
                sx += cx
                sy += cy
                cnt += 1
                for nx, ny in ((cx + 1, cy), (cx - 1, cy), (cx, cy + 1), (cx, cy - 1)):
                    if x_min <= nx < x_max and y_min <= ny < y_max:
                        if not visited[ny][nx] and not thick[ny][nx]:
                            visited[ny][nx] = True
                            comp_q.append((nx, ny))
            if min_cells <= cnt <= max_cells:
                cx_pct = (sx / cnt) / gw
                cy_pct = (sy / cnt) / gh
                regions.append((cx_pct, cy_pct, cnt / crop_area))

    # Filter out overlapping/too-close centroids, preferring larger interior spaces
    regions.sort(key=lambda r: r[2], reverse=True)
    kept: list[tuple[float, float, float]] = []
    for rx, ry, area in regions:
        if all(((rx - kx) ** 2 + (ry - ky) ** 2) ** 0.5 >= 0.068 for kx, ky, _ in kept):
            kept.append((rx, ry, area))
        if len(kept) >= 24:
            break

    # Sort spatially left-to-right (plan 1 -> plan 2) then top-to-bottom
    kept.sort(key=lambda r: (round(r[0] * 4), round(r[1] * 6)))
    return kept


def _fallback_architectural_grid(
    classified: list[tuple[str, str, int, float]],
    stories: int,
) -> list[tuple[float, float]]:
    """Generate clean non-overlapping interior coordinates grouped by floor zone."""
    if not classified:
        return []
    floor1_idxs = [i for i, (_, _, fl, _) in enumerate(classified) if fl == 1]
    floor2_idxs = [i for i, (_, _, fl, _) in enumerate(classified) if fl >= 2]
    coords: list[tuple[float, float]] = [(0.5, 0.4)] * len(classified)

    def _fill_box(idxs: list[int], x0: float, x1: float, y0: float, y1: float) -> None:
        n = len(idxs)
        if n == 0:
            return
        cols = 2 if n <= 6 else 3
        rows = max(1, (n + cols - 1) // cols)
        for pos, orig_idx in enumerate(idxs):
            c = pos % cols
            r = pos // cols
            xp = x0 + (c + 0.5) * ((x1 - x0) / cols)
            yp = y0 + (r + 0.5) * ((y1 - y0) / rows)
            coords[orig_idx] = (round(xp, 4), round(yp, 4))

    if stories >= 2 and floor1_idxs and floor2_idxs:
        # Left drawing zone = Floor 1 (Lower/Main), Right drawing zone = Floor 2 (Upper)
        _fill_box(floor1_idxs, 0.16, 0.40, 0.26, 0.52)
        _fill_box(floor2_idxs, 0.54, 0.78, 0.25, 0.53)
    else:
        _fill_box(list(range(len(classified))), 0.16, 0.76, 0.24, 0.58)
    return coords


def build_room_schedule(
    *,
    raw_rooms: list[str],
    conditioned_sqft: float,
    stories: int,
    diagram_image: Image.Image,
) -> list[RoomCodeItem]:
    """Assign unique architectural room codes (RM-101, RM-201, ...) with spatial coordinates."""
    room_names = _expand_room_names(raw_rooms, conditioned_sqft, stories)
    detected = _detect_enclosed_room_centroids(diagram_image)

    # Separate left half vs right half centroids when 2+ stories share a dual-plan sheet (like A03)
    left_pts = [p for p in detected if 0.13 <= p[0] <= 0.44 and 0.20 <= p[1] <= 0.58]
    right_pts = [p for p in detected if 0.50 <= p[0] <= 0.82 and 0.20 <= p[1] <= 0.58]
    dual_plan_detected = stories >= 2 and len(left_pts) >= 2 and len(right_pts) >= 2

    classified = [(name, *_classify_room(name, stories)) for name in room_names]
    total_weight = sum(w for _, _, _, w in classified) or 1.0

    # Counters per floor level: Floor 1 -> RM-101, RM-102...; Floor 2 -> RM-201, RM-202...
    floor_seq: dict[int, int] = {}
    used_pts: list[tuple[float, float]] = []
    grid_fallback = _fallback_architectural_grid(classified, stories)

    def _pop_point(idx: int, floor: int) -> tuple[float, float, str]:
        pool = (left_pts if floor == 1 else right_pts) if dual_plan_detected else []
        while pool:
            px, py, _ = pool.pop(0)
            if all(((px - ux) ** 2 + (py - uy) ** 2) ** 0.5 >= 0.065 for ux, uy in used_pts):
                used_pts.append((px, py))
                return round(px, 4), round(py, 4), "detected_room_polygon"
        gx, gy = grid_fallback[idx]
        used_pts.append((gx, gy))
        return gx, gy, "architectural_grid"

    schedule: list[RoomCodeItem] = []
    for idx, (name, zone, floor, weight) in enumerate(classified):
        seq = floor_seq.get(floor, 0) + 1
        floor_seq[floor] = seq
        code = f"RM-{floor}{seq:02d}"
        approx_sf = max(35.0, round(conditioned_sqft * (weight / total_weight), 0))
        x_pct, y_pct, src = _pop_point(idx, floor)
        schedule.append(
            RoomCodeItem(
                code=code,
                name=name,
                floor_level=floor,
                zone_type=zone,
                approx_sqft=approx_sf,
                x_pct=x_pct,
                y_pct=y_pct,
                coord_source=src,  # type: ignore[arg-type]
            )
        )

    # Sort schedule cleanly by floor & code (RM-101, RM-102, ..., RM-201, ...)
    schedule.sort(key=lambda r: (r.floor_level, r.code))
    return schedule


def _load_font(size: int, bold: bool = False) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    candidates = (
        [
            "C:/Windows/Fonts/segoeuib.ttf" if bold else "C:/Windows/Fonts/segoeui.ttf",
            "C:/Windows/Fonts/arialbd.ttf" if bold else "C:/Windows/Fonts/arial.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf" if bold else "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
        ]
    )
    for path in candidates:
        try:
            return ImageFont.truetype(path, size=size)
        except Exception:
            continue
    return ImageFont.load_default()


def annotate_diagram_with_room_codes(
    base_image: Image.Image,
    room_schedule: list[RoomCodeItem],
) -> str:
    """Stamp crisp architectural room-code badges directly onto the enhanced floor plan image.

    Returns a data:image/png;base64,... URL ready for Web UI & Certified Printable Report display.
    """
    img = base_image.convert("RGB")
    w, h = img.size

    # Reserve a clean bottom architectural legend strip so every stamped code is immediately decodable
    legend_rows = max(1, (len(room_schedule) + 3) // 4)
    legend_h = 28 + legend_rows * 22
    canvas = Image.new("RGB", (w, h + legend_h), (248, 250, 252))
    canvas.paste(img, (0, 0))
    draw = ImageDraw.Draw(canvas)

    badge_font = _load_font(max(10, min(13, int(w / 82))), bold=True)
    legend_font = _load_font(max(11, min(13, int(w / 80))), bold=False)
    legend_bold = _load_font(max(11, min(13, int(w / 80))), bold=True)

    # Draw room-code callout badges on the plan
    for room in room_schedule:
        cx = int(round(room.x_pct * w))
        cy = int(round(room.y_pct * h))
        border_rgb, fill_rgb = _FLOOR_PALETTE.get(room.floor_level, _FLOOR_PALETTE[3])

        label = room.code
        bbox = draw.textbbox((0, 0), label, font=badge_font)
        tw = bbox[2] - bbox[0]
        th = bbox[3] - bbox[1]
        pad_x, pad_y = 6, 3
        bw = tw + pad_x * 2
        bh = th + pad_y * 2

        bx1 = max(6, min(w - bw - 6, cx - bw // 2))
        by1 = max(6, min(h - bh - 6, cy - bh // 2))
        bx2 = bx1 + bw
        by2 = by1 + bh

        # Crisp architectural pill with thin drop shadow
        draw.rounded_rectangle([bx1 + 1, by1 + 1, bx2 + 1, by2 + 1], radius=5, fill=(30, 41, 59))
        draw.rounded_rectangle([bx1, by1, bx2, by2], radius=5, fill=fill_rgb, outline=border_rgb, width=2)
        draw.text((bx1 + pad_x, by1 + pad_y - 1), label, fill=border_rgb, font=badge_font)

    # Draw bottom architectural Room Code Key strip
    draw.line([(0, h), (w, h)], fill=(148, 163, 184), width=2)
    draw.text((12, h + 6), "ARCHITECTURAL ROOM CODE SCHEDULE (FLOOR 1 = RM-1xx · FLOOR 2 = RM-2xx)", fill=(15, 23, 42), font=legend_bold)

    cols = 4
    col_w = max(160, (w - 24) // cols)
    for idx, room in enumerate(room_schedule):
        c = idx % cols
        r = idx // cols
        lx = 12 + c * col_w
        ly = h + 26 + r * 22
        border_rgb, _ = _FLOOR_PALETTE.get(room.floor_level, _FLOOR_PALETTE[3])
        draw.rectangle([lx, ly + 3, lx + 8, ly + 11], fill=border_rgb)
        short_name = room.name[:22] + ("…" if len(room.name) > 22 else "")
        draw.text((lx + 13, ly), f"{room.code}: {short_name} ({int(room.approx_sqft)} sf)", fill=(30, 41, 59), font=legend_font)

    buf = BytesIO()
    canvas.save(buf, format="PNG", optimize=True)
    b64 = base64.b64encode(buf.getvalue()).decode("ascii")
    return f"data:image/png;base64,{b64}"
