//! Standalone preflight. Run with rustc --edition 2024 scripts/check-mobile-ui.rs.
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const CONTROL_TYPES: &[&str] = &[
    "IvoryBtn",
    "MatteBtn",
    "DestructiveBtn",
    "PlayerRail",
    "SubtleBtn",
    "VioletBtn",
    "GoldBtn",
    "AccentBtn",
    "GlassPill",
    "SegBtn",
    "SegChip",
    "Preference",
    "TabItem",
    "Band",
    "ChoiceButton",
    "SheetActionRow",
];

const INTERACTIVE_TOUCH_CONTROLS: &[&str] = &[
    "TabItem",
    "TrackAction",
    "HeaderIcon",
    "IvoryBtn",
    "MatteBtn",
    "DestructiveBtn",
    "SubtleBtn",
    "VioletBtn",
    "GoldBtn",
    "AccentBtn",
    "GlassPill",
    "SegBtn",
    "SegChip",
    "Preference",
    "ChoiceButton",
    "SheetActionRow",
    "PlayerRail",
    "ConnectVolumeBar",
];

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

fn extract_brace_block(text: &str, open_brace_idx: usize) -> &str {
    let mut depth = 0usize;
    for (off, ch) in text[open_brace_idx..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &text[open_brace_idx..=open_brace_idx + off];
                }
            }
            _ => {}
        }
    }
    &text[open_brace_idx..]
}

fn strip_inline_braces(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut depth = 0usize;
    for ch in line.chars() {
        if ch == '{' {
            if depth == 0 {
                out.push_str("{}");
            }
            depth += 1;
        } else if ch == '}' {
            depth = depth.saturating_sub(1);
        } else if depth == 0 {
            out.push(ch);
        }
    }
    out
}

fn parse_number_prefix(s: &str) -> Option<f64> {
    let trimmed = s.trim_start();
    let end = trimmed
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(trimmed.len());
    if end == 0 {
        return None;
    }
    trimmed[..end].parse::<f64>().ok()
}

fn parse_hex_literal(s: &str) -> Option<u32> {
    let trimmed = s.trim_start();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))?;
    let end = hex
        .find(|c: char| !c.is_ascii_hexdigit())
        .unwrap_or(hex.len());
    if end == 0 {
        return None;
    }
    u32::from_str_radix(&hex[..end], 16).ok()
}

fn srgb_to_linear(channel: u8) -> f64 {
    let v = f64::from(channel) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(rgb: u32) -> f64 {
    let r = srgb_to_linear(((rgb >> 16) & 0xff) as u8);
    let g = srgb_to_linear(((rgb >> 8) & 0xff) as u8);
    let b = srgb_to_linear((rgb & 0xff) as u8);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn wcag_contrast(fg: u32, bg: u32) -> f64 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

fn extract_palette_field_hex(block: &str, field: &str) -> Option<u32> {
    let marker = format!("{field}:");
    let idx = block.find(&marker)?;
    parse_hex_literal(&block[idx + marker.len()..])
}

fn extract_theme_srgb(theme_src: &str, token: &str) -> Option<u32> {
    let marker = format!("{token}:");
    for (idx, _) in theme_src.match_indices(&marker) {
        let rest = theme_src[idx + marker.len()..].trim_start();
        if let Some(inner) = rest.strip_prefix("srgb(") {
            if let Some(val) = parse_hex_literal(inner) {
                return Some(val);
            }
        }
    }
    None
}

fn extract_string_literals(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = code.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '"' {
            i += 1;
            let mut lit = String::new();
            while i < chars.len() {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    lit.push(chars[i]);
                    lit.push(chars[i + 1]);
                    i += 2;
                    continue;
                }
                if chars[i] == '"' {
                    break;
                }
                lit.push(chars[i]);
                i += 1;
            }
            out.push(lit);
        }
        i += 1;
    }
    out
}

fn main() {
    let mut files = Vec::new();
    collect_rs(Path::new("crates/noctune-mobile/src"), &mut files);
    let file_texts: Vec<(PathBuf, String)> = files
        .iter()
        .map(|p| (p.clone(), fs::read_to_string(p).unwrap()))
        .collect();
    let src = file_texts
        .iter()
        .map(|(_, s)| s.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let studio = include_str!("../crates/noctune-mobile/src/screens/studio.rs");
    let queue_page = include_str!("../crates/noctune-mobile/src/screens/queue.rs");
    let screens_mod = include_str!("../crates/noctune-mobile/src/screens/mod.rs");
    let theme_src = include_str!("../crates/noctune-mobile/src/theme.rs");
    let palette_src = include_str!("../crates/noctune-cache/src/palette.rs");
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
            "nav_library",
            "nav_jam",
            "nav_settings"
        ]
    );
    assert!(declared.contains_key("shortcut_search"));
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
        let base_ty = ty.strip_prefix("mod.widgets.").unwrap_or(ty);
        if name.starts_with(|c: char| c.is_ascii_lowercase()) && CONTROL_TYPES.contains(&base_ty) {
            assert!(used.contains_key(name), "Unreferenced control {name} ({ty})");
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

    // 1. Monolith minimum visual font size (>= 11.0 dp).
    // Makepad interprets `font_size` in typographic points (72 pt/in) and multiplies by
    // 96/72 = 4/3 to get logical pixels (dp), so 11.0 dp visual == 8.25 pt.
    const MAKEPAD_PT_TO_DP: f64 = 96.0 / 72.0;
    let mut font_count = 0usize;
    for (path, text) in &file_texts {
        for (line_idx, line) in text.lines().enumerate() {
            for (pos, _) in line.match_indices("font_size:") {
                let prev = line[..pos].chars().next_back();
                if prev.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
                    continue;
                }
                let val = parse_number_prefix(&line[pos + "font_size:".len()..])
                    .unwrap_or_else(|| {
                        panic!("Unparseable font_size at {}:{}", path.display(), line_idx + 1)
                    });
                let dp_val = val * MAKEPAD_PT_TO_DP;
                assert!(
                    dp_val >= 11.0 - 1e-6,
                    "Visual font size < 11.0 dp at {}:{}: {} pt ({dp_val:.2} dp)",
                    path.display(),
                    line_idx + 1,
                    val
                );
                font_count += 1;
            }
        }
    }
    assert!(font_count > 0, "No font_size declarations found");

    // 2. Monolith minimum touch target (>= 48.0 dp)
    let min_touch_marker = "pub const MIN_TOUCH_DP: f64 =";
    let min_touch_idx = src
        .find(min_touch_marker)
        .expect("Missing MIN_TOUCH_DP constant");
    let min_touch = parse_number_prefix(&src[min_touch_idx + min_touch_marker.len()..])
        .expect("Unparseable MIN_TOUCH_DP");
    assert!(min_touch >= 48.0, "MIN_TOUCH_DP < 48.0: {min_touch}");

    for (path, text) in &file_texts {
        for (idx, _) in text.match_indices('{') {
            let line_start = text[..idx].rfind('\n').map_or(0, |p| p + 1);
            let header = text[line_start..idx].trim();
            let is_def = header
                .strip_prefix("mod.widgets.")
                .and_then(|s| s.split('=').next())
                .map(str::trim)
                .is_some_and(|name| INTERACTIVE_TOUCH_CONTROLS.contains(&name));
            let is_callsite = header.split(":=").nth(1).is_some_and(|rhs| {
                let lhs = header.split(":=").next().unwrap().trim();
                let rhs_ty = rhs.trim().strip_prefix("mod.widgets.").unwrap_or(rhs.trim());
                lhs.starts_with(|c: char| c.is_ascii_lowercase())
                    && INTERACTIVE_TOUCH_CONTROLS.contains(&rhs_ty)
            });
            if !is_def && !is_callsite {
                continue;
            }
            let block = extract_brace_block(text, idx);
            let block_line = text[..idx].matches('\n').count() + 1;
            let mut depth = 0usize;
            for line in block.lines() {
                if depth == 1 {
                    let stripped = strip_inline_braces(line);
                    if !stripped.contains(":=") {
                        for (hpos, _) in stripped.match_indices("height:") {
                            let prev = stripped[..hpos].chars().next_back();
                            if prev.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
                                continue;
                            }
                            if let Some(hval) =
                                parse_number_prefix(&stripped[hpos + "height:".len()..])
                            {
                                assert!(
                                    hval >= 48.0,
                                    "Touch target height < 48.0 dp at {}:{} ({header}): {hval}",
                                    path.display(),
                                    block_line
                                );
                            }
                        }
                    }
                }
                depth += line.matches('{').count();
                depth = depth.saturating_sub(line.matches('}').count());
            }
        }
    }

    // 3. Monolith WCAG AA contrast (>= 5.0:1) from palette.rs and theme.rs
    let amber_idx = palette_src
        .find("id: \"amber\"")
        .expect("Missing amber preset in palette.rs");
    let amber_block = &palette_src[amber_idx..];
    let amber_hex = extract_palette_field_hex(amber_block, "primary_hex")
        .expect("Missing amber primary_hex");
    let mint_palette_hex = extract_palette_field_hex(amber_block, "secondary_hex")
        .expect("Missing amber secondary_hex");

    let monolith_idx = palette_src
        .find("id: \"monolith\"")
        .expect("Missing monolith preset in palette.rs");
    let monolith_block = &palette_src[monolith_idx..];
    let bg_outer_hex =
        extract_palette_field_hex(monolith_block, "outer_hex").expect("Missing monolith outer_hex");
    let bg_card_hex =
        extract_palette_field_hex(monolith_block, "card_hex").expect("Missing monolith card_hex");
    assert_eq!(bg_outer_hex, 0x08080a);
    assert_eq!(bg_card_hex, 0x111114);

    let text_primary = extract_theme_srgb(theme_src, "text_primary").expect("Missing text_primary");
    let text_secondary =
        extract_theme_srgb(theme_src, "text_secondary").expect("Missing text_secondary");
    let text_muted = extract_theme_srgb(theme_src, "text_muted").expect("Missing text_muted");
    let danger_fg = extract_theme_srgb(theme_src, "danger_fg").expect("Missing danger_fg");
    let mint_theme = extract_theme_srgb(theme_src, "mint").expect("Missing mint");
    assert_eq!(mint_theme, mint_palette_hex);

    let monolith_fgs = [
        ("text_primary", text_primary, 0xf3efe8),
        ("text_secondary", text_secondary, 0x9c9891),
        ("text_muted", text_muted, 0x8a8680),
        ("amber", amber_hex, 0xff6b2c),
        ("mint", mint_theme, 0x38d9a9),
        ("danger_fg", danger_fg, 0xf06a6a),
    ];
    for (name, actual, expected) in monolith_fgs {
        assert_eq!(actual, expected, "Monolith token {name} mismatch");
        for (bg_name, bg_hex) in [("bg_outer", bg_outer_hex), ("bg_card", bg_card_hex)] {
            let ratio = wcag_contrast(actual, bg_hex);
            assert!(
                ratio >= 5.0,
                "WCAG contrast {name} (0x{actual:06x}) on {bg_name} (0x{bg_hex:06x}) = {ratio:.2} < 5.0"
            );
        }
    }

    // 4. PlayerRail presence on NowPlayingResponsive, QueuePage, DjPage, EqualizerPage
    for (rel_path, page_name, rail_name, check_outside_scroll) in [
        ("crates/noctune-mobile/src/screens/player.rs", "NowPlayingResponsive", "np_rail", false),
        ("crates/noctune-mobile/src/screens/queue.rs", "QueuePage", "queue_rail", false),
        ("crates/noctune-mobile/src/screens/dj.rs", "DjPage", "dj_rail", true),
        ("crates/noctune-mobile/src/screens/equalizer.rs", "EqualizerPage", "eq_rail", true),
    ] {
        let (_, page_text) = file_texts
            .iter()
            .find(|(p, _)| p == Path::new(rel_path))
            .unwrap_or_else(|| panic!("Missing {rel_path}"));
        let marker = format!("mod.widgets.{page_name} =");
        let start = page_text
            .find(&marker)
            .unwrap_or_else(|| panic!("Missing {page_name} in {rel_path}"));
        let open_rel = page_text[start..]
            .find('{')
            .unwrap_or_else(|| panic!("Missing body for {page_name}"));
        let page_block = extract_brace_block(page_text, start + open_rel);
        let has_rail = page_block.contains(&format!("{rail_name} := PlayerRail{{"))
            || page_block.contains(&format!("{rail_name} := mod.widgets.PlayerRail{{"));
        assert!(has_rail, "Missing {rail_name} := PlayerRail{{}} in {page_name}");
        if check_outside_scroll {
            let mut depth = 0usize;
            let mut found_at_depth1 = false;
            for line in page_block.lines() {
                if depth == 1
                    && (line.contains(&format!("{rail_name} := PlayerRail{{"))
                        || line.contains(&format!("{rail_name} := mod.widgets.PlayerRail{{")))
                {
                    found_at_depth1 = true;
                }
                depth += line.matches('{').count();
                depth = depth.saturating_sub(line.matches('}').count());
            }
            assert!(
                found_at_depth1,
                "{rail_name} in {page_name} must be pinned outside ScrollYView"
            );
        }
    }

    // 5. Frameless MonolithDeck navigation (no NavMarker in bottom_nav)
    let nav_idx = screens_mod
        .find("bottom_nav :=")
        .expect("Missing bottom_nav in screens/mod.rs");
    let nav_open = screens_mod[nav_idx..].find('{').unwrap();
    let nav_block = extract_brace_block(screens_mod, nav_idx + nav_open);
    assert!(
        !nav_block.contains("NavMarker"),
        "bottom_nav must not use NavMarker pill boxes"
    );

    // 6. Forbidden internal protocol jargon in user-facing UI strings
    let forbidden_jargon = ["p2p quic", "nostr e2e", "pure rust", "реле 5/5"];
    for (path, text) in &file_texts {
        for (line_idx, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            for lit in extract_string_literals(code) {
                let lower = lit.to_lowercase();
                for term in forbidden_jargon {
                    assert!(
                        !lower.contains(term),
                        "Forbidden UI jargon '{term}' at {}:{}: {:?}",
                        path.display(),
                        line_idx + 1,
                        lit
                    );
                }
            }
        }
    }

    // 7. Uncensor ("Оригинальные и Explicit версии") parity across Monolith & Classic,
    //    and zero desktop file-dialog crates/calls on mobile.
    let settings_mono = include_str!("../crates/noctune-mobile/src/screens/settings.rs");
    let settings_classic = include_str!("../crates/noctune-mobile/src/screens/classic/settings.rs");
    let overlays_mono = include_str!("../crates/noctune-mobile/src/screens/overlays.rs");
    let overlays_classic = include_str!("../crates/noctune-mobile/src/screens/classic/overlays.rs");
    for widget_id in [
        "pref_uncensor :=",
        "pref_uncensor_manifests :=",
        "pref_local_audio_dir :=",
        "pref_uncensor_overrides :=",
        "uncensor_status_note :=",
    ] {
        assert!(
            settings_mono.contains(widget_id),
            "Missing Monolith settings Uncensor control {widget_id}"
        );
        assert!(
            settings_classic.contains(widget_id),
            "Missing Classic settings Uncensor control {widget_id}"
        );
    }
    assert!(
        overlays_mono.contains("btn_track_uncensor :="),
        "Missing Monolith TrackActionsSheet btn_track_uncensor"
    );
    assert!(
        overlays_classic.contains("btn_track_uncensor :="),
        "Missing Classic TrackActionsSheet btn_track_uncensor"
    );
    for (path, text) in &file_texts {
        assert!(
            !text.contains("rfd::") && !text.contains("prompt_for_paths"),
            "Desktop file dialog reference found in mobile crate at {}",
            path.display()
        );
    }

    // 8. Noctune Connect v2 parity across Monolith & Classic, ConnectSheet z-order, and >= 48dp controls
    let shell_classic = include_str!("../crates/noctune-mobile/src/screens/classic/shell.rs");
    let player_mono = include_str!("../crates/noctune-mobile/src/screens/player.rs");
    let player_classic = include_str!("../crates/noctune-mobile/src/screens/classic/player.rs");

    for (skin, shell_src, sheet_type) in [
        ("Monolith", screens_mod, "connect_sheet := mod.widgets.ConnectSheet{}"),
        ("Classic", shell_classic, "connect_sheet := mod.widgets.ClassicConnectSheet{}"),
    ] {
        let np_idx = shell_src
            .find("now_playing_overlay :=")
            .unwrap_or_else(|| panic!("Missing now_playing_overlay in {skin} shell"));
        let conn_idx = shell_src
            .find(sheet_type)
            .unwrap_or_else(|| panic!("Missing {sheet_type} in {skin} shell"));
        let toast_idx = shell_src
            .find("toast_layer :=")
            .unwrap_or_else(|| panic!("Missing toast_layer in {skin} shell"));
        let choice_idx = shell_src
            .find("choice_sheet :=")
            .unwrap_or_else(|| panic!("Missing choice_sheet in {skin} shell"));
        assert!(
            np_idx < conn_idx && conn_idx < toast_idx && conn_idx < choice_idx,
            "Invalid ConnectSheet z-order in {skin} shell (must be above now_playing_overlay and below toast_layer & choice_sheet)"
        );
    }

    for widget_id in [
        "btn_mini_devices :=",
        "btn_np_devices :=",
        "np_remote_banner :=",
        "btn_np_listen_here :=",
    ] {
        assert!(
            player_mono.contains(widget_id),
            "Missing Monolith player Connect widget {widget_id}"
        );
        assert!(
            player_classic.contains(widget_id),
            "Missing Classic player Connect widget {widget_id}"
        );
    }

    for widget_id in [
        "connect_scrim :=",
        "connect_panel :=",
        "connect_grip :=",
        "connect_vol_slider :=",
        "btn_connect_mute :=",
        "connect_qr_view :=",
        "connect_input_field :=",
        "btn_connect_paste :=",
        "btn_connect_submit :=",
        "btn_connect_listen_here :=",
        "connect_dev_0 :=",
        "connect_dev_15 :=",
    ] {
        assert!(
            overlays_mono.contains(widget_id),
            "Missing Monolith ConnectSheet widget {widget_id}"
        );
        assert!(
            overlays_classic.contains(widget_id),
            "Missing Classic ConnectSheet widget {widget_id}"
        );
    }

    for widget_id in [
        "pref_connect_enabled :=",
        "pref_connect_name :=",
        "pref_connect_mode :=",
        "pref_connect_url :=",
        "pref_connect_devices :=",
        "btn_connect_qr :=",
        "btn_connect_code :=",
        "btn_connect_show_qr :=",
        "btn_connect_create_code :=",
        "connect_status_note :=",
    ] {
        assert!(
            settings_mono.contains(widget_id),
            "Missing Monolith settings Connect control {widget_id}"
        );
        assert!(
            settings_classic.contains(widget_id),
            "Missing Classic settings Connect control {widget_id}"
        );
    }

    println!(
        "Mobile UI checks passed, {} widget names, {} font_size checks, Monolith invariants OK",
        declared.len(),
        font_count
    );
}
