from __future__ import annotations

import base64
from dataclasses import dataclass
from io import BytesIO
from pathlib import Path
import re
from typing import Optional

import pypdfium2 as pdfium
from PIL import Image, ImageEnhance, ImageFilter, ImageOps, ImageStat

from app.schemas import ImageQualityReport, PermitSpecsDetected


MAX_DIAGRAM_BYTES = 50 * 1024 * 1024  # 50 MB (supports full multi-page permit sets)
MAX_PDF_SCAN_PAGES = 25
VISION_MAX_EDGE = 1400
OLLAMA_VISION_MAX_EDGE = 768
PREVIEW_MAX_EDGE = 1040
PDF_RENDER_DPI = 145

# Decompression bomb protection (SPEC Section 4.4)
Image.MAX_IMAGE_PIXELS = 40_000_000

EXTENSION_TO_FORMAT = {
    ".png": "png",
    ".jpg": "jpg",
    ".jpeg": "jpg",
    ".webp": "webp",
    ".pdf": "pdf",
}

_LAPLACIAN_KERNEL = ImageFilter.Kernel(
    size=(3, 3),
    kernel=(-1, -1, -1, -1, 8, -1, -1, -1, -1),
    scale=1,
    offset=0,
)

# US / International residential street-address extraction patterns for blueprints & title blocks
_US_STREET_TYPES = (
    r"ST\.?|STREET|AVE\.?|AVENUE|RD\.?|ROAD|DR\.?|DRIVE|LN\.?|LANE|CT\.?|COURT|"
    r"BLVD\.?|BOULEVARD|PL\.?|PLACE|WAY|CIR\.?|CIRCLE|PKWY\.?|PARKWAY|TER\.?|TERRACE|TRL\.?|TRAIL"
)
_US_STATE_RE = (
    r"AL|AK|AZ|AR|CA|CO|CT|DE|FL|GA|HI|ID|IL|IN|IA|KS|KY|LA|ME|MD|MA|MI|MN|MS|MO|MT|NE|NV|NH|NJ|NM|NY|"
    r"NC|ND|OH|OK|OR|PA|RI|SC|SD|TN|TX|UT|VT|VA|WA|WV|WI|WY|DC|"
    r"ALABAMA|ALASKA|ARIZONA|ARKANSAS|CALIFORNIA|COLORADO|CONNECTICUT|DELAWARE|FLORIDA|GEORGIA|HAWAII|"
    r"IDAHO|ILLINOIS|INDIANA|IOWA|KANSAS|KENTUCKY|LOUISIANA|MAINE|MARYLAND|MASSACHUSETTS|MICHIGAN|"
    r"MINNESOTA|MISSISSIPPI|MISSOURI|MONTANA|NEBRASKA|NEVADA|NEW\s+HAMPSHIRE|NEW\s+JERSEY|NEW\s+MEXICO|"
    r"NEW\s+YORK|NORTH\s+CAROLINA|NORTH\s+DAKOTA|OHIO|OKLAHOMA|OREGON|PENNSYLVANIA|RHODE\s+ISLAND|"
    r"SOUTH\s+CAROLINA|SOUTH\s+DAKOTA|TENNESSEE|TEXAS|UTAH|VERMONT|VIRGINIA|WASHINGTON|WEST\s+VIRGINIA|"
    r"WISCONSIN|WYOMING"
)
_ADDRESS_US_RE = re.compile(
    rf"\b(\d{{1,6}}\s+[A-Za-z0-9][A-Za-z0-9\s\.\-\']{{2,38}}?\s+(?:{_US_STREET_TYPES})"
    rf"[\.,]?(?:\s+|\s*,\s*)[A-Za-z][A-Za-z\s\.\-\']{{1,26}}?(?:\s*,\s*|\s+)(?:{_US_STATE_RE})\.?\s+\d{{5}}(?:-\d{{4}})?)\b",
    flags=re.IGNORECASE,
)
_ADDRESS_INTL_RE = re.compile(
    r"\b((?:Plot|No\.?|House)?\s*\d{1,5}[A-Za-z]?\s+[A-Za-z0-9][A-Za-z0-9\s\.\-\']{3,42}?\s+"
    r"(?:Street|St|Road|Rd|Avenue|Ave|Close|Crescent|Way|Lane|Drive|Estate|Phase\s+\d)\s*,\s*"
    r"[A-Za-z][A-Za-z\s\-]{2,30}(?:,\s*[A-Za-z\s0-9\-]{2,25})?)\b",
    flags=re.IGNORECASE,
)


class DiagramLoaderError(Exception):
    def __init__(self, message: str, error_code: str = "INVALID_DIAGRAM_FILE", status_code: int = 400):
        super().__init__(message)
        self.message = message
        self.error_code = error_code
        self.status_code = status_code


@dataclass(frozen=True)
class LoadedDiagram:
    filename: str
    format: str
    page_count: int
    vision_png_bytes: bytes
    vision_base64: str
    preview_data_url: str
    pdf_text: str
    width: int
    height: int
    selected_page: int = 1
    fast_vision_base64: str = ""
    image_quality: Optional[ImageQualityReport] = None
    detected_address: Optional[str] = None
    permit_specs: Optional[PermitSpecsDetected] = None
    preview_image: Optional[Image.Image] = None


_ARCHITECTURAL_ROOM_PATTERNS: tuple[tuple[str, str], ...] = (
    (r"\b(?:primary|master)\s+bed(?:room)?\b", "Primary Bedroom"),
    (r"\b(?:primary|master)\s+bath(?:room)?\b", "Primary Bath"),
    (r"\bkitchen(?:\s*/\s*dining)?\b", "Kitchen"),
    (r"\bdining\s*(?:room|area)\b", "Dining Room"),
    (r"\bliving\s*(?:room|area)\b", "Living Room"),
    (r"\bfamily\s*room\b", "Family Room"),
    (r"\bgreat\s*room\b", "Great Room"),
    (r"\brec(?:reation)?\s*room\b", "Rec Room"),
    (r"\bbedroom\s*#?\s*2\b|\bbed\s*2\b", "Bedroom 2"),
    (r"\bbedroom\s*#?\s*3\b|\bbed\s*3\b", "Bedroom 3"),
    (r"\bbedroom\s*#?\s*4\b|\bbed\s*4\b", "Bedroom 4"),
    (r"\bbedroom\s*#?\s*1\b|\bbed\s*1\b", "Bedroom 1"),
    (r"\bpowder\s*room\b|\bhalf\s*bath\b", "Powder Room"),
    (r"\b(?:hall|main|guest|full)\s*bath(?:room)?\b", "Full Bath"),
    (r"\blaundry(?:\s*room)?\b", "Laundry Room"),
    (r"\bmud\s*room\b", "Mudroom"),
    (r"\bpantry\b", "Pantry"),
    (r"\bfoyer\b|\bentry\s*hall\b", "Foyer"),
    (r"\b(?:home\s+)?office\b|\bstudy\b|\bden\b", "Office / Study"),
    (r"\bsun\s*room\b", "Sunroom"),
    (r"\bfinished\s+basement\b|\blower\s+level\b", "Lower Level / Basement"),
    (r"\bgarage\b", "Garage"),
    (r"\butility(?:\s*room)?\b|\bmechanical\s*room\b", "Utility / Mechanical"),
)

_PLAN_FEATURE_PATTERNS: tuple[tuple[str, str], ...] = (
    (r"\b(?:lvl|steel|flush)\s+(?:beam|header)\b|\bremove\s+(?:load[\s-]bearing|bearing)\s+wall\b", "Structural LVL / Steel Beam Wall Removal"),
    (r"\b(?:gas|wood[\s-]burning|direct[\s-]vent)\s+fireplace\b", "Direct-Vent Gas Fireplace"),
    (r"\bkitchen\s+island\b|\bwaterfall\s+island\b", "Custom Kitchen Island & Countertop"),
    (r"\bskylight(?:s)?\b", "Architectural Skylight Assembly"),
    (r"\b(?:rear|composite|wood)\s+deck\b|\bdeck\s+addition\b", "Exterior Composite / Timber Deck"),
    (r"\bheated\s+(?:tile\s+)?floor(?:ing|s)?\b|\bradiant\s+floor\b", "Radiant Heated Bath Flooring"),
    (r"\bsolar\s+(?:pv|panel|array)\b", "Rooftop Solar PV Array"),
    (r"\bev\s+charger\b|\blevel\s*2\s+charger\b", "240V EV Charger Dedicated Circuit"),
    (r"\bwalk[\s-]in\s+shower\b|\bframeless\s+glass\s+shower\b", "Custom Tiled Walk-In Glass Shower"),
    (r"\bfreestanding\s+(?:soaking\s+)?tub\b", "Freestanding Soaking Tub"),
    (r"\bstandby\s+generator\b|\bwhole[\s-]house\s+generator\b", "Whole-House Standby Generator"),
    (r"\b(?:lead|asbestos)\s+(?:testing|abatement|remediation)\b", "Lead / Asbestos Testing & Safe Abatement"),
)


def extract_permit_specs_from_text(full_text: str) -> PermitSpecsDetected:
    """Deterministically extract key cost-driving specs, rooms, and renovation/addition cues from plan text."""
    if not full_text or len(full_text.strip()) < 20:
        return PermitSpecsDetected()

    low = " ".join(full_text.lower().split())
    drivers: list[str] = []

    has_sprinkler = any(k in low for k in ("nfpa 13d", "nfpa-13d", "fire sprinkler", "automatic sprinkler", "residential sprinkler"))
    if has_sprinkler:
        drivers.append("Mandatory NFPA 13D Automatic Residential Fire Sprinkler System")

    has_wssc = any(k in low for k in ("wssc", "public water", "water and sewer", "water & sewer", "sewer connection"))
    if has_wssc:
        drivers.append("Public Water & Sewer Connection / WSSC Utility Tap Charges")

    has_geotech = any(k in low for k in ("geotechnical engineer", "soils engineer", "bearing capacity", "soil testing", "soil certification"))
    if has_geotech:
        drivers.append("Licensed Geotechnical Engineer Soil Testing & Footing Certification")

    has_brick = any(k in low for k in ("brick veneer", "4\" brick", "4-inch brick", "masonry veneer", "steel lintel"))
    if has_brick:
        drivers.append("Front Brick Veneer Facade on Concrete Ledge with Steel Lintels")

    has_basement = any(k in low for k in ("lower level plan", "finished basement", "basement wall", "drain tile", "sump pump", "8\" conc", "10\" conc"))
    if has_basement:
        drivers.append("Poured Concrete Basement / Lower-Level Walls, Waterproofing & Drain Tile")

    # Detect Renovation / Remodel / Demolition / Existing-to-Remain / Addition plan cues
    renovation_sheets: list[str] = []
    renovation_cues: list[str] = []

    has_demo = bool(
        re.search(
            r"\b(?:demolition\s+plan|demo\s+plan|selective\s+demolition|demo\s+notes|"
            r"remove\s+existing|to\s+be\s+demolished|wall\s+to\s+be\s+removed|tear[\s-]out|"
            r"sheet\s+a?d[\-\.]?0?1|gut\s+renovation|gut\s+remodel)\b",
            low,
        )
    )
    if has_demo:
        renovation_sheets.append("Demolition Plan")
        renovation_cues.append("Selective demolition / removal callouts detected on plan")

    # Architectural existing-to-remain cues (avoid false positives from civil 'existing grade' or 'existing water main')
    has_existing_to_remain = bool(
        re.search(
            r"\b(?:existing\s+to\s+remain|e\.t\.r\.|existing\s+floor\s+plan|existing\s+plan|"
            r"existing\s+wall(?:s)?\s+to\s+remain|existing\s+roof\s+to\s+remain|existing\s+foundation\s+to\s+remain|"
            r"existing\s+kitchen|existing\s+bath(?:room)?|existing\s+residence|match\s+existing)\b",
            low,
        )
    )
    if has_existing_to_remain:
        renovation_sheets.append("Existing Conditions / Existing-to-Remain")
        renovation_cues.append("Existing structure / elements to remain identified")

    has_proposed_remodel = bool(
        re.search(
            r"\b(?:proposed\s+(?:remodel|renovation|alteration)|interior\s+alteration|"
            r"alteration\s+permit|kitchen\s+(?:remodel|renovation)|bath(?:room)?\s+(?:remodel|renovation)|"
            r"home\s+renovation|house\s+remodel|residential\s+remodel|residential\s+renovation|"
            r"basement\s+finish(?:ing)?|remodel\s+plan|renovation\s+plan|alteration\s+plan)\b",
            low,
        )
    )
    if has_proposed_remodel:
        renovation_sheets.append("Proposed Remodel / Alteration Plan")
        renovation_cues.append("Proposed remodel / interior alteration scope detected")

    has_addition = bool(
        re.search(
            r"\b(?:new\s+addition|proposed\s+addition|rear\s+addition|side\s+addition|"
            r"(?:second|2nd)[\s-]story\s+addition|room\s+addition|addition\s*(?:&|and|/)\s*(?:remodel|renovation|alteration)|"
            r"bump[\s-]out\s+addition|addition\s+plan)\b",
            low,
        )
    )
    if has_addition:
        renovation_sheets.append("Addition Scope")
        renovation_cues.append("Structural building addition + tie-in scope detected")

    has_structural_mod = bool(
        re.search(
            r"\b(?:lvl\s+beam|steel\s+beam|flush\s+beam|load[\s-]bearing\s+wall|remove\s+bearing\s+wall|"
            r"structural\s+header|temporary\s+shoring|structural\s+alteration)\b",
            low,
        )
    )
    if has_structural_mod:
        renovation_cues.append("Structural load-bearing wall / LVL or steel beam modification detected")

    has_new_build_explicit = bool(
        re.search(
            r"\b(?:new\s+single[\s-]family|new\s+residence|new\s+dwelling|new\s+construction\s+permit|"
            r"proposed\s+new\s+dwelling|new\s+house\s+construction)\b",
            low,
        )
    )

    detected_mode: str = "new_build"
    detected_scope: Optional[str] = None
    if has_addition:
        detected_mode = "addition_remodel"
        detected_scope = "structural_remodel"
        drivers.append("Addition + Remodel Scope (New Addition Shell + Existing Building Tie-In)")
    elif (has_proposed_remodel or (has_demo and has_existing_to_remain)) and not (
        has_new_build_explicit and not has_demo and not has_proposed_remodel
    ):
        detected_mode = "renovation"
        if has_structural_mod:
            detected_scope = "structural_remodel"
        elif re.search(r"\b(?:basement\s+finish|finish\s+basement|lower\s+level\s+remodel)\b", low) and not re.search(
            r"\bkitchen\s+remodel\b", low
        ):
            detected_scope = "basement_finish"
        elif re.search(r"\b(?:kitchen\s+(?:remodel|renovation)|bath(?:room)?\s+(?:remodel|renovation))\b", low) and not re.search(
            r"\b(?:whole[\s-]home|whole[\s-]house|full\s+gut|interior\s+gut)\b", low
        ):
            detected_scope = "kitchen_bath"
        elif re.search(r"\b(?:cosmetic|paint\s+and\s+flooring|refresh\s+only|finish\s+refresh)\b", low) and not has_demo:
            detected_scope = "cosmetic_refresh"
        else:
            detected_scope = "interior_gut"
        drivers.append(f"Renovation / Alteration Plan Detected ({detected_scope.replace('_', ' ').title()})")

    # Parse explicit floor areas printed on cover sheet / plan notes
    upper_sf: Optional[float] = None
    lower_sf: Optional[float] = None
    total_sf: Optional[float] = None
    disturbed_sf: Optional[float] = None
    affected_sf: Optional[float] = None
    addition_sf: Optional[float] = None

    m_upper = re.search(r"(?:upper|main|first)\s+(?:level|floor)[^0-9]{0,25}([1-9],?\d{2,3})\s*(?:sq\.?\s*ft|sf\b)", low)
    if m_upper:
        upper_sf = float(m_upper.group(1).replace(",", ""))

    m_lower = re.search(r"(?:lower\s+level|finished\s+basement|basement)[^0-9]{0,25}([1-9],?\d{2,3})\s*(?:sq\.?\s*ft|sf\b)", low)
    if m_lower:
        lower_sf = float(m_lower.group(1).replace(",", ""))

    m_affected = re.search(
        r"(?:renovated|remodel(?:ed)?|alteration|affected|work|scope)\s+(?:area|sq\.?\s*ft|footprint)[^0-9]{0,22}([1-9]\d{1,2},?\d{0,3}|[1-9],?\d{3})\s*(?:sq\.?\s*ft|sf\b)",
        low,
    )
    if m_affected:
        val_aff = float(m_affected.group(1).replace(",", ""))
        if 80.0 <= val_aff <= 25000.0:
            affected_sf = val_aff

    m_add_sf = re.search(
        r"(?:new\s+|proposed\s+)?addition\s+(?:area|sq\.?\s*ft|footprint)?[^0-9]{0,20}([1-9]\d{1,2},?\d{0,3}|[1-9],?\d{3})\s*(?:sq\.?\s*ft|sf\b)",
        low,
    )
    if m_add_sf:
        val_add = float(m_add_sf.group(1).replace(",", ""))
        if 80.0 <= val_add <= 15000.0:
            addition_sf = val_add

    m_total = re.search(r"(?:total\s+(?:finished|living|conditioned|gross|building)\s*(?:area|sq\.?\s*ft)?|total\s+area)[^0-9]{0,20}([1-9],?\d{3})\s*(?:sq\.?\s*ft|sf\b)", low)
    if m_total:
        total_sf = float(m_total.group(1).replace(",", ""))
    elif upper_sf and lower_sf:
        total_sf = round(upper_sf + lower_sf, 1)
    elif affected_sf and detected_mode == "renovation":
        total_sf = affected_sf

    m_dist = re.search(r"(?:disturbed\s+area|area\s+of\s+disturbance)[^0-9]{0,20}([1-9],?\d{3,4})\s*(?:sq\.?\s*ft|sf\b)", low)
    if m_dist:
        disturbed_sf = float(m_dist.group(1).replace(",", ""))
        drivers.append(f"Site Clearing & Sediment Control ({int(disturbed_sf):,} sq ft disturbed area)")

    # Extract actual room names & custom features printed on the plan
    detected_rooms: list[str] = []
    for pat, label in _ARCHITECTURAL_ROOM_PATTERNS:
        if re.search(pat, low) and label not in detected_rooms:
            detected_rooms.append(label)

    plan_notes: list[str] = []
    for pat, label in _PLAN_FEATURE_PATTERNS:
        if re.search(pat, low) and label not in plan_notes:
            plan_notes.append(label)

    return PermitSpecsDetected(
        detected_sqft=total_sf,
        upper_sqft=upper_sf,
        lower_sqft=lower_sf,
        disturbed_area_sqft=disturbed_sf,
        has_fire_sprinkler_nfpa13d=has_sprinkler,
        has_wssc_or_public_utility_tap=has_wssc,
        has_geotech_certification=has_geotech,
        has_brick_veneer=has_brick,
        has_finished_basement=has_basement,
        detected_drivers=drivers,
        detected_project_mode=detected_mode,  # type: ignore[arg-type]
        detected_renovation_scope=detected_scope,
        has_demolition_plan=has_demo,
        has_existing_to_remain=has_existing_to_remain,
        has_addition_scope=has_addition,
        renovation_sheets_detected=renovation_sheets,
        renovation_cues=renovation_cues,
        affected_sqft=affected_sf,
        addition_detected_sqft=addition_sf,
        detected_rooms=detected_rooms[:16],
        plan_extracted_notes=plan_notes[:12],
    )


def extract_residential_address_from_text(raw_text: str) -> Optional[str]:
    """Extract a clean residential street address from blueprint title-block / PDF text."""
    if not raw_text or len(raw_text.strip()) < 10:
        return None

    # Normalize line breaks (common in CAD title blocks where street, city, and state are on separate lines)
    lines = [" ".join(ln.strip().split()) for ln in raw_text.splitlines() if ln.strip()]
    joined_lines = " ".join(lines)

    for candidate_blob in (joined_lines, raw_text):
        m = _ADDRESS_US_RE.search(candidate_blob)
        if m:
            addr = " ".join(m.group(1).split())
            addr = re.sub(r"\s*,\s*", ", ", addr).strip(" ,.-")
            # Ignore architect firm/license lines if accidentally matched
            if not any(bad in addr.lower() for bad in ("license", "expiration", "www.", "http", "copyright")):
                return addr

    m_intl = _ADDRESS_INTL_RE.search(joined_lines)
    if m_intl:
        addr = " ".join(m_intl.group(1).split()).strip(" ,.-")
        if not any(bad in addr.lower() for bad in ("license", "expiration", "www.", "http")):
            return addr

    return None


def _score_image_quality(img: Image.Image) -> tuple[float, float, float, str]:
    """Return (overall_0_100, contrast_0_100, sharpness_0_100, grade)."""
    w, h = img.size
    max_edge = max(w, h)
    min_edge = min(w, h)
    # Resolution score: 1200px+ max edge & 700px+ min edge = 100
    res_score = min(100.0, (max_edge / 1200.0) * 65.0 + (min_edge / 700.0) * 35.0)

    sample = img.convert("L")
    if max(sample.size) > 720:
        sample = _resize_max_edge(sample, 720)

    # Contrast score from p5..p95 dynamic range + non-white ink density
    hist = sample.histogram()
    total_px = max(1, sum(hist))
    cum = 0
    p5, p95 = 0, 255
    found_p5 = False
    for lvl, cnt in enumerate(hist):
        cum += cnt
        frac = cum / total_px
        if not found_p5 and frac >= 0.03:
            p5 = lvl
            found_p5 = True
        if frac >= 0.97:
            p95 = lvl
            break
    dyn_range = max(0, p95 - p5)
    std_val = ImageStat.Stat(sample).stddev[0]
    contrast_score = min(100.0, (dyn_range / 210.0) * 65.0 + min(35.0, (std_val / 48.0) * 35.0))

    # Sharpness score from Laplacian edge energy
    edges = sample.filter(_LAPLACIAN_KERNEL)
    edge_std = ImageStat.Stat(edges).stddev[0]
    sharpness_score = min(100.0, (edge_std / 28.0) * 100.0)

    overall = round(0.35 * res_score + 0.35 * contrast_score + 0.30 * sharpness_score, 1)
    grade = "poor" if overall < 58.0 else ("fair" if overall < 78.0 else "good")
    return overall, round(contrast_score, 1), round(sharpness_score, 1), grade


def _darken_faint_blueprint_lines(img: Image.Image) -> Image.Image:
    """Enhance faint gray CAD lines on light paper while preserving crisp white backgrounds."""
    # Gentle piecewise LUT: pulls faint mid-gray ink (95..220) darker while clamping paper (>=238) clean white
    lut: list[int] = []
    for v in range(256):
        if v >= 238:
            lut.append(255)
        elif v >= 130:
            # Compress faint gray strokes downward by ~28% for legible wall lines & dimension numbers
            mapped = int(round(130 + (v - 130) * 0.78))
            lut.append(max(0, min(255, mapped)))
        else:
            mapped = int(round(v * 0.85))
            lut.append(max(0, min(255, mapped)))
    return img.point(lut * 3)


def assess_and_enhance_diagram(base_rgb: Image.Image) -> tuple[Image.Image, ImageQualityReport]:
    """Inspect diagram image quality; if poor/fair/faint, auto-enhance before AI vision & rendering."""
    score_before, contrast_b, sharp_b, grade_before = _score_image_quality(base_rgb)
    w, h = base_rgb.size
    enhancements: list[str] = []
    out = base_rgb.copy()

    needs_upscale = max(w, h) < 1200
    needs_contrast = contrast_b < 72.0 or grade_before in ("poor", "fair")
    needs_sharpen = sharp_b < 70.0 or grade_before in ("poor", "fair")

    if needs_upscale:
        target_edge = min(1600, max(1280, max(w, h) * 2))
        scale = target_edge / float(max(1, max(w, h)))
        new_size = (max(1, int(round(w * scale))), max(1, int(round(h * scale))))
        out = out.resize(new_size, Image.Resampling.LANCZOS)
        enhancements.append(f"upscaled_{w}x{h}_to_{new_size[0]}x{new_size[1]}")

    if grade_before == "poor":
        # Light median filter cleans JPEG compression speckles before sharpening
        out = out.filter(ImageFilter.MedianFilter(size=3))
        enhancements.append("denoise_speckle_filter")

    if needs_contrast:
        out = ImageOps.autocontrast(out, cutoff=1)
        out = ImageEnhance.Contrast(out).enhance(1.22)
        out = _darken_faint_blueprint_lines(out)
        enhancements.append("auto_contrast_and_cad_line_boost")

    if needs_sharpen:
        out = out.filter(ImageFilter.UnsharpMask(radius=1.6, percent=170, threshold=2))
        enhancements.append("unsharp_mask_sharpen")

    if enhancements:
        score_after, contrast_a, sharp_a, grade_after = _score_image_quality(out)
        # Ensure we never degrade a pristine graphic
        if score_after < score_before - 2.0:
            out = base_rgb.copy()
            score_after, contrast_a, sharp_a, grade_after = score_before, contrast_b, sharp_b, grade_before
            enhancements = []
    else:
        score_after, contrast_a, sharp_a, grade_after = score_before, contrast_b, sharp_b, grade_before

    report = ImageQualityReport(
        quality_score_before=score_before,
        quality_score_after=score_after,
        quality_grade_before=grade_before,  # type: ignore[arg-type]
        quality_grade_after=grade_after,  # type: ignore[arg-type]
        resolution_px=f"{out.width}x{out.height}",
        contrast_score=contrast_a,
        sharpness_score=sharp_a,
        was_enhanced=bool(enhancements),
        enhancements_applied=enhancements,
    )
    return out, report


def _extract_pdf_page_chunk(args: tuple[bytes, int, int]) -> list[tuple[int, str]]:
    """Top-level picklable worker for multiprocess PDF page text extraction on large permit sets."""
    pdf_bytes, start_idx, end_idx = args
    doc = pdfium.PdfDocument(pdf_bytes)
    results: list[tuple[int, str]] = []
    try:
        for idx in range(start_idx, end_idx):
            p = doc[idx]
            try:
                tp = p.get_textpage()
                try:
                    txt = (tp.get_text_range() or "").strip()
                finally:
                    tp.close()
            finally:
                p.close()
            results.append((idx, txt))
    finally:
        doc.close()
    return results


def _score_pdf_page_for_floorplan(page_idx: int, raw_text: str) -> int:
    """Score a PDF sheet to pick the primary floor-plan or proposed remodel sheet from multi-page permit sets."""
    t = " ".join((raw_text or "").upper().split())
    score = 0
    if any(k in t for k in ("PROPOSED FLOOR PLAN", "PROPOSED REMODEL", "REMODEL FLOOR PLAN", "RENOVATION PLAN", "ALTERATION PLAN", "ADDITION FLOOR PLAN")):
        score += 145
    elif any(k in t for k in ("FLOOR PLAN", "LOWER LEVEL PLAN", "UPPER LEVEL PLAN", "FIRST FLOOR", "GROUND FLOOR", "MAIN LEVEL PLAN", "SECOND FLOOR PLAN")):
        score += 120
    if any(k in t for k in ("DEMOLITION PLAN", "DEMO PLAN")):
        score += 65
    if any(k in t for k in ("BEDROOM", "KITCHEN", "LIVING", "BATH", "GARAGE")):
        score += 35
    if any(k in t for k in ("FOUNDATION PLAN", "FLOOR FRAMING PLAN", "ROOF PLAN", "ELEVATION PLAN")):
        score += 25
    if any(k in t for k in ("COVER SHEET", "A00", "GENERAL NOTES", "CODE NOTES", "GEOTECHNICAL ENGINEER")):
        score -= 40
    if len(t) > 4500:
        score -= 30
    if page_idx == 0:
        score += 5
    return score


def _detect_magic_format(data: bytes) -> str | None:
    if len(data) >= 8 and data[:8] == b"\x89PNG\r\n\x1a\n":
        return "png"
    if len(data) >= 3 and data[:3] == b"\xff\xd8\xff":
        return "jpg"
    if len(data) >= 12 and data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return "webp"
    if len(data) >= 5 and data[:5] == b"%PDF-":
        return "pdf"
    return None


def _to_rgb_white_bg(img: Image.Image) -> Image.Image:
    img = ImageOps.exif_transpose(img)
    if img.mode in ("RGBA", "LA") or (img.mode == "P" and "transparency" in img.info):
        rgba = img.convert("RGBA")
        background = Image.new("RGB", rgba.size, (255, 255, 255))
        background.paste(rgba, mask=rgba.split()[3])
        return background
    if img.mode != "RGB":
        return img.convert("RGB")
    return img


def _resize_max_edge(img: Image.Image, max_edge: int) -> Image.Image:
    w, h = img.size
    longest = max(w, h)
    if longest <= max_edge:
        return img.copy()
    scale = max_edge / float(longest)
    new_size = (max(1, int(round(w * scale))), max(1, int(round(h * scale))))
    return img.resize(new_size, Image.Resampling.LANCZOS)


def _encode_png(img: Image.Image) -> bytes:
    buf = BytesIO()
    img.save(buf, format="PNG", optimize=True)
    return buf.getvalue()


def load_diagram_bytes(filename: str, data: bytes) -> LoadedDiagram:
    safe_name = Path(filename or "diagram").name
    ext = Path(safe_name).suffix.lower()
    if ext not in EXTENSION_TO_FORMAT:
        raise DiagramLoaderError(
            f"Unsupported diagram extension '{ext}'. Allowed: .png, .jpg, .jpeg, .webp, .pdf."
        )
    if not data:
        raise DiagramLoaderError("Uploaded diagram file is empty.")
    if len(data) > MAX_DIAGRAM_BYTES:
        raise DiagramLoaderError(
            f"Diagram file exceeds maximum size of {MAX_DIAGRAM_BYTES // (1024 * 1024)} MB."
        )

    expected_fmt = EXTENSION_TO_FORMAT[ext]
    actual_fmt = _detect_magic_format(data)
    if actual_fmt != expected_fmt:
        raise DiagramLoaderError(
            f"File content magic bytes ({actual_fmt or 'unknown'}) do not match '{ext}' extension."
        )

    pdf_text = ""
    detected_address: Optional[str] = None
    permit_specs: Optional[PermitSpecsDetected] = None
    page_count = 1
    selected_page = 1

    if actual_fmt == "pdf":
        doc = None
        try:
            doc = pdfium.PdfDocument(data)
            page_count = len(doc)
            if page_count < 1:
                raise DiagramLoaderError("Uploaded PDF contains zero pages.")

            scan_limit = min(page_count, MAX_PDF_SCAN_PAGES)
            page_texts: list[tuple[int, str]] = []

            if scan_limit >= 6:
                from app.parallel_runner import get_process_pool, get_worker_counts

                pool = get_process_pool()
                workers = max(2, min(4, get_worker_counts()["process_workers"]))
                chunk_sz = max(2, (scan_limit + workers - 1) // workers)
                chunks = [
                    (data, s, min(scan_limit, s + chunk_sz))
                    for s in range(0, scan_limit, chunk_sz)
                ]
                if pool is not None and len(chunks) > 1:
                    try:
                        for part in pool.map(_extract_pdf_page_chunk, chunks):
                            page_texts.extend(part)
                    except Exception:
                        page_texts = []

            if not page_texts:
                for idx in range(scan_limit):
                    p = doc[idx]
                    try:
                        tp = p.get_textpage()
                        try:
                            txt = (tp.get_text_range() or "").strip()
                        finally:
                            tp.close()
                    finally:
                        p.close()
                    page_texts.append((idx, txt))

            page_texts.sort(key=lambda pair: pair[0])

            best_idx = 0
            best_score = -10_000
            for idx, txt in page_texts:
                sc = _score_pdf_page_for_floorplan(idx, txt)
                if sc > best_score:
                    best_score = sc
                    best_idx = idx
            selected_page = best_idx + 1

            # Auto-detect residential street address & permit cost drivers across all scanned sheets
            prioritized_texts = [page_texts[best_idx][1]] + [t for i, t in page_texts if i != best_idx]
            for sheet_txt in prioritized_texts:
                found_addr = extract_residential_address_from_text(sheet_txt)
                if found_addr:
                    detected_address = found_addr
                    break
            all_sheets_joined = "\n".join(t for _, t in page_texts if t)
            permit_specs = extract_permit_specs_from_text(all_sheets_joined)

            target_page = doc[best_idx]
            try:
                pw_pt, ph_pt = target_page.get_size()
                max_pt = max(float(pw_pt), float(ph_pt), 1.0)
                safe_scale = min(PDF_RENDER_DPI / 72.0, 2600.0 / max_pt)
                bitmap = target_page.render(scale=max(0.5, safe_scale))
                pil_image = bitmap.to_pil()
                base_rgb = _to_rgb_white_bg(pil_image)
            finally:
                target_page.close()

            per_page_budget = max(180, 2200 // max(1, len(page_texts)))
            extracted_chunks: list[str] = [f"[Selected Primary Drawing Sheet: Page {selected_page} of {page_count}]"]
            ordered_pages = [(best_idx, page_texts[best_idx][1])] + [
                (i, t) for i, t in page_texts if i != best_idx
            ]
            for pos, (idx, txt) in enumerate(ordered_pages):
                if txt:
                    compact = " ".join(txt.split())
                    budget = 700 if pos == 0 else per_page_budget
                    extracted_chunks.append(f"[Page {idx + 1}] {compact[:budget]}")
            pdf_text = "\n\n".join(extracted_chunks)[:2800]
        except DiagramLoaderError:
            raise
        except Exception as exc:
            raise DiagramLoaderError(f"Failed to parse or rasterize PDF diagram: {exc}") from exc
        finally:
            if doc is not None:
                try:
                    doc.close()
                except Exception:
                    pass
    else:
        try:
            with Image.open(BytesIO(data)) as verify_img:
                verify_img.verify()
            with Image.open(BytesIO(data)) as img:
                img.load()
                if img.width < 16 or img.height < 16:
                    raise DiagramLoaderError("Diagram image dimensions are too small (minimum 16x16).")
                base_rgb = _to_rgb_white_bg(img)
        except DiagramLoaderError:
            raise
        except Exception as exc:
            raise DiagramLoaderError(f"Corrupt or unreadable image diagram: {exc}") from exc

    # Automatically inspect image quality and enhance poor/faint blueprints before Vision AI & rendering
    enhanced_rgb, quality_report = assess_and_enhance_diagram(base_rgb)

    vision_img = _resize_max_edge(enhanced_rgb, VISION_MAX_EDGE)
    fast_vision_img = _resize_max_edge(enhanced_rgb, OLLAMA_VISION_MAX_EDGE)
    preview_img = _resize_max_edge(enhanced_rgb, PREVIEW_MAX_EDGE)

    vision_png = _encode_png(vision_img)
    fast_vision_png = _encode_png(fast_vision_img)
    preview_png = _encode_png(preview_img)

    vision_b64 = base64.b64encode(vision_png).decode("ascii")
    fast_vision_b64 = base64.b64encode(fast_vision_png).decode("ascii")
    preview_data_url = f"data:image/png;base64,{base64.b64encode(preview_png).decode('ascii')}"

    return LoadedDiagram(
        filename=safe_name,
        format=actual_fmt,
        page_count=page_count,
        vision_png_bytes=vision_png,
        vision_base64=vision_b64,
        preview_data_url=preview_data_url,
        pdf_text=pdf_text,
        width=vision_img.width,
        height=vision_img.height,
        selected_page=selected_page,
        fast_vision_base64=fast_vision_b64,
        image_quality=quality_report,
        detected_address=detected_address,
        permit_specs=permit_specs,
        preview_image=preview_img,
    )
