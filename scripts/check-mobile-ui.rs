//! Standalone preflight. Run with rustc --edition 2024 scripts/check-mobile-ui.rs.
use std::collections::BTreeMap;

fn main() {
    let app = include_str!("../crates/noctune-mobile/src/app.rs");
    let studio = include_str!("../crates/noctune-mobile/src/app/studio.rs");
    let src = [
        app,
        studio,
        include_str!("../crates/noctune-mobile/src/app/preferences.rs"),
        include_str!("../crates/noctune-mobile/src/app/choices.rs"),
        include_str!("../crates/noctune-mobile/src/app/karaoke.rs"),
        include_str!("../crates/noctune-mobile/src/app/queue_screen.rs"),
        include_str!("../crates/noctune-mobile/src/app/winter.rs"),
    ]
    .join("\n");
    let queue_page = app.split_once("page_queue := View{").unwrap().1
        .split_once("page_dj := View{").unwrap().0;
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
            } // macro argument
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
    for pad in [
        "press_pad",
        "row_pad",
        "handle_pad",
        "wave_pad",
    ] {
        assert!(
            used.contains_key(pad) && declared.get(pad) == Some(&"TouchPad"),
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
    assert!(std::path::Path::new("docs/noctune-mobile.png").is_file());
    println!("Mobile UI checks passed, {} widget names", declared.len());
}
