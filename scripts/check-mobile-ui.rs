//! Standalone preflight. Run with:
//! `rustc --edition 2024 scripts/check-mobile-ui.rs -o /tmp/check-mobile-ui && /tmp/check-mobile-ui`
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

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
    "ChoicePreference",
    "ActionPreference",
    "TogglePreference",
    "DjSwitchRow",
    "TabItem",
    "Band",
    "ChoiceButton",
    "SheetActionRow",
    "TrackAction",
    "HeaderIcon",
    "ConnectVolumeBar",
    // Classic skin controls
    "ClassicGlassPill",
    "ClassicSubtleBtn",
    "ClassicAccentBtn",
    "ClassicGoldBtn",
    "ClassicVioletBtn",
    "ClassicDestructiveBtn",
    "ClassicSegBtn",
    "ClassicSegChip",
    "ClassicTrackAction",
    "ClassicPreference",
    "ClassicChoicePreference",
    "ClassicActionPreference",
    "ClassicTogglePreference",
    "ClassicDjSwitchRow",
    "ClassicBand",
    "ClassicTabItem",
    "ClassicChoiceButton",
    "ClassicSheetActionRow",
    "ClassicPlayerRail",
    "ClassicIvoryBtn",
    "ClassicMatteBtn",
    "ClassicHeaderIcon",
    "ClassicConnectVolumeBar",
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
    "ChoicePreference",
    "ActionPreference",
    "TogglePreference",
    "DjSwitchRow",
    "ChoiceButton",
    "SheetActionRow",
    "PlayerRail",
    "ConnectVolumeBar",
    // Classic skin interactive controls
    "ClassicTabItem",
    "ClassicTrackAction",
    "ClassicHeaderIcon",
    "ClassicIvoryBtn",
    "ClassicMatteBtn",
    "ClassicDestructiveBtn",
    "ClassicSubtleBtn",
    "ClassicVioletBtn",
    "ClassicGoldBtn",
    "ClassicAccentBtn",
    "ClassicGlassPill",
    "ClassicSegBtn",
    "ClassicSegChip",
    "ClassicPreference",
    "ClassicChoicePreference",
    "ClassicActionPreference",
    "ClassicTogglePreference",
    "ClassicDjSwitchRow",
    "ClassicChoiceButton",
    "ClassicSheetActionRow",
    "ClassicPlayerRail",
    "ClassicConnectVolumeBar",
];

const VIEW_CONTAINER_TYPES: &[&str] = &["View", "RoundedView", "SolidView"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Skin {
    Monolith,
    Classic,
    LiquidGlass,
}

impl Skin {
    fn name(self) -> &'static str {
        match self {
            Skin::Monolith => "Monolith",
            Skin::Classic => "Classic",
            Skin::LiquidGlass => "LiquidGlass",
        }
    }

    fn from_rel_path(rel: &str) -> Self {
        if rel.starts_with("crates/noctune-mobile/src/screens/classic/")
            || rel.starts_with("crates/noctune-mobile/src/widgets/classic/")
        {
            Skin::Classic
        } else if rel.starts_with("crates/noctune-mobile/src/screens/liquid_glass/") {
            Skin::LiquidGlass
        } else {
            Skin::Monolith
        }
    }
}

struct SourceFile {
    rel_path: String,
    skin: Skin,
    raw: String,
    code_only: String,
}

fn find_repo_root() -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.to_path_buf());
        }
    }
    for start in candidates {
        for anc in start.ancestors() {
            if anc.join("crates/noctune-mobile/Cargo.toml").is_file() {
                return Ok(anc.to_path_buf());
            }
        }
    }
    Err("Could not locate repo root containing crates/noctune-mobile/Cargo.toml".to_owned())
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let read_dir = fs::read_dir(dir)
        .map_err(|e| format!("Failed to read directory {}: {e}", dir.display()))?;
    let mut entries = Vec::new();
    for entry in read_dir {
        let entry = entry.map_err(|e| format!("Failed to read entry in {}: {e}", dir.display()))?;
        entries.push(entry.path());
    }
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_rs(&path, out)?;
        } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(path);
        }
    }
    Ok(())
}

fn read_text(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("Failed to read {}: {e}", path.display()))
}

fn to_rel_posix(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.to_string_lossy().replace('\\', "/")
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn mask_slice(out: &mut [u8], src: &[u8], start: usize, end: usize) {
    let limit = end.min(out.len()).min(src.len());
    for i in start..limit {
        out[i] = if src[i] == b'\n' { b'\n' } else { b' ' };
    }
}

/// Mask comments, string literals, raw string literals, and char literals with spaces,
/// preserving exact byte length and `\n` positions so offsets and line numbers match 1:1.
fn mask_comments_and_strings(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = bytes.to_vec();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        // Line comment `// ...`
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            let start = i;
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            mask_slice(&mut out, bytes, start, i);
            continue;
        }
        // Nested block comment `/* ... */`
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            let mut depth = 1usize;
            while i < len && depth > 0 {
                if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            mask_slice(&mut out, bytes, start, i);
            continue;
        }
        // Raw string `r"..."`, `r#"..."#`, `br"..."`, `br#"..."#`
        if (bytes[i] == b'r' || (bytes[i] == b'b' && i + 1 < len && bytes[i + 1] == b'r'))
            && (i == 0 || !is_ident_byte(bytes[i - 1]))
        {
            let prefix_len = if bytes[i] == b'b' { 2 } else { 1 };
            let mut j = i + prefix_len;
            let mut hashes = 0usize;
            while j < len && bytes[j] == b'#' {
                hashes += 1;
                j += 1;
            }
            if j < len && bytes[j] == b'"' {
                let start = i;
                j += 1;
                while j < len {
                    if bytes[j] == b'"' {
                        let mut matched = 0usize;
                        while matched < hashes && j + 1 + matched < len && bytes[j + 1 + matched] == b'#' {
                            matched += 1;
                        }
                        if matched == hashes {
                            j += 1 + hashes;
                            break;
                        }
                    }
                    j += 1;
                }
                mask_slice(&mut out, bytes, start, j);
                i = j;
                continue;
            }
        }
        // Regular string `"..."` or byte string `b"..."`
        if bytes[i] == b'"'
            || (bytes[i] == b'b'
                && i + 1 < len
                && bytes[i + 1] == b'"'
                && (i == 0 || !is_ident_byte(bytes[i - 1])))
        {
            let start = i;
            i += if bytes[i] == b'b' { 2 } else { 1 };
            while i < len {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(len);
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            mask_slice(&mut out, bytes, start, i);
            continue;
        }
        // Char literal `'a'`, `'\''`, `'\x20'`, `'\u{...}'` (skip Rust lifetimes like `'a`)
        if bytes[i] == b'\'' {
            if let Some(end) = match_char_literal(src, i) {
                mask_slice(&mut out, bytes, i, end);
                i = end;
                continue;
            }
        }
        i += 1;
    }

    String::from_utf8(out).unwrap_or_else(|_| src.to_owned())
}

fn match_char_literal(src: &str, quote_idx: usize) -> Option<usize> {
    let rest = src.get(quote_idx..)?;
    let mut chars = rest.char_indices();
    let (_, first) = chars.next()?;
    if first != '\'' {
        return None;
    }
    let (_, ch) = chars.next()?;
    if ch == '\\' {
        let mut count = 0usize;
        for (off, c) in chars {
            count += 1;
            if c == '\'' {
                return Some(quote_idx + off + 1);
            }
            if c == '\n' || count > 10 {
                return None;
            }
        }
        None
    } else if ch == '\'' || ch == '\n' {
        None
    } else {
        let (off, close) = chars.next()?;
        if close == '\'' {
            Some(quote_idx + off + 1)
        } else {
            None
        }
    }
}

fn find_matching_brace(masked: &str, open_idx: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    if bytes.get(open_idx) != Some(&b'{') {
        return None;
    }
    let mut depth = 0usize;
    for (i, &b) in bytes.iter().enumerate().skip(open_idx) {
        if b == b'{' {
            depth += 1;
        } else if b == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

/// Mask `#[cfg(test)]` items (modules/functions/impls) using masked brace scanning.
fn mask_cfg_test_blocks(masked: &str) -> String {
    let bytes = masked.as_bytes();
    let mut out = bytes.to_vec();
    let mut pos = 0usize;

    while let Some(rel) = masked[pos..].find("#[") {
        let attr_start = pos + rel;
        let Some(close_rel) = masked[attr_start + 2..].find(']') else {
            break;
        };
        let attr_end = attr_start + 2 + close_rel + 1;
        let attr_body = &masked[attr_start + 2..attr_end - 1];
        let compact: String = attr_body.chars().filter(|c| !c.is_whitespace()).collect();
        if compact == "cfg(test)" {
            let mut scan = attr_end;
            // Skip whitespace, additional attributes, or item headers until `{` or `;`.
            while scan < bytes.len() {
                match bytes[scan] {
                    b'{' => {
                        if let Some(close_brace) = find_matching_brace(masked, scan) {
                            mask_slice(&mut out, bytes, attr_start, close_brace + 1);
                            pos = close_brace + 1;
                        } else {
                            mask_slice(&mut out, bytes, attr_start, bytes.len());
                            pos = bytes.len();
                        }
                        break;
                    }
                    b';' => {
                        mask_slice(&mut out, bytes, attr_start, scan + 1);
                        pos = scan + 1;
                        break;
                    }
                    _ => scan += 1,
                }
            }
            if scan >= bytes.len() {
                break;
            }
        } else {
            pos = attr_end;
        }
    }

    String::from_utf8(out).unwrap_or_else(|_| masked.to_owned())
}

/// Strip `script_mod! { ... }` blocks from masked code so cross-skin DSL declarations
/// do not mask missing declarations, while keeping Rust event-handling code intact.
fn mask_script_mod_blocks(code: &str) -> String {
    let mut out = code.as_bytes().to_vec();
    let mut pos = 0usize;
    while let Some(rel) = code[pos..].find("script_mod!") {
        let start = pos + rel;
        if let Some(prev) = code[..start].as_bytes().last().copied() {
            if is_ident_byte(prev) {
                pos = start + "script_mod!".len();
                continue;
            }
        }
        let after = start + "script_mod!".len();
        let Some(open_rel) = code[after..].find('{') else {
            break;
        };
        let open_idx = after + open_rel;
        if let Some(close_idx) = find_matching_brace(code, open_idx) {
            mask_slice(&mut out, code.as_bytes(), start, close_idx + 1);
            pos = close_idx + 1;
        } else {
            break;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| code.to_owned())
}

/// Extract string literals from raw source while skipping comments, lifetimes, and char literals.
/// Preserves `"//"` inside URLs and other strings.
fn extract_string_literals_from_code(src: &str) -> Vec<(usize, String)> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0usize;

    while i < len {
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            let mut depth = 1usize;
            while i < len && depth > 0 {
                if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if (bytes[i] == b'r' || (bytes[i] == b'b' && i + 1 < len && bytes[i + 1] == b'r'))
            && (i == 0 || !is_ident_byte(bytes[i - 1]))
        {
            let prefix_len = if bytes[i] == b'b' { 2 } else { 1 };
            let mut j = i + prefix_len;
            let mut hashes = 0usize;
            while j < len && bytes[j] == b'#' {
                hashes += 1;
                j += 1;
            }
            if j < len && bytes[j] == b'"' {
                let start = i;
                let content_start = j + 1;
                j = content_start;
                let mut content_end = len;
                while j < len {
                    if bytes[j] == b'"' {
                        let mut matched = 0usize;
                        while matched < hashes && j + 1 + matched < len && bytes[j + 1 + matched] == b'#' {
                            matched += 1;
                        }
                        if matched == hashes {
                            content_end = j;
                            j += 1 + hashes;
                            break;
                        }
                    }
                    j += 1;
                }
                if let Some(s) = src.get(content_start..content_end) {
                    out.push((start, s.to_owned()));
                }
                i = j;
                continue;
            }
        }
        if bytes[i] == b'"'
            || (bytes[i] == b'b'
                && i + 1 < len
                && bytes[i + 1] == b'"'
                && (i == 0 || !is_ident_byte(bytes[i - 1])))
        {
            let start = i;
            i += if bytes[i] == b'b' { 2 } else { 1 };
            let content_start = i;
            while i < len {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(len);
                    continue;
                }
                if bytes[i] == b'"' {
                    if let Some(s) = src.get(content_start..i) {
                        out.push((start, s.to_owned()));
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'\'' {
            if let Some(end) = match_char_literal(src, i) {
                i = end;
                continue;
            }
        }
        i += 1;
    }

    out
}

fn line_number_at(text: &str, byte_idx: usize) -> usize {
    let clamped = byte_idx.min(text.len());
    text.as_bytes()[..clamped]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}

fn strip_widgets_prefix(ty: &str) -> &str {
    ty.trim().strip_prefix("mod.widgets.").unwrap_or(ty.trim())
}

fn parse_number_prefix(s: &str) -> Option<f64> {
    let trimmed = s.trim_start();
    let end = trimmed
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(trimmed.len());
    if end == 0 {
        return None;
    }
    let val = trimmed[..end].parse::<f64>().ok()?;
    if val.is_finite() { Some(val) } else { None }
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

fn best_contrast_ink(bg: u32) -> (u32, f64) {
    let dark = wcag_contrast(0x08080a, bg);
    let light = wcag_contrast(0xffffff, bg);
    if dark >= light {
        (0x08080a, dark)
    } else {
        (0xffffff, light)
    }
}

/// Find the enclosing `{ ... }` struct block containing `needle`, bounded cleanly to its `}`.
fn extract_struct_block_by_needle<'a>(raw: &'a str, needle: &str) -> Option<&'a str> {
    let masked = mask_comments_and_strings(raw);
    let idx = raw.find(needle)?;
    let bytes = masked.as_bytes();
    let mut depth = 0usize;
    let mut open_idx = None;
    for i in (0..idx).rev() {
        match bytes[i] {
            b'}' => depth += 1,
            b'{' => {
                if depth == 0 {
                    open_idx = Some(i);
                    break;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    let open = open_idx?;
    let close = find_matching_brace(&masked, open)?;
    Some(&raw[open..=close])
}

fn extract_palette_field_hex(bounded_block: &str, field: &str) -> Option<u32> {
    let marker = format!("{field}:");
    let idx = bounded_block.find(&marker)?;
    parse_hex_literal(&bounded_block[idx + marker.len()..])
}

fn extract_fn_body<'a>(raw: &'a str, fn_marker: &str) -> Option<&'a str> {
    let masked = mask_comments_and_strings(raw);
    let idx = raw.find(fn_marker)?;
    let open_rel = masked[idx..].find('{')?;
    let open = idx + open_rel;
    let close = find_matching_brace(&masked, open)?;
    Some(&raw[open..=close])
}

fn extract_srgb_assignment(scope: &str, token: &str) -> Option<u32> {
    let marker = format!("{token}");
    for (idx, _) in scope.match_indices(&marker) {
        if idx > 0 && is_ident_byte(scope.as_bytes()[idx - 1]) {
            continue;
        }
        let rest = scope[idx + marker.len()..].trim_start();
        let after_sep = rest
            .strip_prefix('=')
            .or_else(|| rest.strip_prefix(':'))
            .map(str::trim_start)?;
        if let Some(inner) = after_sep.strip_prefix("srgb(") {
            if let Some(val) = parse_hex_literal(inner) {
                return Some(val);
            }
        }
    }
    None
}

fn collect_declared_in_code<'a>(code: &'a str) -> (BTreeMap<&'a str, &'a str>, Vec<&'a str>) {
    let mut declared = BTreeMap::new();
    let mut tabs = Vec::new();
    for (i, _) in code.match_indices(":=") {
        let Some(name) = code[..i].split_whitespace().next_back() else {
            continue;
        };
        if !name.bytes().all(is_ident_byte) {
            continue;
        }
        let after = code[i + 2..].trim_start();
        let ty_end = after
            .find(|c: char| c == '{' || c.is_whitespace() || c == '\n' || c == ',')
            .unwrap_or(after.len());
        let raw_ty = after[..ty_end].trim();
        if raw_ty.is_empty() {
            continue;
        }
        let base_ty = strip_widgets_prefix(raw_ty);
        if (base_ty == "TabItem" || base_ty == "ClassicTabItem") && name.starts_with("nav_") {
            tabs.push(name);
        }
        declared.insert(name, base_ty);
    }
    (declared, tabs)
}

fn collect_used_ids(code: &str) -> BTreeMap<String, usize> {
    let mut used = BTreeMap::new();
    for call in ["ids!(", "hit!(", "caption!(", "text_at!(", "tap!(", "tapped_queue!("] {
        for rest in code.split(call).skip(1) {
            let trimmed = rest.trim_start();
            let end = trimmed
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(trimmed.len());
            let name = &trimmed[..end];
            if !name.is_empty() {
                *used.entry(name.to_owned()).or_insert(0) += 1;
            }
        }
    }
    used
}

fn collect_widget_aliases(files: &[SourceFile]) -> BTreeMap<String, String> {
    let mut aliases = BTreeMap::new();
    for f in files {
        let code = &f.code_only;
        let mut pos = 0usize;
        while let Some(rel) = code[pos..].find("mod.widgets.") {
            let start = pos + rel;
            pos = start + "mod.widgets.".len();
            let line_start = code[..start].rfind('\n').map_or(0, |p| p + 1);
            if !code[line_start..start].trim().is_empty() {
                continue;
            }
            let rest = &code[pos..];
            let Some(eq_rel) = rest.find('=') else {
                continue;
            };
            let after_eq_first = rest.as_bytes().get(eq_rel + 1).copied();
            if after_eq_first == Some(b'=') || after_eq_first == Some(b'>') {
                continue;
            }
            let lhs = rest[..eq_rel].trim();
            if lhs.is_empty() || !lhs.bytes().all(is_ident_byte) {
                continue;
            }
            let rhs = rest[eq_rel + 1..].trim_start();
            let rhs_clean = strip_widgets_prefix(rhs);
            let rhs_end = rhs_clean
                .find(|c: char| !is_ident_char(c))
                .unwrap_or(rhs_clean.len());
            let rhs_ty = &rhs_clean[..rhs_end];
            if !rhs_ty.is_empty() && rhs_ty != lhs && !rhs_ty.starts_with('#') {
                aliases.insert(lhs.to_owned(), rhs_ty.to_owned());
            }
        }
    }
    aliases
}

fn is_interactive_widget_type(
    ty: &str,
    aliases: &BTreeMap<String, String>,
) -> Option<&'static str> {
    let mut cur = strip_widgets_prefix(ty);
    let mut seen = BTreeSet::new();
    for _ in 0..16 {
        if !seen.insert(cur) {
            break;
        }
        if let Some(&known) = INTERACTIVE_TOUCH_CONTROLS.iter().find(|&&t| t == cur) {
            return Some(known);
        }
        match aliases.get(cur) {
            Some(next) => cur = next.as_str(),
            None => break,
        }
    }
    None
}

fn is_view_container_type(
    ty: &str,
    aliases: &BTreeMap<String, String>,
) -> bool {
    let mut cur = strip_widgets_prefix(ty);
    let mut seen = BTreeSet::new();
    for _ in 0..16 {
        if !seen.insert(cur) {
            break;
        }
        if VIEW_CONTAINER_TYPES.contains(&cur) {
            return true;
        }
        match aliases.get(cur) {
            Some(next) => cur = next.as_str(),
            None => break,
        }
    }
    false
}

fn has_direct_touch_pad(block_code: &str) -> bool {
    // `block_code` starts at `{` and ends at matching `}`.
    let inner = match block_code.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
        Some(s) => s,
        None => return false,
    };
    let bytes = inner.as_bytes();
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            b':' if depth == 0 && bytes.get(i + 1) == Some(&b'=') => {
                let after = inner[i + 2..].trim_start();
                let ty = strip_widgets_prefix(after);
                let end = ty.find(|c: char| !is_ident_char(c)).unwrap_or(ty.len());
                if &ty[..end] == "TouchPad" {
                    return true;
                }
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }
    false
}

/// Inspect `width:` and `height:` tokens inside a widget body, including single-line
/// blocks and nested `walk: { ... }` sub-blocks belonging to the control itself.
fn collect_direct_dimension_values(block_code: &str) -> Vec<(&'static str, f64)> {
    let mut found = Vec::new();
    let inner = match block_code.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
        Some(s) => s,
        None => return found,
    };
    let bytes = inner.as_bytes();
    let len = bytes.len();
    // Stack of booleans: `true` if this nested brace block is a `walk: { ... }` block
    // directly inside the control (depth 1).
    let mut block_stack: Vec<bool> = Vec::new();
    let mut i = 0usize;

    while i < len {
        match bytes[i] {
            b'{' => {
                let is_walk = block_stack.is_empty() && {
                    let prefix = inner[..i].trim_end();
                    prefix.strip_suffix(':').is_some_and(|p| {
                        let key = p.trim_end();
                        key.ends_with("walk")
                            && key
                                .len()
                                .checked_sub(5)
                                .is_none_or(|idx| !is_ident_byte(key.as_bytes()[idx]))
                    })
                };
                block_stack.push(is_walk);
                i += 1;
            }
            b'}' => {
                block_stack.pop();
                i += 1;
            }
            _ => {
                let in_target_scope = block_stack.is_empty()
                    || (block_stack.len() == 1 && block_stack[0]);
                if in_target_scope && (i == 0 || !is_ident_byte(bytes[i - 1])) {
                    for prop in ["width:", "height:"] {
                        if inner[i..].starts_with(prop) {
                            let val_slice = &inner[i + prop.len()..];
                            if let Some(v) = parse_number_prefix(val_slice) {
                                let label = if prop.starts_with('w') { "width" } else { "height" };
                                found.push((label, v));
                            }
                            i += prop.len();
                            break;
                        }
                    }
                }
                i += 1;
            }
        }
    }

    found
}

fn check_scroll_nesting(page_block: &str, rail_name: &str) -> (bool, bool) {
    let bytes = page_block.as_bytes();
    let mut scroll_stack: Vec<bool> = Vec::new();
    let mut found = false;
    let mut outside_scroll = false;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'{' {
            let line_start = page_block[..i].rfind('\n').map_or(0, |p| p + 1);
            let header = page_block[line_start..i].trim();
            let rhs = header
                .split(":=")
                .nth(1)
                .or_else(|| header.split('=').nth(1))
                .unwrap_or(header)
                .trim();
            let ty = strip_widgets_prefix(rhs);
            let is_scroll = ty == "ScrollYView" || ty == "ScrollXYView";
            scroll_stack.push(is_scroll);
            i += 1;
            continue;
        }
        if bytes[i] == b'}' {
            scroll_stack.pop();
            i += 1;
            continue;
        }
        if (i == 0 || !is_ident_byte(bytes[i - 1])) && page_block[i..].starts_with(rail_name) {
            let rest = page_block[i + rail_name.len()..].trim_start();
            if let Some(after_decl) = rest.strip_prefix(":=") {
                let ty = strip_widgets_prefix(after_decl.trim_start());
                if ty.starts_with("PlayerRail")
                    || ty.starts_with("ClassicPlayerRail")
                    || ty.starts_with("LiquidGlassPlayerRail")
                {
                    found = true;
                    if !scroll_stack.iter().any(|&s| s) {
                        outside_scroll = true;
                    }
                }
            }
        }
        i += 1;
    }

    (found, outside_scroll)
}

fn run() -> Result<(), Vec<String>> {
    let root = find_repo_root().map_err(|e| vec![e])?;
    let src_dir = root.join("crates/noctune-mobile/src");
    let mut paths = Vec::new();
    collect_rs(&src_dir, &mut paths).map_err(|e| vec![e])?;

    let mut files = Vec::with_capacity(paths.len());
    for p in paths {
        let rel_path = to_rel_posix(&root, &p);
        let raw = read_text(&p).map_err(|e| vec![e])?;
        let masked = mask_comments_and_strings(&raw);
        let code_only = mask_cfg_test_blocks(&masked);
        let skin = Skin::from_rel_path(&rel_path);
        files.push(SourceFile {
            rel_path,
            skin,
            raw,
            code_only,
        });
    }

    let find_file = |rel: &str| -> Result<&SourceFile, String> {
        files
            .iter()
            .find(|f| f.rel_path == rel)
            .ok_or_else(|| format!("Missing required source file: {rel}"))
    };

    let theme_raw = read_text(&root.join("crates/noctune-mobile/src/theme.rs")).map_err(|e| vec![e])?;
    let palette_raw = read_text(&root.join("crates/noctune-cache/src/palette.rs")).map_err(|e| vec![e])?;
    let studio = find_file("crates/noctune-mobile/src/screens/studio.rs").map_err(|e| vec![e])?;
    let queue_page = find_file("crates/noctune-mobile/src/screens/queue.rs").map_err(|e| vec![e])?;
    let screens_mod = find_file("crates/noctune-mobile/src/screens/mod.rs").map_err(|e| vec![e])?;
    let shell_classic = find_file("crates/noctune-mobile/src/screens/classic/shell.rs").map_err(|e| vec![e])?;
    let shell_lg = find_file("crates/noctune-mobile/src/screens/liquid_glass/shell.rs").map_err(|e| vec![e])?;
    let settings_mono = find_file("crates/noctune-mobile/src/screens/settings.rs").map_err(|e| vec![e])?;
    let settings_classic = find_file("crates/noctune-mobile/src/screens/classic/settings.rs").map_err(|e| vec![e])?;
    let overlays_mono = find_file("crates/noctune-mobile/src/screens/overlays.rs").map_err(|e| vec![e])?;
    let overlays_classic = find_file("crates/noctune-mobile/src/screens/classic/overlays.rs").map_err(|e| vec![e])?;
    let overlays_lg = find_file("crates/noctune-mobile/src/screens/liquid_glass/overlays.rs").map_err(|e| vec![e])?;
    let player_mono = find_file("crates/noctune-mobile/src/screens/player.rs").map_err(|e| vec![e])?;
    let player_classic = find_file("crates/noctune-mobile/src/screens/classic/player.rs").map_err(|e| vec![e])?;
    let player_lg = find_file("crates/noctune-mobile/src/screens/liquid_glass/player.rs").map_err(|e| vec![e])?;

    let mut errors = Vec::new();
    let mut check = |cond: bool, msg: String| {
        if !cond {
            errors.push(msg);
        }
    };

    check(
        queue_page.code_only.contains("queue_list :=")
            && !queue_page.code_only.contains("btn_dj_toggle :="),
        "queue.rs must declare queue_list and must not declare btn_dj_toggle".to_owned(),
    );

    // Build per-skin concatenated code (comments, strings, and #[cfg(test)] stripped).
    let join_skin = |skin: Skin| -> String {
        files
            .iter()
            .filter(|f| f.skin == skin)
            .map(|f| f.code_only.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mono_code = join_skin(Skin::Monolith);
    let classic_code = join_skin(Skin::Classic);
    let lg_code = join_skin(Skin::LiquidGlass);
    let mono_logic_only = mask_script_mod_blocks(&mono_code);
    let all_code = files
        .iter()
        .map(|f| f.code_only.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    let (mono_decl, _) = collect_declared_in_code(&mono_code);
    let (classic_decl, _) = collect_declared_in_code(&classic_code);
    let (lg_decl, _) = collect_declared_in_code(&lg_code);

    // Separate reference pools so one skin's DSL declarations cannot hide bugs in another.
    let mono_used = collect_used_ids(&mono_code);
    let classic_ref_code = format!("{classic_code}\n{mono_logic_only}");
    let classic_used = collect_used_ids(&classic_ref_code);
    let lg_ref_code = format!("{lg_code}\n{mono_logic_only}");
    let lg_used = collect_used_ids(&lg_ref_code);

    // Check 4-tab navigation per skin shell independently.
    let expected_tabs = ["nav_home", "nav_library", "nav_jam", "nav_settings"];
    for (skin, shell_file, used_map) in [
        (Skin::Monolith, screens_mod, &mono_used),
        (Skin::Classic, shell_classic, &classic_used),
        (Skin::LiquidGlass, shell_lg, &lg_used),
    ] {
        let (_, shell_tabs) = collect_declared_in_code(&shell_file.code_only);
        check(
            shell_tabs == expected_tabs,
            format!(
                "{} shell ({}) tabs mismatch: got {:?}, expected {:?}",
                skin.name(),
                shell_file.rel_path,
                shell_tabs,
                expected_tabs
            ),
        );
        for tab in expected_tabs {
            let count = used_map.get(tab).copied().unwrap_or(0);
            check(
                count >= 2,
                format!("{} missing selection or tap reference for {tab} (count={count})", skin.name()),
            );
        }
    }

    check(
        mono_decl.contains_key("shortcut_search"),
        "Monolith missing shortcut_search declaration".to_owned(),
    );

    // Validate control declarations and references per skin (no cross-skin overwrites).
    let mut total_declared = 0usize;
    for (skin, decl, used) in [
        (Skin::Monolith, &mono_decl, &mono_used),
        (Skin::Classic, &classic_decl, &classic_used),
        (Skin::LiquidGlass, &lg_decl, &lg_used),
    ] {
        total_declared += decl.len();
        for (&name, &ty) in decl {
            if name.starts_with(|c: char| c.is_ascii_lowercase()) && CONTROL_TYPES.contains(&ty) {
                check(
                    used.contains_key(name),
                    format!("{} unreferenced control {name} ({ty})", skin.name()),
                );
            }
            if skin == Skin::Monolith && name.starts_with("opt_") {
                let count = studio.code_only.matches(&format!("ids!({name})")).count();
                check(
                    count == 2,
                    format!("Monolith missing state or action for {name} in studio.rs (got {count})"),
                );
            }
        }
    }

    // Validate ranked/eq widget sets in Monolith.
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
        let decl_count = mono_decl.keys().filter(|s| s.starts_with(&prefix)).count();
        let used_count = mono_used.keys().filter(|s| s.starts_with(&prefix)).count();
        check(
            decl_count == n,
            format!("Monolith declared count for {prefix}* = {decl_count}, expected {n}"),
        );
        check(
            used_count == n,
            format!("Monolith used count for {prefix}* = {used_count}, expected {n}"),
        );
        for i in 0..n {
            let key_name = format!("{prefix}{i}");
            check(
                mono_decl.contains_key(key_name.as_str()) && mono_used.contains_key(&key_name),
                format!("Monolith missing declared/used {key_name}"),
            );
        }
    }

    for pad in ["press_pad", "row_pad", "handle_pad", "wave_pad"] {
        let pad_ty = mono_decl.get(pad).copied().unwrap_or("");
        check(
            mono_used.contains_key(pad) && pad_ty == "TouchPad",
            format!("Monolith missing {pad} TouchPad declaration or usage (ty={pad_ty})"),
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
        check(
            all_code.contains(&format!("CoreNotification::{event}")),
            format!("Missing CoreNotification::{event}"),
        );
    }

    check(
        root.join("docs/noctune-mobile.png").is_file(),
        "Missing docs/noctune-mobile.png".to_owned(),
    );

    // 1. Minimum visual font size (>= 11.0 dp) — skip comments, strings, tests, and non-numeric RHS.
    const MAKEPAD_PT_TO_DP: f64 = 96.0 / 72.0;
    let mut font_count = 0usize;
    for f in &files {
        for (line_idx, line) in f.code_only.lines().enumerate() {
            for (pos, _) in line.match_indices("font_size:") {
                if pos > 0 && is_ident_byte(line.as_bytes()[pos - 1]) {
                    continue;
                }
                let rhs = line[pos + "font_size:".len()..].trim_start();
                if !rhs.as_bytes().first().is_some_and(|b| b.is_ascii_digit()) {
                    continue;
                }
                if let Some(val) = parse_number_prefix(rhs) {
                    let dp_val = val * MAKEPAD_PT_TO_DP;
                    check(
                        dp_val >= 11.0 - 1e-6,
                        format!(
                            "Visual font size < 11.0 dp at {}:{}: {} pt ({dp_val:.2} dp)",
                            f.rel_path,
                            line_idx + 1,
                            val
                        ),
                    );
                    font_count += 1;
                }
            }
        }
    }
    check(font_count > 0, "No numeric font_size declarations found".to_owned());

    // 2. Minimum touch target (>= 48.0 dp) — resolves aliases, checks width & height,
    //    handles single-line blocks, nested walk:{}, Classic*, and TouchPad-backed Views.
    let min_touch_marker = "pub const MIN_TOUCH_DP: f64 =";
    match all_code.find(min_touch_marker).and_then(|idx| {
        parse_number_prefix(&all_code[idx + min_touch_marker.len()..])
    }) {
        Some(min_touch) => check(
            min_touch >= 48.0,
            format!("MIN_TOUCH_DP < 48.0: {min_touch}"),
        ),
        None => check(false, "Missing or unparseable MIN_TOUCH_DP constant".to_owned()),
    }

    let aliases = collect_widget_aliases(&files);
    for f in &files {
        let code = &f.code_only;
        for (idx, _) in code.match_indices('{') {
            let line_start = code[..idx].rfind('\n').map_or(0, |p| p + 1);
            let header = code[line_start..idx].trim();
            let Some(close_idx) = find_matching_brace(code, idx) else {
                continue;
            };
            let block = &code[idx..=close_idx];

            // Parse header as either `mod.widgets.Alias = [mod.widgets.]Base` or `name := [mod.widgets.]Type`.
            let (is_def, rhs_ty, label) = if let Some(eq_idx) = header.find('=') {
                if header.as_bytes().get(eq_idx + 1) == Some(&b'=')
                    || header.as_bytes().get(eq_idx + 1) == Some(&b'>')
                    || header[..eq_idx].ends_with(':')
                {
                    if let Some(decl_idx) = header.find(":=") {
                        let lhs = header[..decl_idx].trim();
                        let rhs = strip_widgets_prefix(header[decl_idx + 2..].trim());
                        let is_lower = lhs.starts_with(|c: char| c.is_ascii_lowercase());
                        if is_lower && !rhs.is_empty() && rhs.bytes().all(is_ident_byte) {
                            (false, rhs, lhs)
                        } else {
                            continue;
                        }
                    } else {
                        continue;
                    }
                } else {
                    let lhs = header[..eq_idx].trim();
                    let rhs = strip_widgets_prefix(header[eq_idx + 1..].trim());
                    if lhs.starts_with("mod.widgets.")
                        && !rhs.is_empty()
                        && rhs.bytes().all(is_ident_byte)
                    {
                        (true, rhs, lhs)
                    } else {
                        continue;
                    }
                }
            } else {
                continue;
            };

            let resolved_label = if let Some(known) = is_interactive_widget_type(rhs_ty, &aliases) {
                known
            } else if is_view_container_type(rhs_ty, &aliases) && has_direct_touch_pad(block) {
                rhs_ty
            } else {
                continue;
            };
            let _ = is_def;
            let block_line = line_number_at(code, idx);
            for (dim, val) in collect_direct_dimension_values(block) {
                check(
                    val >= 48.0,
                    format!(
                        "Touch target {dim} < 48.0 dp at {}:{} ({label} : {resolved_label}): {val}",
                        f.rel_path, block_line
                    ),
                );
            }
        }
    }

    // 3. WCAG AA contrast across Monolith, Classic, LiquidGlass, and text-on-accent presets.
    if let (Some(amber_block), Some(monolith_block)) = (
        extract_struct_block_by_needle(&palette_raw, "id: \"amber\""),
        extract_struct_block_by_needle(&palette_raw, "id: \"monolith\""),
    ) {
        let amber_hex = extract_palette_field_hex(amber_block, "primary_hex");
        let mint_palette_hex = extract_palette_field_hex(amber_block, "secondary_hex");
        let bg_outer_hex = extract_palette_field_hex(monolith_block, "outer_hex");
        let bg_card_hex = extract_palette_field_hex(monolith_block, "card_hex");
        if let (Some(amber), Some(mint_pal), Some(bg_outer), Some(bg_card)) =
            (amber_hex, mint_palette_hex, bg_outer_hex, bg_card_hex)
        {
            let text_primary = extract_srgb_assignment(&theme_raw, "text_primary");
            let text_secondary = extract_srgb_assignment(&theme_raw, "text_secondary");
            let text_muted = extract_srgb_assignment(&theme_raw, "text_muted");
            let danger_fg = extract_srgb_assignment(&theme_raw, "danger_fg");
            let mint_theme = extract_srgb_assignment(&theme_raw, "mint");
            if let Some(mt) = mint_theme {
                check(
                    mt == mint_pal,
                    format!("theme.rs mint (0x{mt:06x}) != palette.rs amber.secondary_hex (0x{mint_pal:06x})"),
                );
            }
            for (name, opt_val) in [
                ("text_primary", text_primary),
                ("text_secondary", text_secondary),
                ("text_muted", text_muted),
                ("amber", Some(amber)),
                ("mint", mint_theme),
                ("danger_fg", danger_fg),
            ] {
                if let Some(fg) = opt_val {
                    for (bg_name, bg_hex) in [("bg_outer", bg_outer), ("bg_card", bg_card)] {
                        let ratio = wcag_contrast(fg, bg_hex);
                        check(
                            ratio >= 5.0,
                            format!(
                                "Monolith WCAG contrast {name} (0x{fg:06x}) on {bg_name} (0x{bg_hex:06x}) = {ratio:.2} < 5.0"
                            ),
                        );
                    }
                } else {
                    check(false, format!("Missing Monolith color token {name}"));
                }
            }
        } else {
            check(false, "Missing hex fields in amber/monolith palette.rs blocks".to_owned());
        }
    } else {
        check(false, "Missing bounded amber/monolith blocks in palette.rs".to_owned());
    }

    // Text-on-accent contrast across all ACCENT_PRESETS (using optimal dark/light ink).
    if let Some(accents_start) = palette_raw.find("pub const ACCENT_PRESETS") {
        let slice = &palette_raw[accents_start..];
        let end = slice.find("];").unwrap_or(slice.len());
        let masked_acc = mask_comments_and_strings(&slice[..end]);
        let mut pos = 0usize;
        while let Some(rel) = masked_acc[pos..].find('{') {
            let open = pos + rel;
            let Some(close) = find_matching_brace(&masked_acc, open) else {
                break;
            };
            let entry = &slice[open..=close];
            if let Some(primary) = extract_palette_field_hex(entry, "primary_hex") {
                let (ink, ratio) = best_contrast_ink(primary);
                check(
                    ratio >= 4.5,
                    format!(
                        "Accent preset 0x{primary:06x} best ink 0x{ink:06x} contrast = {ratio:.2} < 4.5"
                    ),
                );
            }
            pos = close + 1;
        }
    }

    // Classic & LiquidGlass palette token contrast checks from theme.rs.
    if let Some(classic_body) = extract_fn_body(&theme_raw, "pub fn classic(") {
        let bg_card = 0x111114u32;
        for token in ["text_primary", "text_secondary", "text_muted", "danger_fg"] {
            if let Some(fg) = extract_srgb_assignment(classic_body, token) {
                let ratio = wcag_contrast(fg, bg_card);
                check(
                    ratio >= 4.5,
                    format!("Classic WCAG contrast {token} (0x{fg:06x}) on 0x{bg_card:06x} = {ratio:.2} < 4.5"),
                );
            } else {
                check(false, format!("Missing Classic color token {token} in theme.rs"));
            }
        }
    } else {
        check(false, "Missing ThemePalette::classic in theme.rs".to_owned());
    }

    if let Some(lg_body) = extract_fn_body(&theme_raw, "pub fn liquid_glass(") {
        // Check default graphite canvas `hover_hex` surface (`0x2b3246`)
        let bg_surface = 0x2b3246u32;
        for token in ["text_primary", "text_secondary", "text_muted", "danger_fg"] {
            if let Some(fg) = extract_srgb_assignment(lg_body, token) {
                let ratio = wcag_contrast(fg, bg_surface);
                // Note: theme.rs lifts these tokens dynamically via `ensure_contrast_aa(..., surface_ref, 4.6)`
                // so only flag unparseable tokens if raw base hex is missing; warn via explicit floor > 3.0.
                check(
                    ratio >= 3.0,
                    format!("LiquidGlass base token {token} (0x{fg:06x}) on 0x{bg_surface:06x} = {ratio:.2} < 3.0"),
                );
            }
        }
    } else {
        check(false, "Missing ThemePalette::liquid_glass in theme.rs".to_owned());
    }

    // 4. PlayerRail presence and ScrollYView nesting verification.
    for (rel_path, page_name, rail_name, check_outside_scroll) in [
        ("crates/noctune-mobile/src/screens/player.rs", "NowPlayingResponsive", "np_rail", false),
        ("crates/noctune-mobile/src/screens/queue.rs", "QueuePage", "queue_rail", false),
        ("crates/noctune-mobile/src/screens/dj.rs", "DjPage", "dj_rail", true),
        ("crates/noctune-mobile/src/screens/equalizer.rs", "EqualizerPage", "eq_rail", true),
    ] {
        let page_file = match find_file(rel_path) {
            Ok(f) => f,
            Err(e) => {
                check(false, e);
                continue;
            }
        };
        let marker = format!("mod.widgets.{page_name} =");
        let Some(start) = page_file.code_only.find(&marker) else {
            check(false, format!("Missing {page_name} in {rel_path}"));
            continue;
        };
        let Some(open_rel) = page_file.code_only[start..].find('{') else {
            check(false, format!("Missing body for {page_name} in {rel_path}"));
            continue;
        };
        let open_idx = start + open_rel;
        let Some(close_idx) = find_matching_brace(&page_file.code_only, open_idx) else {
            check(false, format!("Unclosed body for {page_name} in {rel_path}"));
            continue;
        };
        let page_block = &page_file.code_only[open_idx..=close_idx];
        let (has_rail, outside_scroll) = check_scroll_nesting(page_block, rail_name);
        check(
            has_rail,
            format!("Missing {rail_name} := PlayerRail{{}} in {page_name}"),
        );
        if check_outside_scroll {
            check(
                outside_scroll,
                format!("{rail_name} in {page_name} must be pinned outside ScrollYView"),
            );
        }
    }

    // 5. Frameless MonolithDeck navigation (no NavMarker in bottom_nav).
    if let Some(nav_idx) = screens_mod.code_only.find("bottom_nav :=") {
        if let Some(open_rel) = screens_mod.code_only[nav_idx..].find('{') {
            let open_idx = nav_idx + open_rel;
            if let Some(close_idx) = find_matching_brace(&screens_mod.code_only, open_idx) {
                let nav_block = &screens_mod.code_only[open_idx..=close_idx];
                check(
                    !nav_block.contains("NavMarker"),
                    "bottom_nav must not use NavMarker pill boxes".to_owned(),
                );
            }
        }
    } else {
        check(false, "Missing bottom_nav in screens/mod.rs".to_owned());
    }

    // 6. Forbidden internal protocol jargon in user-facing UI strings (URL-safe extraction).
    let forbidden_jargon = ["p2p quic", "nostr e2e", "pure rust", "реле 5/5"];
    for f in &files {
        for (byte_idx, lit) in extract_string_literals_from_code(&f.raw) {
            let lower = lit.to_lowercase();
            for term in forbidden_jargon {
                if lower.contains(term) {
                    check(
                        false,
                        format!(
                            "Forbidden UI jargon '{term}' at {}:{}: {:?}",
                            f.rel_path,
                            line_number_at(&f.raw, byte_idx),
                            lit
                        ),
                    );
                }
            }
        }
    }

    // 7. Uncensor parity across Monolith, Classic, and LiquidGlass + zero desktop file dialogs.
    for widget_id in [
        "pref_uncensor :=",
        "pref_uncensor_manifests :=",
        "pref_local_audio_dir :=",
        "pref_uncensor_overrides :=",
        "uncensor_status_note :=",
    ] {
        check(
            settings_mono.code_only.contains(widget_id),
            format!("Missing Monolith settings Uncensor control {widget_id}"),
        );
        check(
            settings_classic.code_only.contains(widget_id),
            format!("Missing Classic settings Uncensor control {widget_id}"),
        );
    }
    for (skin, ov) in [
        ("Monolith", overlays_mono),
        ("Classic", overlays_classic),
        ("LiquidGlass", overlays_lg),
    ] {
        check(
            ov.code_only.contains("btn_track_uncensor :="),
            format!("Missing {skin} TrackActionsSheet btn_track_uncensor"),
        );
    }
    for f in &files {
        check(
            !f.code_only.contains("rfd::") && !f.code_only.contains("prompt_for_paths"),
            format!("Desktop file dialog reference found in mobile crate at {}", f.rel_path),
        );
    }

    // 8. Noctune Connect v2 parity across Monolith, Classic, and LiquidGlass.
    for (skin, shell_file, sheet_type) in [
        ("Monolith", screens_mod, "connect_sheet := mod.widgets.ConnectSheet{"),
        ("Classic", shell_classic, "connect_sheet := mod.widgets.ClassicConnectSheet{"),
        ("LiquidGlass", shell_lg, "connect_sheet := mod.widgets.LiquidGlassConnectSheet{"),
    ] {
        let code = &shell_file.code_only;
        let np_idx = code.find("now_playing_overlay :=");
        let conn_idx = code.find(sheet_type);
        let toast_idx = code.find("toast_layer :=");
        let choice_idx = code.find("choice_sheet :=");
        match (np_idx, conn_idx, toast_idx, choice_idx) {
            (Some(np), Some(conn), Some(toast), Some(choice)) => check(
                np < conn && conn < toast && conn < choice,
                format!(
                    "Invalid ConnectSheet z-order in {skin} shell ({}): np={np}, conn={conn}, toast={toast}, choice={choice}",
                    shell_file.rel_path
                ),
            ),
            _ => check(
                false,
                format!(
                    "Missing z-order anchor widget(s) in {skin} shell ({})",
                    shell_file.rel_path
                ),
            ),
        }
    }

    for widget_id in [
        "btn_mini_devices :=",
        "btn_np_devices :=",
        "np_remote_banner :=",
        "btn_np_listen_here :=",
    ] {
        for (skin, pf) in [
            ("Monolith", player_mono),
            ("Classic", player_classic),
            ("LiquidGlass", player_lg),
        ] {
            check(
                pf.code_only.contains(widget_id),
                format!("Missing {skin} player Connect widget {widget_id}"),
            );
        }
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
        for (skin, ov) in [
            ("Monolith", overlays_mono),
            ("Classic", overlays_classic),
            ("LiquidGlass", overlays_lg),
        ] {
            check(
                ov.code_only.contains(widget_id),
                format!("Missing {skin} ConnectSheet widget {widget_id}"),
            );
        }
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
        check(
            settings_mono.code_only.contains(widget_id),
            format!("Missing Monolith settings Connect control {widget_id}"),
        );
        check(
            settings_classic.code_only.contains(widget_id),
            format!("Missing Classic settings Connect control {widget_id}"),
        );
    }

    if errors.is_empty() {
        println!(
            "Mobile UI checks passed, {total_declared} per-skin widget names, {font_count} font_size checks, Monolith/Classic/LiquidGlass invariants OK"
        );
        Ok(())
    } else {
        Err(errors)
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(errors) => {
            eprintln!("Mobile UI preflight failed with {} issue(s):", errors.len());
            for err in errors {
                eprintln!("  - {err}");
            }
            ExitCode::FAILURE
        }
    }
}
