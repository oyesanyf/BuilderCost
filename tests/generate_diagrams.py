"""Generate realistic architectural floorplan fixtures for Builder Cost Estimator tests.

Uses only Python standard library + Pillow so fixtures are 100% self-contained.
"""

from __future__ import annotations

import math
import zlib
from pathlib import Path
from typing import Iterable, Tuple

from PIL import Image, ImageDraw, ImageFont

FIXTURES_DIR = Path(__file__).resolve().parent / "fixtures"

BG_COLOR = (250, 251, 253)
GRID_COLOR = (232, 238, 246)
WALL_COLOR = (28, 38, 54)
DIM_COLOR = (37, 99, 235)
ACCENT_COLOR = (15, 118, 110)
TEXT_COLOR = (20, 28, 40)
MUTED_COLOR = (90, 102, 120)
WINDOW_COLOR = (56, 189, 248)
DOOR_COLOR = (180, 83, 9)


def _load_font(size: int, bold: bool = False) -> ImageFont.ImageFont:
    candidates = (
        ["C:/Windows/Fonts/arialbd.ttf", "C:/Windows/Fonts/calibrib.ttf"]
        if bold
        else ["C:/Windows/Fonts/arial.ttf", "C:/Windows/Fonts/calibri.ttf"]
    )
    for path in candidates:
        if Path(path).exists():
            try:
                return ImageFont.truetype(path, size=size)
            except OSError:
                pass
    try:
        return ImageFont.load_default(size=size)
    except TypeError:
        return ImageFont.load_default()


def _draw_grid(draw: ImageDraw.ImageDraw, width: int, height: int, step: int = 32) -> None:
    for x in range(0, width, step):
        draw.line([(x, 0), (x, height)], fill=GRID_COLOR, width=1)
    for y in range(0, height, step):
        draw.line([(0, y), (width, y)], fill=GRID_COLOR, width=1)
    draw.rectangle([(18, 18), (width - 18, height - 18)], outline=WALL_COLOR, width=3)


def _draw_dimension_h(
    draw: ImageDraw.ImageDraw,
    x1: int,
    x2: int,
    y: int,
    label: str,
    font: ImageFont.ImageFont,
) -> None:
    draw.line([(x1, y), (x2, y)], fill=DIM_COLOR, width=2)
    draw.line([(x1, y - 8), (x1, y + 8)], fill=DIM_COLOR, width=2)
    draw.line([(x2, y - 8), (x2, y + 8)], fill=DIM_COLOR, width=2)
    bbox = draw.textbbox((0, 0), label, font=font)
    tw, th = bbox[2] - bbox[0], bbox[3] - bbox[1]
    mx = (x1 + x2) // 2
    draw.rectangle(
        [(mx - tw // 2 - 6, y - th // 2 - 3), (mx + tw // 2 + 6, y + th // 2 + 3)],
        fill=BG_COLOR,
    )
    draw.text((mx - tw // 2, y - th // 2 - 2), label, fill=DIM_COLOR, font=font)


def _draw_dimension_v(
    draw: ImageDraw.ImageDraw,
    x: int,
    y1: int,
    y2: int,
    label: str,
    font: ImageFont.ImageFont,
) -> None:
    draw.line([(x, y1), (x, y2)], fill=DIM_COLOR, width=2)
    draw.line([(x - 8, y1), (x + 8, y1)], fill=DIM_COLOR, width=2)
    draw.line([(x - 8, y2), (x + 8, y2)], fill=DIM_COLOR, width=2)
    bbox = draw.textbbox((0, 0), label, font=font)
    tw, th = bbox[2] - bbox[0], bbox[3] - bbox[1]
    my = (y1 + y2) // 2
    draw.rectangle(
        [(x - tw // 2 - 5, my - th // 2 - 3), (x + tw // 2 + 5, my + th // 2 + 3)],
        fill=BG_COLOR,
    )
    draw.text((x - tw // 2, my - th // 2 - 2), label, fill=DIM_COLOR, font=font)


def _draw_window(
    draw: ImageDraw.ImageDraw, x1: int, y1: int, x2: int, y2: int
) -> None:
    draw.line([(x1, y1), (x2, y2)], fill=WINDOW_COLOR, width=7)
    draw.line([(x1, y1), (x2, y2)], fill=WALL_COLOR, width=1)


def _draw_door(
    draw: ImageDraw.ImageDraw,
    hinge: Tuple[int, int],
    radius: int,
    start_deg: int,
    end_deg: int,
    leaf_end: Tuple[int, int],
) -> None:
    hx, hy = hinge
    draw.line([hinge, leaf_end], fill=DOOR_COLOR, width=3)
    draw.arc(
        [(hx - radius, hy - radius), (hx + radius, hy + radius)],
        start=start_deg,
        end=end_deg,
        fill=DOOR_COLOR,
        width=2,
    )


def _draw_stairs(
    draw: ImageDraw.ImageDraw, x1: int, y1: int, x2: int, y2: int, steps: int = 10
) -> None:
    draw.rectangle([(x1, y1), (x2, y2)], outline=WALL_COLOR, width=2)
    step_h = (y2 - y1) / steps
    for i in range(1, steps):
        sy = int(y1 + i * step_h)
        draw.line([(x1, sy), (x2, sy)], fill=MUTED_COLOR, width=2)
    mx = (x1 + x2) // 2
    draw.line([(mx, y2 - 8), (mx, y1 + 8)], fill=ACCENT_COLOR, width=2)
    draw.polygon([(mx, y1 + 6), (mx - 6, y1 + 18), (mx + 6, y1 + 18)], fill=ACCENT_COLOR)


def _draw_room_label(
    draw: ImageDraw.ImageDraw,
    cx: int,
    cy: int,
    name: str,
    dims: str,
    font_b: ImageFont.ImageFont,
    font_r: ImageFont.ImageFont,
) -> None:
    b1 = draw.textbbox((0, 0), name, font=font_b)
    b2 = draw.textbbox((0, 0), dims, font=font_r)
    w1, h1 = b1[2] - b1[0], b1[3] - b1[1]
    w2 = b2[2] - b2[0]
    draw.text((cx - w1 // 2, cy - h1 - 2), name, fill=TEXT_COLOR, font=font_b)
    draw.text((cx - w2 // 2, cy + 4), dims, fill=MUTED_COLOR, font=font_r)


def _draw_title_block(
    draw: ImageDraw.ImageDraw,
    width: int,
    height: int,
    title: str,
    specs: Iterable[str],
    font_title: ImageFont.ImageFont,
    font_b: ImageFont.ImageFont,
    font_r: ImageFont.ImageFont,
) -> None:
    box_y1 = height - 135
    draw.rectangle([(30, box_y1), (width - 30, height - 30)], fill=(241, 245, 249), outline=WALL_COLOR, width=2)
    draw.text((48, box_y1 + 14), title, fill=TEXT_COLOR, font=font_title)
    y = box_y1 + 48
    for line in specs:
        draw.text((48, y), line, fill=MUTED_COLOR, font=font_r)
        y += 22
    draw.text((width - 260, box_y1 + 18), "SCALE: 1/4\" = 1'-0\"", fill=ACCENT_COLOR, font=font_b)
    draw.text((width - 260, box_y1 + 44), "NORTH: UP  |  SHEET A-101", fill=MUTED_COLOR, font=font_r)


def build_two_story_house_image() -> Image.Image:
    """Create a 2-story 40x35 ft single-family house architectural plan."""
    w, h = 1400, 980
    img = Image.new("RGB", (w, h), BG_COLOR)
    draw = ImageDraw.Draw(img)
    _draw_grid(draw, w, h)

    font_title = _load_font(24, bold=True)
    font_b = _load_font(16, bold=True)
    font_r = _load_font(14, bold=False)

    draw.text((40, 36), "ARCHITECTURAL FLOOR PLAN - 2-STORY RESIDENCE (40'-0\" x 35'-0\")", fill=TEXT_COLOR, font=font_title)
    draw.text((40, 68), "FOOTPRINT: 1,400 SQ FT  |  TOTAL CONDITIONED AREA: 2,400 SQ FT  |  2 STORIES", fill=ACCENT_COLOR, font=font_b)

    # First Floor (Left side): 40x35 -> 560x490 px (14 px/ft)
    fx1, fy1, fx2, fy2 = 80, 140, 640, 630
    draw.rectangle([(fx1, fy1), (fx2, fy2)], outline=WALL_COLOR, width=6)
    draw.text((fx1, fy1 - 28), "FIRST FLOOR PLAN (1,400 SQ FT)", fill=TEXT_COLOR, font=font_b)

    # Interior walls (First Floor)
    # Garage at bottom-left (20x20 -> 280x280)
    gx2, gy1 = fx1 + 280, fy2 - 280
    draw.line([(gx2, gy1), (gx2, fy2)], fill=WALL_COLOR, width=5)
    draw.line([(fx1, gy1), (gx2, gy1)], fill=WALL_COLOR, width=5)
    # Kitchen top-left (20x15 -> 280x210)
    draw.line([(gx2, fy1), (gx2, gy1)], fill=WALL_COLOR, width=4)
    # Living / Dining right half (20x26), Bath/Foyer bottom-right
    draw.line([(gx2, fy1 + 350), (fx2, fy1 + 350)], fill=WALL_COLOR, width=4)
    draw.line([(gx2 + 130, fy1 + 350), (gx2 + 130, fy2)], fill=WALL_COLOR, width=4)

    # Stairs
    _draw_stairs(draw, gx2 + 10, fy1 + 240, gx2 + 90, fy1 + 345, steps=9)

    # Windows & Doors
    _draw_window(draw, fx1 + 70, fy1, fx1 + 210, fy1)
    _draw_window(draw, gx2 + 70, fy1, gx2 + 210, fy1)
    _draw_window(draw, fx2, fy1 + 80, fx2, fy1 + 240)
    _draw_door(draw, (gx2 + 165, fy2), 42, 180, 270, (gx2 + 165, fy2 - 42))
    _draw_door(draw, (gx2, gy1 + 20), 36, 90, 180, (gx2 - 36, gy1 + 20))
    # Garage double door
    draw.line([(fx1 + 35, fy2), (fx1 + 245, fy2)], fill=MUTED_COLOR, width=8)
    draw.text((fx1 + 80, fy2 + 8), "16'x7' GARAGE DOOR", fill=MUTED_COLOR, font=font_r)

    _draw_room_label(draw, fx1 + 140, fy1 + 105, "KITCHEN & NOOK", "20' x 15'", font_b, font_r)
    _draw_room_label(draw, gx2 + 140, fy1 + 160, "LIVING / GREAT ROOM", "20' x 25'", font_b, font_r)
    _draw_room_label(draw, fx1 + 140, gy1 + 140, "2-CAR GARAGE", "20' x 20'", font_b, font_r)
    _draw_room_label(draw, gx2 + 65, fy1 + 420, "POWDER", "9' x 10'", font_b, font_r)
    _draw_room_label(draw, gx2 + 205, fy1 + 420, "FOYER", "11' x 10'", font_b, font_r)

    _draw_dimension_h(draw, fx1, fx2, fy1 - 48, "40'-0\"", font_b)
    _draw_dimension_v(draw, fx1 - 36, fy1, fy2, "35'-0\"", font_b)

    # Second Floor (Right side): 40x25 -> 560x350 (1,000 sq ft over living + kitchen)
    sx1, sy1, sx2, sy2 = 760, 140, 1320, 490
    draw.rectangle([(sx1, sy1), (sx2, sy2)], outline=WALL_COLOR, width=6)
    draw.text((sx1, sy1 - 28), "SECOND FLOOR PLAN (1,000 SQ FT)", fill=TEXT_COLOR, font=font_b)

    draw.line([(sx1 + 260, sy1), (sx1 + 260, sy2)], fill=WALL_COLOR, width=4)
    draw.line([(sx1 + 260, sy1 + 175), (sx2, sy1 + 175)], fill=WALL_COLOR, width=4)
    draw.line([(sx1 + 130, sy1 + 220), (sx1 + 260, sy1 + 220)], fill=WALL_COLOR, width=4)
    draw.line([(sx1 + 130, sy1 + 220), (sx1 + 130, sy2)], fill=WALL_COLOR, width=4)

    _draw_stairs(draw, sx1 + 190, sy1 + 240, sx1 + 255, sy2 - 10, steps=9)
    _draw_window(draw, sx1 + 60, sy1, sx1 + 180, sy1)
    _draw_window(draw, sx1 + 330, sy1, sx1 + 450, sy1)
    _draw_window(draw, sx2, sy1 + 220, sx2, sy1 + 310)
    _draw_door(draw, (sx1 + 260, sy1 + 70), 34, 90, 180, (sx1 + 226, sy1 + 70))
    _draw_door(draw, (sx1 + 260, sy1 + 250), 34, 270, 360, (sx1 + 294, sy1 + 250))

    _draw_room_label(draw, sx1 + 130, sy1 + 110, "PRIMARY SUITE", "18' x 16'", font_b, font_r)
    _draw_room_label(draw, sx1 + 65, sy1 + 285, "PRIMARY BATH", "9' x 9'", font_b, font_r)
    _draw_room_label(draw, sx1 + 410, sy1 + 90, "BEDROOM 2", "21' x 12'", font_b, font_r)
    _draw_room_label(draw, sx1 + 410, sy1 + 260, "BEDROOM 3 & BATH", "21' x 12'", font_b, font_r)

    _draw_dimension_h(draw, sx1, sx2, sy1 - 48, "40'-0\"", font_b)
    _draw_dimension_v(draw, sx2 + 34, sy1, sy2, "25'-0\"", font_b)

    # Roof & Foundation callout box
    draw.rectangle([(760, 535), (1320, 790)], outline=ACCENT_COLOR, width=2, fill=(240, 253, 250))
    draw.text((780, 552), "STRUCTURAL & ENVELOPE CALLOUTS", fill=ACCENT_COLOR, font=font_b)
    callouts = [
        "- FOUNDATION: 4\" Reinforced Poured Concrete Slab on Grade + Footings",
        "- FRAMING: 2x4 & 2x6 SPF Kiln-Dried Studs @ 16\" O.C., Engineered Trusses",
        "- ROOFING: 6:12 Gable Pitch, 30-Yr Architectural Asphalt Shingles + Ridge Vent",
        "- EXTERIOR: Fiber Cement Lap Siding, Vinyl Double-Pane Low-E Windows (14)",
        "- INSULATION: R-19 Walls, R-38 Attic Blown Fiberglass",
        "- MEP: 200A Electrical Panel, 3.5-Ton Central HVAC Heat Pump, PEX Plumbing",
        "- INTERIOR: 1/2\" Drywall, Engineered Hardwood & Tile Flooring, 16 Doors",
    ]
    cy = 584
    for c in callouts:
        draw.text((780, cy), c, fill=TEXT_COLOR, font=font_r)
        cy += 26

    _draw_title_block(
        draw,
        w,
        h,
        "PROJECT: OAKRIDGE 2-STORY SINGLE-FAMILY HOUSE (2,400 SQ FT)",
        [
            "DIMENSIONS: 40' x 35' Footprint | 2 Stories | 3 Bedrooms | 2.5 Bathrooms | 2-Car Garage",
            "STRUCTURAL SPEC: Slab Foundation, Wood Framing, Asphalt Shingle Roof, Fiber Cement Exterior",
        ],
        font_title,
        font_b,
        font_r,
    )
    return img


def build_cottage_image() -> Image.Image:
    """Create a 1-story 30x28 ft cottage floorplan."""
    w, h = 1120, 840
    img = Image.new("RGB", (w, h), BG_COLOR)
    draw = ImageDraw.Draw(img)
    _draw_grid(draw, w, h)

    font_title = _load_font(22, bold=True)
    font_b = _load_font(15, bold=True)
    font_r = _load_font(13, bold=False)

    draw.text((40, 36), "1-STORY COTTAGE FLOOR PLAN (30'-0\" x 28'-0\")", fill=TEXT_COLOR, font=font_title)
    draw.text((40, 66), "FOOTPRINT: 840 SQ FT  |  CONDITIONED: 840 SQ FT  |  1 STORY  |  2 BED / 1 BATH", fill=ACCENT_COLOR, font=font_b)

    # 30x28 @ 16px/ft = 480x448
    x1, y1, x2, y2 = 120, 150, 600, 598
    draw.rectangle([(x1, y1), (x2, y2)], outline=WALL_COLOR, width=6)
    # Front Porch (18x6)
    draw.rectangle([(x1 + 96, y2), (x1 + 384, y2 + 72)], outline=WALL_COLOR, width=3)
    draw.text((x1 + 175, y2 + 28), "COVERED PORCH (18' x 6')", fill=MUTED_COLOR, font=font_r)

    # Partitions
    draw.line([(x1 + 250, y1), (x1 + 250, y2)], fill=WALL_COLOR, width=4)
    draw.line([(x1, y1 + 210), (x1 + 250, y1 + 210)], fill=WALL_COLOR, width=4)
    draw.line([(x1 + 250, y1 + 180), (x2, y1 + 180)], fill=WALL_COLOR, width=4)
    draw.line([(x1 + 250, y1 + 300), (x2, y1 + 300)], fill=WALL_COLOR, width=4)

    _draw_window(draw, x1 + 60, y1, x1 + 170, y1)
    _draw_window(draw, x2, y1 + 45, x2, y1 + 135)
    _draw_window(draw, x2, y1 + 335, x2, y1 + 415)
    _draw_window(draw, x1 + 50, y2, x1 + 140, y2)
    _draw_door(draw, (x1 + 180, y2), 36, 180, 270, (x1 + 180, y2 - 36))

    _draw_room_label(draw, x1 + 125, y1 + 105, "KITCHEN", "15' x 13'", font_b, font_r)
    _draw_room_label(draw, x1 + 125, y1 + 330, "LIVING ROOM", "15' x 15'", font_b, font_r)
    _draw_room_label(draw, x1 + 365, y1 + 90, "BEDROOM 1", "15' x 11'", font_b, font_r)
    _draw_room_label(draw, x1 + 365, y1 + 240, "FULL BATH", "15' x 7'", font_b, font_r)
    _draw_room_label(draw, x1 + 365, y1 + 375, "BEDROOM 2", "15' x 10'", font_b, font_r)

    _draw_dimension_h(draw, x1, x2, y1 - 36, "30'-0\"", font_b)
    _draw_dimension_v(draw, x1 - 36, y1, y2, "28'-0\"", font_b)

    # Right callout box
    draw.rectangle([(660, 150), (1060, 598)], outline=ACCENT_COLOR, width=2, fill=(240, 253, 250))
    draw.text((680, 172), "COTTAGE SPECIFICATION", fill=ACCENT_COLOR, font=font_b)
    specs = [
        "Stories: 1 Story",
        "Footprint: 30' x 28' (840 sq ft)",
        "Foundation: Concrete Slab on Grade",
        "Framing: 2x4 Spruce-Pine-Fir Studs",
        "Roof: 5:12 Standing Seam Metal",
        "Exterior: Cedar Clapboard Siding",
        "Windows: 8 Energy Star Casement",
        "Doors: 6 Solid Core Interior + 2 Ext",
        "HVAC: 2-Zone Ductless Mini-Split",
        "Plumbing: 1 Full Bath + Kitchen",
        "Electrical: 150A Service Panel",
    ]
    sy = 212
    for s in specs:
        draw.text((680, sy), f"- {s}", fill=TEXT_COLOR, font=font_r)
        sy += 30

    _draw_title_block(
        draw,
        w,
        h,
        "PROJECT: PINECREST 1-STORY COTTAGE (840 SQ FT)",
        [
            "DIMENSIONS: 30' x 28' | 1 Story | 2 Bedrooms | 1 Bath | Covered Front Porch",
            "FINISHES: Concrete Slab, Metal Roof, Cedar Siding, Mini-Split HVAC",
        ],
        font_title,
        font_b,
        font_r,
    )
    return img


def build_townhome_image() -> Image.Image:
    """Create a 3-story 24x42 ft modern residence diagram."""
    w, h = 1260, 880
    img = Image.new("RGB", (w, h), BG_COLOR)
    draw = ImageDraw.Draw(img)
    _draw_grid(draw, w, h)

    font_title = _load_font(22, bold=True)
    font_b = _load_font(15, bold=True)
    font_r = _load_font(13, bold=False)

    draw.text((40, 36), "MODERN 3-STORY TOWNHOME PLAN (24'-0\" x 42'-0\")", fill=TEXT_COLOR, font=font_title)
    draw.text((40, 66), "FOOTPRINT: 1,008 SQ FT  |  CONDITIONED: 2,680 SQ FT  |  3 STORIES  |  3 BED / 3.5 BATH", fill=ACCENT_COLOR, font=font_b)

    levels = [
        ("LEVEL 1: ENTRY & GARAGE", [("TANDEM GARAGE", "20' x 22'"), ("FLEX OFFICE + BATH", "20' x 18'")]),
        ("LEVEL 2: MAIN LIVING", [("OPEN KITCHEN & ISLAND", "24' x 18'"), ("GREAT ROOM + BALCONY", "24' x 24'")]),
        ("LEVEL 3: BEDROOM SUITE", [("PRIMARY SUITE & BATH", "24' x 20'"), ("2 GUEST BEDS + LAUNDRY", "24' x 22'")]),
    ]
    start_x = 80
    box_w = 270
    box_h = 460
    gap = 55
    for idx, (lvl_title, rooms) in enumerate(levels):
        bx1 = start_x + idx * (box_w + gap)
        by1 = 155
        bx2 = bx1 + box_w
        by2 = by1 + box_h
        draw.rectangle([(bx1, by1), (bx2, by2)], outline=WALL_COLOR, width=5)
        draw.text((bx1, by1 - 26), lvl_title, fill=TEXT_COLOR, font=font_b)
        mid_y = by1 + box_h // 2
        draw.line([(bx1, mid_y), (bx2, mid_y)], fill=WALL_COLOR, width=4)
        _draw_stairs(draw, bx2 - 65, mid_y - 60, bx2 - 10, mid_y + 60, steps=8)
        _draw_window(draw, bx1 + 45, by1, bx1 + 195, by1)
        _draw_window(draw, bx1 + 45, by2, bx1 + 195, by2)
        _draw_room_label(draw, bx1 + 115, by1 + 115, rooms[0][0], rooms[0][1], font_b, font_r)
        _draw_room_label(draw, bx1 + 115, mid_y + 115, rooms[1][0], rooms[1][1], font_b, font_r)
        _draw_dimension_h(draw, bx1, bx2, by1 - 52, "24'-0\"", font_b)

    _draw_dimension_v(draw, start_x - 35, 155, 155 + box_h, "42'-0\"", font_b)

    # Specs box on far right
    sx = 1020
    draw.rectangle([(sx, 155), (w - 38, 615)], outline=ACCENT_COLOR, width=2, fill=(240, 253, 250))
    draw.text((sx + 14, 175), "MODERN SPEC", fill=ACCENT_COLOR, font=font_b)
    notes = [
        "3 Stories / Flat Roof",
        "TPO Membrane Roof",
        "Steel Beam + Timber",
        "Stucco & Metal Panels",
        "18 Aluminum Windows",
        "200A Panel + EV Ready",
        "Dual-Zone Heat Pump",
        "Quartz + Oak Flooring",
    ]
    ny = 212
    for n in notes:
        draw.text((sx + 14, ny), f"- {n}", fill=TEXT_COLOR, font=font_r)
        ny += 36

    _draw_title_block(
        draw,
        w,
        h,
        "PROJECT: METRO MODERN 3-STORY TOWNHOME (2,680 SQ FT)",
        [
            "DIMENSIONS: 24' x 42' Footprint | 3 Stories | 3 Bedrooms | 3.5 Baths | Tandem Garage",
            "ENVELOPE: Concrete Slab, Structural Steel + SPF Framing, TPO Flat Roof, Stucco Exterior",
        ],
        font_title,
        font_b,
        font_r,
    )
    return img


def _pdf_escape(text: str) -> str:
    return text.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")


def write_architectural_pdf(path: Path, preview_image: Image.Image) -> None:
    """Write a self-contained PDF 1.4 with crisp embedded text, vectors, and raster plan."""
    page_w, page_h = 792, 612  # US Letter Landscape (points)

    # Scale preview image down cleanly to fit upper/left architectural sheet area
    thumb = preview_image.convert("RGB")
    thumb.thumbnail((700, 490), Image.Resampling.LANCZOS)
    img_w, img_h = thumb.size
    compressed_rgb = zlib.compress(thumb.tobytes(), level=6)

    # Build vector border + embedded text stream
    text_lines = [
        (36, 578, 14, "ARCHITECTURAL FLOOR PLAN SHEET A-101: 2-STORY HOUSE (40 FT x 35 FT)"),
        (36, 558, 10, "Footprint: 1400 sq ft | Conditioned Area: 2400 sq ft | Stories: 2 | Rooms: Kitchen, Living, 3 Bedrooms, 2.5 Baths, 2-Car Garage"),
        (36, 46, 9, "Foundation: Poured Concrete Slab (35 cu yd) | Framing: 2x4 & 2x6 SPF Lumber (480 studs) + Engineered Roof Trusses"),
        (36, 32, 9, "Roofing: 6:12 Pitch Architectural Asphalt Shingles (18 squares) | Exterior: Fiber Cement Siding (2400 sq ft), 14 Low-E Windows, 16 Doors"),
        (36, 18, 9, "MEP & Finishes: 200A Electrical Service, 3.5-Ton HVAC Heat Pump, PEX Plumbing, R-19/R-38 Insulation, 6200 sq ft Drywall"),
    ]
    # Place raster floorplan inside content box (x=46, y=68, width=680, height=476)
    draw_w = 680.0
    draw_h = round(draw_w * (img_h / img_w), 2)
    if draw_h > 476.0:
        draw_h = 476.0
        draw_w = round(draw_h * (img_w / img_h), 2)
    draw_x = round((page_w - draw_w) / 2.0, 2)
    draw_y = 66.0

    content_parts = [
        "0.11 0.15 0.21 RG 1.5 w 20 12 752 588 re S",
        f"q {draw_w} 0 0 {draw_h} {draw_x} {draw_y} cm /Im1 Do Q",
        "0.08 0.11 0.16 rg",
    ]
    for tx, ty, size, txt in text_lines:
        font_key = "/F2" if size >= 12 else "/F1"
        content_parts.append(f"BT {font_key} {size} Tf {tx} {ty} Td ({_pdf_escape(txt)}) Tj ET")

    content_bytes = "\n".join(content_parts).encode("latin-1")

    objects = [
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
        (
            f"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w} {page_h}] "
            "/Resources << /Font << /F1 4 0 R /F2 5 0 R >> /XObject << /Im1 6 0 R >> >> "
            "/Contents 7 0 R >>\nendobj\n"
        ).encode("ascii"),
        b"4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n",
        b"5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>\nendobj\n",
        (
            f"6 0 obj\n<< /Type /XObject /Subtype /Image /Width {img_w} /Height {img_h} "
            f"/ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {len(compressed_rgb)} >>\n"
            "stream\n"
        ).encode("ascii")
        + compressed_rgb
        + b"\nendstream\nendobj\n",
        (
            f"7 0 obj\n<< /Length {len(content_bytes)} >>\nstream\n".encode("ascii")
            + content_bytes
            + b"\nendstream\nendobj\n"
        ),
    ]

    pdf = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = [0]
    for obj in objects:
        offsets.append(len(pdf))
        pdf.extend(obj)

    xref_pos = len(pdf)
    pdf.extend(f"xref\n0 {len(objects) + 1}\n".encode("ascii"))
    pdf.extend(b"0000000000 65535 f \n")
    for off in offsets[1:]:
        pdf.extend(f"{off:010d} 00000 n \n".encode("ascii"))
    pdf.extend(
        f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n".encode(
            "ascii"
        )
    )
    path.write_bytes(bytes(pdf))


def generate_all(output_dir: Path = FIXTURES_DIR) -> dict[str, Path]:
    output_dir.mkdir(parents=True, exist_ok=True)

    house_img = build_two_story_house_image()
    cottage_img = build_cottage_image()
    townhome_img = build_townhome_image()

    png_path = output_dir / "sample_house_2story.png"
    jpg_path = output_dir / "sample_cottage_1story.jpg"
    webp_path = output_dir / "sample_modern_townhome.webp"
    pdf_path = output_dir / "sample_house_plan.pdf"
    corrupt_path = output_dir / "corrupt_fake.png"

    house_img.save(png_path, format="PNG", optimize=True)
    cottage_img.convert("RGB").save(jpg_path, format="JPEG", quality=92)
    townhome_img.save(webp_path, format="WEBP", quality=90)
    write_architectural_pdf(pdf_path, house_img)
    corrupt_path.write_bytes(b"NOT_A_REAL_PNG_MAGIC_HEADER_CORRUPT_PAYLOAD_0000")

    return {
        "png": png_path,
        "jpg": jpg_path,
        "webp": webp_path,
        "pdf": pdf_path,
        "corrupt": corrupt_path,
    }


if __name__ == "__main__":
    generated = generate_all()
    for kind, path in generated.items():
        print(f"{kind}: {path} ({path.stat().st_size} bytes)")
