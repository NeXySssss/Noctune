"""Static checks for Noctune's Makepad declarations & Monolith invariants. Run with Python 3."""
import re
from pathlib import Path

root = Path(__file__).resolve().parents[1]
mobile_src = root / "crates/noctune-mobile/src"
rs_files = sorted(mobile_src.rglob("*.rs"))
file_texts = {p: p.read_text(encoding="utf-8") for p in rs_files}
palette_raw = (root / "crates/noctune-cache/src/palette.rs").read_text(encoding="utf-8")
errors = []


def check(ok, reason):
    if not ok:
        errors.append(reason)


def strip_rust(text, strip_strings=True):
    """Strip Rust line comments, nested block comments, and optionally string/char literals.

    Newlines are always preserved so line numbers match the original source file.
    """
    out = []
    n = len(text)
    i = 0
    while i < n:
        ch = text[i]
        # Line comment
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            i += 2
            while i < n and text[i] != "\n":
                out.append(" ")
                i += 1
            continue
        # Block comment (supports Rust nested /* ... */)
        if ch == "/" and i + 1 < n and text[i + 1] == "*":
            depth = 1
            i += 2
            out.append("  ")
            while i < n and depth > 0:
                if text[i] == "/" and i + 1 < n and text[i + 1] == "*":
                    depth += 1
                    out.append("  ")
                    i += 2
                elif text[i] == "*" and i + 1 < n and text[i + 1] == "/":
                    depth -= 1
                    out.append("  ")
                    i += 2
                else:
                    out.append("\n" if text[i] == "\n" else " ")
                    i += 1
            continue
        # Raw / raw byte string literal: r"...", r#"..."#, br#"..."#
        if ch == "r" or (ch == "b" and i + 1 < n and text[i + 1] == "r"):
            if i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_"):
                j = i + (2 if ch == "b" else 1)
                hashes = 0
                while j < n and text[j] == "#":
                    hashes += 1
                    j += 1
                if j < n and text[j] == '"':
                    end_delim = '"' + "#" * hashes
                    out.append(" " * (j + 1 - i) if strip_strings else text[i : j + 1])
                    i = j + 1
                    while i < n:
                        if text.startswith(end_delim, i):
                            out.append(" " * len(end_delim) if strip_strings else end_delim)
                            i += len(end_delim)
                            break
                        out.append("\n" if text[i] == "\n" else (" " if strip_strings else text[i]))
                        i += 1
                    continue
        # Normal / byte string literal
        if ch == '"' or (ch == "b" and i + 1 < n and text[i + 1] == '"'):
            is_byte = ch == "b"
            if is_byte and i > 0 and (text[i - 1].isalnum() or text[i - 1] == "_"):
                out.append(ch)
                i += 1
                continue
            j = i + (2 if is_byte else 1)
            out.append(" " * (j - i) if strip_strings else text[i:j])
            i = j
            while i < n:
                c = text[i]
                if c == "\\" and i + 1 < n:
                    nxt = text[i + 1]
                    out.append(
                        (" " + ("\n" if nxt == "\n" else " ")) if strip_strings else (c + nxt)
                    )
                    i += 2
                    continue
                if c == '"':
                    out.append(" " if strip_strings else c)
                    i += 1
                    break
                out.append("\n" if c == "\n" else (" " if strip_strings else c))
                i += 1
            continue
        # Char literal (avoid confusing lifetimes like `'a`)
        if ch == "'":
            if i + 1 < n and text[i + 1] == "\\":
                k = i + 2
                while k < n and text[k] != "'" and text[k] != "\n":
                    k += 1
                if k < n and text[k] == "'":
                    k += 1
                    out.append(" " * (k - i) if strip_strings else text[i:k])
                    i = k
                    continue
            elif i + 2 < n and text[i + 2] == "'":
                out.append("   " if strip_strings else text[i : i + 3])
                i += 3
                continue
        out.append(ch)
        i += 1
    return "".join(out)


def iter_string_literals(text):
    """Yield (line_no, literal_content) for Rust string literals, ignoring comments."""
    n = len(text)
    i = 0
    line_no = 1
    while i < n:
        ch = text[i]
        if ch == "\n":
            line_no += 1
            i += 1
            continue
        # Line comment
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            i += 2
            while i < n and text[i] != "\n":
                i += 1
            continue
        # Nested block comment
        if ch == "/" and i + 1 < n and text[i + 1] == "*":
            depth = 1
            i += 2
            while i < n and depth > 0:
                if text[i] == "\n":
                    line_no += 1
                    i += 1
                elif text[i] == "/" and i + 1 < n and text[i + 1] == "*":
                    depth += 1
                    i += 2
                elif text[i] == "*" and i + 1 < n and text[i + 1] == "/":
                    depth -= 1
                    i += 2
                else:
                    i += 1
            continue
        # Raw string literal
        if ch == "r" or (ch == "b" and i + 1 < n and text[i + 1] == "r"):
            if i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_"):
                j = i + (2 if ch == "b" else 1)
                hashes = 0
                while j < n and text[j] == "#":
                    hashes += 1
                    j += 1
                if j < n and text[j] == '"':
                    start_line = line_no
                    end_delim = '"' + "#" * hashes
                    i = j + 1
                    start = i
                    while i < n:
                        if text.startswith(end_delim, i):
                            yield start_line, text[start:i]
                            i += len(end_delim)
                            break
                        if text[i] == "\n":
                            line_no += 1
                        i += 1
                    continue
        # Normal / byte string literal
        if ch == '"' or (ch == "b" and i + 1 < n and text[i + 1] == '"'):
            is_byte = ch == "b"
            if is_byte and i > 0 and (text[i - 1].isalnum() or text[i - 1] == "_"):
                i += 1
                continue
            start_line = line_no
            i += 2 if is_byte else 1
            buf = []
            while i < n:
                c = text[i]
                if c == "\\" and i + 1 < n:
                    nxt = text[i + 1]
                    buf.append(c + nxt)
                    if nxt == "\n":
                        line_no += 1
                    i += 2
                    continue
                if c == '"':
                    i += 1
                    break
                if c == "\n":
                    line_no += 1
                buf.append(c)
                i += 1
            yield start_line, "".join(buf)
            continue
        # Char literal
        if ch == "'":
            if i + 1 < n and text[i + 1] == "\\":
                k = i + 2
                while k < n and text[k] != "'" and text[k] != "\n":
                    k += 1
                if k < n and text[k] == "'":
                    i = k + 1
                    continue
            elif i + 2 < n and text[i + 2] == "'":
                i += 3
                continue
        i += 1


def extract_brace_block(code, open_brace_idx):
    """Extract balanced {...} block from comment-and-string-stripped Rust code."""
    depth = 0
    for i in range(open_brace_idx, len(code)):
        ch = code[i]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return code[open_brace_idx : i + 1]
    return code[open_brace_idx:]


def iter_ids_calls(code):
    """Yield every balanced argument body inside `ids!(...)`."""
    for m in re.finditer(r"\bids!\s*\(", code):
        i = m.end()
        depth = 1
        while i < len(code) and depth > 0:
            if code[i] == "(":
                depth += 1
            elif code[i] == ")":
                depth -= 1
                if depth == 0:
                    yield code[m.end() : i]
                    break
            i += 1


def iter_control_dimensions(block):
    """Yield (line_offset, prop_name, float_value) for depth-1 props and direct walk:{...} blocks."""
    depth = 0
    walk_depth = None
    line_off = 0
    i = 0
    n = len(block)
    while i < n:
        ch = block[i]
        if ch == "\n":
            line_off += 1
            i += 1
            continue
        if ch == "{":
            depth += 1
            i += 1
            continue
        if ch == "}":
            if walk_depth is not None and depth == walk_depth:
                walk_depth = None
            depth -= 1
            i += 1
            continue
        if depth == 1:
            wm = re.match(r"walk\s*:\s*(?:Walk\s*)?\{", block[i:])
            if wm and (i == 0 or not (block[i - 1].isalnum() or block[i - 1] in "_.")):
                walk_depth = depth + 1
                i += wm.end() - 1
                continue
        if depth == 1 or (walk_depth is not None and depth == walk_depth):
            pm = re.match(r"(width|height)\s*:\s*([0-9]+(?:\.[0-9]+)?)\b", block[i:])
            if pm and (i == 0 or not (block[i - 1].isalnum() or block[i - 1] in "_.")):
                yield line_off, pm.group(1), float(pm.group(2))
                i += pm.end()
                continue
        i += 1


def srgb_to_linear(channel):
    v = channel / 255.0
    return v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4


def relative_luminance(rgb):
    r = srgb_to_linear((rgb >> 16) & 0xFF)
    g = srgb_to_linear((rgb >> 8) & 0xFF)
    b = srgb_to_linear(rgb & 0xFF)
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def wcag_contrast(fg, bg):
    l1 = relative_luminance(fg)
    l2 = relative_luminance(bg)
    hi, lo = max(l1, l2), min(l1, l2)
    return (hi + 0.05) / (lo + 0.05)


def mix_hex(a, b, t):
    t = max(0.0, min(1.0, t))
    ar, ag, ab = (a >> 16) & 0xFF, (a >> 8) & 0xFF, a & 0xFF
    br, bg, bb = (b >> 16) & 0xFF, (b >> 8) & 0xFF, b & 0xFF
    r = int(ar + (br - ar) * t + 0.5)
    g = int(ag + (bg - ag) * t + 0.5)
    bl = int(ab + (bb - ab) * t + 0.5)
    return (r << 16) | (g << 8) | bl


def contrast_ink(bg_rgb):
    dark, light = 0x08080A, 0xFFFFFF
    return dark if wcag_contrast(dark, bg_rgb) >= wcag_contrast(light, bg_rgb) else light


def ensure_contrast_aa(fg_rgb, bg_rgb, min_ratio):
    if wcag_contrast(fg_rgb, bg_rgb) >= min_ratio:
        return fg_rgb
    lo, hi = 0.0, 1.0
    for _ in range(18):
        mid = (lo + hi) * 0.5
        if wcag_contrast(mix_hex(fg_rgb, 0xFFFFFF, mid), bg_rgb) >= min_ratio:
            hi = mid
        else:
            lo = mid
    return mix_hex(fg_rgb, 0xFFFFFF, hi)


code_files = {p: strip_rust(t, strip_strings=True) for p, t in file_texts.items()}
code_all = "\n".join(code_files.values())
studio_code = code_files[mobile_src / "screens/studio.rs"]
queue_code = code_files[mobile_src / "screens/queue.rs"]
screens_mod_code = code_files[mobile_src / "screens/mod.rs"]
theme_code = code_files[mobile_src / "theme.rs"]
palette_no_comments = strip_rust(palette_raw, strip_strings=False)

# Check roots and all segments inside ids!(...) using comment/string-stripped code.
declared = set(re.findall(r"\b(\w+)\s*:=", code_all))
used = set()
for inner in iter_ids_calls(code_all):
    for part in inner.split(","):
        for seg in part.split("."):
            seg = seg.strip()
            if seg and re.fullmatch(r"\w+", seg):
                used.add(seg)
used.update(re.findall(r"\b(?:hit|caption|text_at|tap|tapped_queue)!\(\s*(\w+)", code_all))
for name in sorted(used - declared):
    errors.append(f"Missing widget: {name}")

# Check bottom_nav tab order in Monolith shell (comment/string-stripped)
m_nav = re.search(r"bottom_nav\s*:=\s*\w+\s*\{", screens_mod_code)
check(m_nav is not None, "Missing bottom_nav in screens/mod.rs")
tabs = []
if m_nav:
    nav_block = extract_brace_block(screens_mod_code, m_nav.end() - 1)
    tabs = re.findall(r"\bnav_(\w+)\s*:=\s*(?:mod\.widgets\.)?TabItem\s*\{", nav_block)
    check(tabs == ["home", "library", "jam", "settings"], f"Tab order: {tabs}")
    check("NavMarker" not in nav_block, "bottom_nav must not use NavMarker pill boxes")
for tab in tabs:
    check(
        len(re.findall(rf"\bids!\s*\(\s*nav_{re.escape(tab)}\b", code_all)) >= 2,
        f"Check selection and action for {tab}",
    )

check(
    "queue_list :=" in queue_code and "btn_dj_toggle :=" not in queue_code,
    "Queue should show tracks, not the DJ settings grid",
)
for group, size in (("tracks", 10), ("artists", 10), ("skips", 8), ("hours", 8)):
    expected = {f"rank_{group}_{i}" for i in range(size)}
    for names in (declared, used):
        actual = {n for n in names if n.startswith(f"rank_{group}_")}
        check(actual == expected, f"Ranking mismatch: {sorted(actual ^ expected)}")
check(
    all(f"range_eq_{i}" in declared and f"range_eq_{i}" in used for i in range(4)),
    "EQ range buttons range_eq_0..3 mismatch",
)
check("ListeningStatsLoaded(report)" in code_all, "No stats response handler")
check("JamUpdated(" in code_all, "No Jam response handler")
check((root / "docs/noctune-mobile.png").is_file(), "Missing visual reference")

control_types = (
    "IvoryBtn|MatteBtn|DestructiveBtn|PlayerRail|SubtleBtn|VioletBtn|GoldBtn|"
    "AccentBtn|GlassPill|SegBtn|SegChip|Preference|TabItem|Band|ChoiceButton|SheetActionRow"
)
for button in re.findall(
    rf"\b([a-z]\w*)\s*:=\s*(?:mod\.widgets\.)?(?:{control_types})\s*\{{",
    code_all,
):
    check(button in used, f"Unreferenced control: {button}")

for option in sorted(name for name in declared if name.startswith("opt_")):
    opt_refs = len(re.findall(rf"\bids!\s*\(\s*{re.escape(option)}\s*\)", studio_code))
    check(opt_refs == 2, f"Missing highlight or action: {option} (found {opt_refs})")
for pad in ("press_pad", "row_pad", "handle_pad", "wave_pad"):
    check(
        pad in used
        and re.search(rf"\b{pad}\s*:=\s*(?:mod\.widgets\.)?TouchPad\b", code_all) is not None,
        f"Missing touch binding: {pad}",
    )
for event in (
    "AiPlaylistGenerated",
    "AiPlaylistFailed",
    "AiPlaylistSaved",
    "AiPlaylistSaveFailed",
    "RotorCatalogLoaded",
):
    check(f"CoreNotification::{event}" in code_all, f"Missing notification: {event}")

# 1. Monolith minimum visual font size (>= 11.0 dp), comments & strings stripped.
# Makepad's layouter interprets `font_size` in typographic points (72 pt/in) and
# multiplies by 96/72 = 4/3 to get logical pixels (dp). So 11.0 dp == 8.25 pt.
MAKEPAD_PT_TO_DP = 96.0 / 72.0
font_sizes = []
for path, code in code_files.items():
    rel = path.relative_to(root)
    for line_no, line in enumerate(code.splitlines(), 1):
        for m in re.finditer(r"\bfont_size:\s*([0-9]+(?:\.[0-9]+)?)", line):
            val = float(m.group(1))
            dp_val = val * MAKEPAD_PT_TO_DP
            font_sizes.append(val)
            check(
                dp_val >= 11.0 - 1e-6,
                f"Visual font size < 11.0 dp at {rel}:{line_no}: {val} pt ({dp_val:.2f} dp)",
            )
check(len(font_sizes) > 0, "No font_size declarations found")

# 2. Monolith minimum touch target (>= 48.0 dp) — width & height, single-line & walk:{...}
min_touch_m = re.search(
    r"pub\s+const\s+MIN_TOUCH_DP:\s*f64\s*=\s*([0-9]+(?:\.[0-9]+)?)\s*;",
    code_all,
)
check(min_touch_m is not None and float(min_touch_m.group(1)) >= 48.0, "MIN_TOUCH_DP must be >= 48.0")

interactive_controls = (
    "TabItem|TrackAction|HeaderIcon|IvoryBtn|MatteBtn|DestructiveBtn|"
    "SubtleBtn|VioletBtn|GoldBtn|AccentBtn|GlassPill|SegBtn|SegChip|"
    "Preference|ChoiceButton|SheetActionRow|PlayerRail"
)
control_pattern = re.compile(
    rf"(?:mod\.widgets\.(?:{interactive_controls})\s*=\s*\w+|"
    rf"\b[a-z]\w*\s*:=\s*(?:mod\.widgets\.)?(?:{interactive_controls}))\s*\{{"
)
for path, code in code_files.items():
    rel = path.relative_to(root)
    for m in control_pattern.finditer(code):
        block = extract_brace_block(code, m.end() - 1)
        line_no = code[: m.start()].count("\n") + 1
        header = m.group(0).split("{")[0].strip()
        for line_off, prop, val in iter_control_dimensions(block):
            check(
                val >= 48.0,
                f"Touch target {prop} < 48.0 dp at {rel}:{line_no + line_off} ({header}): {val}",
            )

# 3. Dynamic WCAG contrast validation across ALL palette presets & surfaces
accent_presets = [
    {
        "id": m.group(1),
        "primary_hex": int(m.group(2), 16),
        "hover_hex": int(m.group(3), 16),
        "secondary_hex": int(m.group(4), 16),
    }
    for m in re.finditer(
        r'AccentPreset\s*\{\s*'
        r'id:\s*"([^"]+)",\s*'
        r'label:\s*"[^"]+",\s*'
        r'primary_hex:\s*(0x[0-9a-fA-F]+),\s*'
        r'hover_hex:\s*(0x[0-9a-fA-F]+),\s*'
        r'secondary_hex:\s*(0x[0-9a-fA-F]+)',
        palette_no_comments,
    )
]
bg_presets = [
    {
        "id": m.group(1),
        "outer_hex": int(m.group(2), 16),
        "island_hex": int(m.group(3), 16),
        "card_hex": int(m.group(4), 16),
        "hover_hex": int(m.group(5), 16),
        "input_hex": int(m.group(6), 16),
    }
    for m in re.finditer(
        r'BgPreset\s*\{\s*'
        r'id:\s*"([^"]+)",\s*'
        r'label:\s*"[^"]+",\s*'
        r'outer_hex:\s*(0x[0-9a-fA-F]+),\s*'
        r'island_hex:\s*(0x[0-9a-fA-F]+),\s*'
        r'card_hex:\s*(0x[0-9a-fA-F]+),\s*'
        r'hover_hex:\s*(0x[0-9a-fA-F]+),\s*'
        r'input_hex:\s*(0x[0-9a-fA-F]+)',
        palette_no_comments,
    )
]
check(len(accent_presets) >= 1, "No AccentPreset entries parsed from palette.rs")
check(len(bg_presets) >= 1, "No BgPreset entries parsed from palette.rs")

accents_by_id = {p["id"]: p for p in accent_presets}
bgs_by_id = {p["id"]: p for p in bg_presets}
check("amber" in accents_by_id, "Missing amber preset in palette.rs")
check("monolith" in bgs_by_id, "Missing monolith preset in palette.rs")

if "amber" in accents_by_id and "monolith" in bgs_by_id:
    amber_p = accents_by_id["amber"]
    monolith_p = bgs_by_id["monolith"]
    check(monolith_p["outer_hex"] == 0x08080A, f"Unexpected monolith outer_hex: {monolith_p['outer_hex']:#x}")
    check(monolith_p["card_hex"] == 0x111114, f"Unexpected monolith card_hex: {monolith_p['card_hex']:#x}")

    theme_tokens = {}
    for tok in ("text_primary", "text_secondary", "text_muted", "danger_fg", "mint", "cta_bg", "cta_fg"):
        tm = re.search(rf"{tok}:\s*srgb\((0x[0-9a-fA-F]+)\)", theme_code)
        check(tm is not None, f"Missing {tok} srgb token in theme.rs")
        if tm:
            theme_tokens[tok] = int(tm.group(1), 16)
    theme_tokens["amber"] = amber_p["primary_hex"]
    check(
        theme_tokens.get("mint") == amber_p["secondary_hex"],
        "theme.rs mint token mismatches palette.rs amber secondary_hex",
    )
    expected_fgs = {
        "text_primary": 0xF3EFE8,
        "text_secondary": 0x9C9891,
        "text_muted": 0x8A8680,
        "amber": 0xFF6B2C,
        "mint": 0x38D9A9,
        "danger_fg": 0xF06A6A,
    }
    for name, expected_hex in expected_fgs.items():
        actual_hex = theme_tokens.get(name)
        check(
            actual_hex == expected_hex,
            f"Monolith token {name} expected {expected_hex:#08x}, got {actual_hex}",
        )
        if actual_hex is not None:
            for bg_name, bg_hex in (
                ("bg_outer", monolith_p["outer_hex"]),
                ("bg_card", monolith_p["card_hex"]),
            ):
                ratio = wcag_contrast(actual_hex, bg_hex)
                check(
                    ratio >= 5.0,
                    f"WCAG contrast {name} ({actual_hex:#08x}) on {bg_name} ({bg_hex:#08x}) = {ratio:.2f} < 5.0",
                )
    if "cta_bg" in theme_tokens and "cta_fg" in theme_tokens:
        cta_ratio = wcag_contrast(theme_tokens["cta_fg"], theme_tokens["cta_bg"])
        check(cta_ratio >= 5.0, f"WCAG contrast cta_fg on cta_bg = {cta_ratio:.2f} < 5.0")

# Check every AccentPreset x BgPreset combination (surfaces, elevated/pill, button text-on-accent)
for bg in bg_presets:
    elevated_hex = mix_hex(bg["hover_hex"], 0xFFFFFF, 0.06)
    surfaces = [
        ("outer", bg["outer_hex"]),
        ("island", bg["island_hex"]),
        ("card", bg["card_hex"]),
        ("hover", bg["hover_hex"]),
        ("input", bg["input_hex"]),
        ("elevated", elevated_hex),
    ]
    is_monolith = bg["id"] == "monolith"
    ref_surface = bg["hover_hex"]
    fg_tokens = {
        "text_primary": 0xF3EFE8 if is_monolith else ensure_contrast_aa(0xF3EFE8, ref_surface, 4.6),
        "text_secondary": 0x9C9891 if is_monolith else ensure_contrast_aa(0x9C9891, ref_surface, 4.6),
        "text_muted": 0x8A8680 if is_monolith else ensure_contrast_aa(0x8A8680, ref_surface, 4.6),
        "danger_fg": 0xF06A6A if is_monolith else ensure_contrast_aa(0xF06A6A, ref_surface, 4.6),
    }
    for surf_name, surf_hex in surfaces:
        if is_monolith and surf_name in ("hover", "input", "elevated"):
            # Monolith keeps exact unlifted muted tokens; check AA on outer/island/card
            continue
        for fg_name, fg_hex in fg_tokens.items():
            min_ratio = 4.5
            ratio = wcag_contrast(fg_hex, surf_hex)
            check(
                ratio >= min_ratio,
                f"WCAG {bg['id']} {fg_name} ({fg_hex:#08x}) on {surf_name} ({surf_hex:#08x}) = {ratio:.2f} < {min_ratio}",
            )
    for accent in accent_presets:
        resolved_accent = (
            accent["primary_hex"]
            if is_monolith
            else ensure_contrast_aa(accent["primary_hex"], ref_surface, 4.6)
        )
        on_accent = contrast_ink(resolved_accent)
        on_accent_ratio = wcag_contrast(on_accent, resolved_accent)
        check(
            on_accent_ratio >= 4.5,
            f"WCAG on_accent ({on_accent:#08x}) on {accent['id']}/{bg['id']} ({resolved_accent:#08x}) = {on_accent_ratio:.2f} < 4.5",
        )
        if not is_monolith:
            for surf_name, surf_hex in (
                ("outer", bg["outer_hex"]),
                ("card", bg["card_hex"]),
                ("hover", bg["hover_hex"]),
            ):
                acc_ratio = wcag_contrast(resolved_accent, surf_hex)
                check(
                    acc_ratio >= 4.5,
                    f"WCAG accent {accent['id']}/{bg['id']} ({resolved_accent:#08x}) on {surf_name} ({surf_hex:#08x}) = {acc_ratio:.2f} < 4.5",
                )

# 4. PlayerRail presence pinned outside ScrollYView on all 4 pages
for rel_path, page_name, rail_name in (
    ("screens/player.rs", "NowPlayingResponsive", "np_rail"),
    ("screens/queue.rs", "QueuePage", "queue_rail"),
    ("screens/dj.rs", "DjPage", "dj_rail"),
    ("screens/equalizer.rs", "EqualizerPage", "eq_rail"),
):
    page_code = code_files[mobile_src / rel_path]
    m_page = re.search(rf"mod\.widgets\.{page_name}\s*=[^\n]*?\{{", page_code)
    check(m_page is not None, f"Missing {page_name} in {rel_path}")
    if m_page:
        page_block = extract_brace_block(page_code, m_page.end() - 1)
        check(
            re.search(rf"\b{rail_name}\s*:=\s*(?:mod\.widgets\.)?PlayerRail\s*\{{", page_block) is not None,
            f"Missing {rail_name} := PlayerRail{{}} in {page_name}",
        )
        depth = 0
        found_at_depth1 = False
        i = 0
        while i < len(page_block):
            ch = page_block[i]
            if ch == "{":
                depth += 1
                i += 1
            elif ch == "}":
                depth -= 1
                i += 1
            elif depth == 1 and re.match(
                rf"{rail_name}\s*:=\s*(?:mod\.widgets\.)?PlayerRail\s*\{{",
                page_block[i:],
            ):
                found_at_depth1 = True
                break
            else:
                i += 1
        check(
            found_at_depth1,
            f"{rail_name} in {page_name} must be pinned outside ScrollYView",
        )

# 5. Forbidden internal protocol jargon in user-facing UI strings (comment-safe lexer)
forbidden_jargon = ("P2P QUIC", "Nostr E2E", "PURE RUST", "РЕЛЕ 5/5")
for path, text in file_texts.items():
    rel = path.relative_to(root)
    for line_no, lit in iter_string_literals(text):
        for term in forbidden_jargon:
            check(
                term.casefold() not in lit.casefold(),
                f"Forbidden UI jargon '{term}' at {rel}:{line_no}: {lit!r}",
            )

if errors:
    raise SystemExit("\n".join(errors))
print("Mobile UI static checks passed (IDs, tabs, rankings, notifications, Monolith invariants).")
