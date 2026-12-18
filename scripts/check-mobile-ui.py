"""Static checks for Noctune's Makepad declarations. Run with Python 3."""
import re
from pathlib import Path

root = Path(__file__).resolve().parents[1]
mobile_src = root / "crates/noctune-mobile/src"
rs_files = sorted(mobile_src.rglob("*.rs"))
src = "\n".join(p.read_text(encoding="utf-8") for p in rs_files)
studio = (mobile_src / "screens/studio.rs").read_text(encoding="utf-8")
queue_page = (mobile_src / "screens/queue.rs").read_text(encoding="utf-8")
errors = []


def check(ok, reason):
    if not ok:
        errors.append(reason)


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
for button in re.findall(
    r"\b(\w+)\s*:=\s*(?:SubtleBtn|VioletBtn|GoldBtn|AccentBtn|GlassPill|SegBtn|SegChip)\{",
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
if errors:
    raise SystemExit("\n".join(errors))
print("Mobile UI static checks passed (IDs, tabs, rankings, notifications, reference).")
