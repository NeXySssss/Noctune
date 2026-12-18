//! Standalone preflight. Run with rustc --edition 2024 scripts/check-mobile-ui.rs.
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_rs(&path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn main() {
    let mut files = Vec::new();
    collect_rs(Path::new("crates/noctune-mobile/src"), &mut files);
    let src = files
        .iter()
        .map(|p| fs::read_to_string(p).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    let studio = include_str!("../crates/noctune-mobile/src/screens/studio.rs");
    let queue_page = include_str!("../crates/noctune-mobile/src/screens/queue.rs");
    assert!(queue_page.contains("queue_list :=") && !queue_page.contains("btn_dj_toggle :="));

    let mut declared = BTreeMap::new();
    let mut tabs = Vec::new();
    for (i, _) in src.match_indices(":=") {
        let Some(name) = src[..i].split_whitespace().next_back() else {
            continue;
        };
        let ty = src[i + 2..].trim_start().split('{').next().unwrap().trim();
        if ty == "TabItem" && name.starts_with("nav_") {
            tabs.push(name);
        }
        declared.insert(name, ty);
    }
    assert_eq!(
        tabs,
        [
            "nav_home",
            "nav_search",
            "nav_library",
            "nav_jam",
            "nav_settings"
        ]
    );
    let mut used = BTreeMap::new();
    for call in ["ids!(", "hit!(", "caption!(", "text_at!(", "tap!(", "tapped_queue!("] {
        for rest in src.split(call).skip(1) {
            let name = rest
                .trim_start()
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap();
            if name.is_empty() {
                continue;
            }
            assert!(declared.contains_key(name), "Missing widget {name}");
            *used.entry(name).or_insert(0) += 1;
        }
    }
    for tab in &tabs {
        assert!(used[tab] >= 2, "Missing selection or tap for {tab}");
    }
    for (&name, &ty) in &declared {
        if matches!(
            ty,
            "SubtleBtn"
                | "VioletBtn"
                | "GoldBtn"
                | "AccentBtn"
                | "GlassPill"
                | "SegBtn"
                | "SegChip"
                | "Preference"
                | "TabItem"
                | "Band"
        ) {
            assert!(used.contains_key(name), "Unreferenced control {name}");
        }
        if name.starts_with("opt_") {
            assert_eq!(
                studio.matches(&format!("ids!({name})")).count(),
                2,
                "Missing state or action for {name}"
            );
        }
    }
    for (key, n) in [
        ("tracks", 10),
        ("artists", 10),
        ("skips", 8),
        ("hours", 8),
        ("eq", 4),
    ] {
        let prefix = if key == "eq" {
            "range_eq_".to_owned()
        } else {
            format!("rank_{key}_")
        };
        for names in [
            declared.keys().copied().collect::<Vec<_>>(),
            used.keys().copied().collect(),
        ] {
            assert_eq!(names.iter().filter(|s| s.starts_with(&prefix)).count(), n);
            for i in 0..n {
                assert!(names.contains(&format!("{prefix}{i}").as_str()));
            }
        }
    }
    for pad in ["press_pad", "row_pad", "handle_pad", "wave_pad"] {
        let pad_ty = declared.get(pad).copied().unwrap_or("");
        assert!(
            used.contains_key(pad)
                && (pad_ty == "TouchPad" || pad_ty == "mod.widgets.TouchPad"),
            "Missing {pad}"
        );
    }
    for event in [
        "JamUpdated",
        "ListeningStatsLoaded",
        "AiPlaylistGenerated",
        "AiPlaylistFailed",
        "AiPlaylistSaved",
        "AiPlaylistSaveFailed",
        "RotorCatalogLoaded",
    ] {
        assert!(
            src.contains(&format!("CoreNotification::{event}")),
            "Missing {event}"
        );
    }
    assert!(Path::new("docs/noctune-mobile.png").is_file());
    println!("Mobile UI checks passed, {} widget names", declared.len());
}
