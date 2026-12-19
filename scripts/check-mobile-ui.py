"""Static checks for Noctune's Makepad declarations & Monolith invariants. Run with Python 3."""
import re
from pathlib import Path

root = Path(__file__).resolve().parents[1]
mobile_src = root / "crates/noctune-mobile/src"
rs_files = sorted(mobile_src.rglob("*.rs"))
file_texts = {p: p.read_text(encoding="utf-8") for p in rs_files}
src = "\n".join(file_texts.values())
studio = file_texts[mobile_src / "screens/studio.rs"]
queue_page = file_texts[mobile_src / "screens/queue.rs"]
screens_mod = file_texts[mobile_src / "screens/mod.rs"]
theme_src = file_texts[mobile_src / "theme.rs"]
palette_src = (root / "crates/noctune-cache/src/palette.rs").read_text(encoding="utf-8")
errors = []


def check(ok, reason):
    if not ok:
        errors.append(reason)


def extract_brace_block(text, open_brace_idx):
    depth = 0
    for i in range(open_brace_idx, len(text)):
        ch = text[i]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return text[open_brace_idx : i + 1]
    return text[open_brace_idx:]


def top_level_lines(block):
    """Return lines whose properties sit at brace depth 1 (direct children/props of block)."""
    out = []
    depth = 0
    for line in block.splitlines():
        if depth == 1:
            # Strip inline `{...}` child expressions on the same line before checking props
            stripped = re.sub(r"\{[^{}]*\}", "{}", line)
            if not re.search(r"\b\w+\s*(?::=|=)\s*[^{}\n]*\{", stripped):
                out.append(stripped)
        depth += line.count("{") - line.count("}")
    return out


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


# Check roots only. A repeated child name may legally belong to many parents.
declared = set(re.findall(r"\b(\w+)\s*:=", src))
used = set(re.findall(r"\bids!\((\w+)", src))
used.update(re.findall(r"\b(?:hit|caption|text_at|tap|tapped_queue)!\((\w+)", src))
for name in sorted(used - declared):
    errors.append(f"Missing widget: {name}")

tabs = re.findall(r"nav_(\w+)\s*:=\s*TabItem\{", src)
check(tabs == ["home", "search", "library", "jam", "settings"], f"Tab order: {tabs}")
for tab in tabs:
    check(src.count(f"ids!(nav_{tab})") >= 2, f"Check selection and action for {tab}")
check(
    "queue_list :=" in queue_page and "btn_dj_toggle :=" not in queue_page,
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
check("ListeningStatsLoaded(report)" in src, "No stats response handler")
check("JamUpdated(" in src, "No Jam response handler")
check((root / "docs/noctune-mobile.png").is_file(), "Missing visual reference")

control_types = (
    "IvoryBtn|MatteBtn|DestructiveBtn|PlayerRail|SubtleBtn|VioletBtn|GoldBtn|"
    "AccentBtn|GlassPill|SegBtn|SegChip|Preference|TabItem|Band|ChoiceButton|SheetActionRow"
)
for button in re.findall(
    rf"\b([a-z]\w*)\s*:=\s*(?:mod\.widgets\.)?(?:{control_types})\s*\{{",
    src,
):
    check(button in used, f"Unreferenced control: {button}")

for option in (name for name in declared if name.startswith("opt_")):
    check(studio.count(f"ids!({option})") == 2, f"Missing highlight or action: {option}")
for pad in ("press_pad", "row_pad", "handle_pad", "wave_pad"):
    check(
        pad in used
        and (f"{pad} := TouchPad" in src or f"{pad} := mod.widgets.TouchPad" in src),
        f"Missing touch binding: {pad}",
    )
for event in (
    "AiPlaylistGenerated",
    "AiPlaylistFailed",
    "AiPlaylistSaved",
    "AiPlaylistSaveFailed",
    "RotorCatalogLoaded",
):
    check(f"CoreNotification::{event}" in src, f"Missing notification: {event}")

# 1. Monolith minimum visual font size (>= 11.0 dp).
# Makepad's layouter (`makepad-draw/src/text/layouter.rs`) interprets `font_size` in
# typographic points (72 pt/in) and multiplies by 96/72 = 4/3 to get logical pixels (dp).
# So 11.0 dp visual == 8.25 pt in Makepad DSL.
MAKEPAD_PT_TO_DP = 96.0 / 72.0
font_sizes = []
for path, text in file_texts.items():
    rel = path.relative_to(root)
    for line_no, line in enumerate(text.splitlines(), 1):
        for m in re.finditer(r"\bfont_size:\s*([0-9]+(?:\.[0-9]+)?)", line):
            val = float(m.group(1))
            dp_val = val * MAKEPAD_PT_TO_DP
            font_sizes.append(val)
            check(
                dp_val >= 11.0 - 1e-6,
                f"Visual font size < 11.0 dp at {rel}:{line_no}: {val} pt ({dp_val:.2f} dp)",
            )
check(len(font_sizes) > 0, "No font_size declarations found")

# 2. Monolith minimum touch target (>= 48.0 dp)
min_touch_m = re.search(r"pub\s+const\s+MIN_TOUCH_DP:\s*f64\s*=\s*([0-9]+(?:\.[0-9]+)?)\s*;", src)
check(min_touch_m is not None and float(min_touch_m.group(1)) >= 48.0, "MIN_TOUCH_DP must be >= 48.0")

interactive_controls = (
    "TabItem|TrackAction|HeaderIcon|IvoryBtn|MatteBtn|DestructiveBtn|"
    "SubtleBtn|VioletBtn|GoldBtn|AccentBtn|GlassPill|SegBtn|SegChip|"
    "Preference|ChoiceButton|SheetActionRow|PlayerRail"
)
for path, text in file_texts.items():
    rel = path.relative_to(root)
    pattern = re.compile(
        rf"(?:mod\.widgets\.(?:{interactive_controls})\s*=\s*\w+|"
        rf"\b[a-z]\w*\s*:=\s*(?:mod\.widgets\.)?(?:{interactive_controls}))\s*\{{"
    )
    for m in pattern.finditer(text):
        block = extract_brace_block(text, m.end() - 1)
        line_no = text[: m.start()].count("\n") + 1
        header = m.group(0).split("{")[0].strip()
        for tline in top_level_lines(block):
            hm = re.search(r"\bheight:\s*([0-9]+(?:\.[0-9]+)?)", tline)
            if hm:
                h_val = float(hm.group(1))
                check(
                    h_val >= 48.0,
                    f"Touch target height < 48.0 dp at {rel}:{line_no} ({header}): {h_val}",
                )

# 3. Monolith WCAG AA contrast (>= 5.0:1) parsed directly from palette.rs and theme.rs
amber_m = re.search(
    r'id:\s*"amber".*?primary_hex:\s*(0x[0-9a-fA-F]+).*?secondary_hex:\s*(0x[0-9a-fA-F]+)',
    palette_src,
    re.S,
)
monolith_m = re.search(
    r'id:\s*"monolith".*?outer_hex:\s*(0x[0-9a-fA-F]+).*?card_hex:\s*(0x[0-9a-fA-F]+)',
    palette_src,
    re.S,
)
check(amber_m is not None, "Missing amber preset in palette.rs")
check(monolith_m is not None, "Missing monolith preset in palette.rs")
if amber_m and monolith_m:
    amber_hex = int(amber_m.group(1), 16)
    mint_palette_hex = int(amber_m.group(2), 16)
    bg_outer_hex = int(monolith_m.group(1), 16)
    bg_card_hex = int(monolith_m.group(2), 16)
    check(bg_outer_hex == 0x08080A, f"Unexpected monolith outer_hex: {bg_outer_hex:#x}")
    check(bg_card_hex == 0x111114, f"Unexpected monolith card_hex: {bg_card_hex:#x}")

    theme_tokens = {}
    for tok in ("text_primary", "text_secondary", "text_muted", "danger_fg", "mint"):
        tm = re.search(rf"{tok}:\s*srgb\((0x[0-9a-fA-F]+)\)", theme_src)
        check(tm is not None, f"Missing {tok} srgb token in theme.rs")
        if tm:
            theme_tokens[tok] = int(tm.group(1), 16)
    theme_tokens["amber"] = amber_hex
    check(
        theme_tokens.get("mint") == mint_palette_hex,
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
            for bg_name, bg_hex in (("bg_outer", bg_outer_hex), ("bg_card", bg_card_hex)):
                ratio = wcag_contrast(actual_hex, bg_hex)
                check(
                    ratio >= 5.0,
                    f"WCAG contrast {name} ({actual_hex:#08x}) on {bg_name} ({bg_hex:#08x}) = {ratio:.2f} < 5.0",
                )

# 4. PlayerRail presence on NowPlayingResponsive, QueuePage, DjPage, EqualizerPage (outside ScrollYView)
for rel_path, page_name, rail_name, check_outside_scroll in (
    ("screens/player.rs", "NowPlayingResponsive", "np_rail", False),
    ("screens/queue.rs", "QueuePage", "queue_rail", False),
    ("screens/dj.rs", "DjPage", "dj_rail", True),
    ("screens/equalizer.rs", "EqualizerPage", "eq_rail", True),
):
    page_text = file_texts[mobile_src / rel_path]
    m_page = re.search(rf"mod\.widgets\.{page_name}\s*=[^\n]*?\{{", page_text)
    check(m_page is not None, f"Missing {page_name} in {rel_path}")
    if m_page:
        page_block = extract_brace_block(page_text, m_page.end() - 1)
        check(
            re.search(rf"\b{rail_name}\s*:=\s*(?:mod\.widgets\.)?PlayerRail\{{", page_block) is not None,
            f"Missing {rail_name} := PlayerRail{{}} in {page_name}",
        )
        if check_outside_scroll:
            # Verify rail appears at depth 1 inside Page (not nested inside ScrollYView)
            depth = 0
            found_at_depth1 = False
            for line in page_block.splitlines():
                if depth == 1 and re.search(rf"\b{rail_name}\s*:=\s*(?:mod\.widgets\.)?PlayerRail\{{", line):
                    found_at_depth1 = True
                depth += line.count("{") - line.count("}")
            check(
                found_at_depth1,
                f"{rail_name} in {page_name} must be pinned outside ScrollYView",
            )

# 5. Frameless MonolithDeck navigation (no NavMarker in bottom_nav)
m_nav = re.search(r"bottom_nav\s*:=\s*\w+\s*\{", screens_mod)
check(m_nav is not None, "Missing bottom_nav in screens/mod.rs")
if m_nav:
    nav_block = extract_brace_block(screens_mod, m_nav.end() - 1)
    check("NavMarker" not in nav_block, "bottom_nav must not use NavMarker pill boxes")

# 6. Forbidden internal protocol jargon in user-facing UI strings
forbidden_jargon = ("P2P QUIC", "Nostr E2E", "PURE RUST", "РЕЛЕ 5/5")
for path, text in file_texts.items():
    rel = path.relative_to(root)
    for line_no, line in enumerate(text.splitlines(), 1):
        code = line.split("//", 1)[0]
        for lit in re.findall(r'"([^"\\]*(?:\\.[^"\\]*)*)"', code):
            for term in forbidden_jargon:
                check(
                    term.casefold() not in lit.casefold(),
                    f"Forbidden UI jargon '{term}' at {rel}:{line_no}: {lit!r}",
                )

if errors:
    raise SystemExit("\n".join(errors))
print("Mobile UI static checks passed (IDs, tabs, rankings, notifications, Monolith invariants).")
