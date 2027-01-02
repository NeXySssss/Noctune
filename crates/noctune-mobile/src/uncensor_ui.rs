//! Mobile UI helpers for the «Оригинальные и Explicit версии» (Uncensor) module:
//! badge labels, status projection, ChoiceSheet builders for manifests, track catalog versions,
//! and platform-aware local audio folder scanning/binding (Android & iOS, zero desktop dialogs).

use crate::state::{fmt_time, plural_ru, ChoiceEntry, ChoiceValue};
use noctune_api::Track;
use noctune_cache::settings::default_local_audio_dir;
use noctune_core::uncensor::{
    LocalAudioFile, UncensorCandidate, UncensorCandidateKind, KNOWN_UNCENSOR_MANIFESTS,
};
use noctune_core::PlayerUiState;
use std::path::Path;

/// Effective replacement status for an individual track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrackUncensorStatus {
    /// Normal catalog playback with no active replacement or pin.
    None,
    /// Bound to a local audio file on device storage.
    LocalFile(String),
    /// Bound to a specific Yandex catalog track ID chosen by the user.
    ManualCatalog {
        replacement_id: String,
        is_explicit: bool,
    },
    /// User explicitly pinned this track to its original Yandex version (suppresses auto-uncensor).
    PinnedOriginal,
    /// Currently playing with an active runtime uncensor badge (`EXPLICIT`, `ORIGINAL`, `UNCENSOR`, `LOCAL`).
    ActiveBadge(String),
    /// Track ID is covered by an active loaded replacement manifest.
    ManifestAvailable,
}

impl TrackUncensorStatus {
    pub fn is_replaced(&self) -> bool {
        matches!(
            self,
            Self::LocalFile(_)
                | Self::ManualCatalog { .. }
                | Self::ActiveBadge(_)
                | Self::ManifestAvailable
        )
    }

    pub fn can_revert(&self) -> bool {
        !matches!(self, Self::None)
    }

    /// Short uppercase badge for Monolith `TrackActionsSheet` meta column.
    pub fn short_meta(&self) -> &'static str {
        match self {
            Self::None => "",
            Self::LocalFile(_) => "LOCAL",
            Self::ManualCatalog { is_explicit: true, .. } => "EXPLICIT",
            Self::ManualCatalog { is_explicit: false, .. } => "ОРИГИНАЛ",
            Self::PinnedOriginal => "ИСХОДНЫЙ",
            Self::ActiveBadge(b) => uncensor_short_badge(b),
            Self::ManifestAvailable => "БАЗА",
        }
    }

    /// Subtle subtitle tag shown in track lists (Search / Library / Queue).
    pub fn list_tag(&self) -> Option<&'static str> {
        match self {
            Self::None | Self::PinnedOriginal => None,
            Self::LocalFile(_) => Some("Локальный"),
            Self::ManualCatalog { is_explicit: true, .. } => Some("Explicit"),
            Self::ManualCatalog { is_explicit: false, .. } => Some("Оригинал"),
            Self::ActiveBadge(b) => Some(uncensor_list_tag(b)),
            Self::ManifestAvailable => Some("Без цензуры"),
        }
    }
}

/// Summary projected into both Monolith and Classic Settings screens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UncensorSettingsSummary {
    pub enabled: bool,
    pub manifests_value: String,
    pub local_dir_value: String,
    pub overrides_value: String,
    pub status_note: String,
}

pub fn uncensor_short_badge(raw: &str) -> &'static str {
    let up = raw.trim().to_ascii_uppercase();
    match up.as_str() {
        "LOCAL" => "LOCAL",
        "EXPLICIT" => "EXPLICIT",
        "ORIGINAL" => "ОРИГИНАЛ",
        "UNCENSOR" => "БЕЗ ЦЕНЗУРЫ",
        "YT UNCUT" | "YT_UNCUT" | "ЯМ · UNCUT" => "ЯМ · UNCUT",
        "YT FALLBACK" | "YT_FALLBACK" | "ЯМ → YT" => "ЯМ → YT",
        "YT" | "YTMUSIC" | "YOUTUBE" | "ТОЛЬКО YT" => "ТОЛЬКО YT",
        "FLAC" | "YM FLAC" => "FLAC",
        _ => "ОРИГИНАЛ",
    }
}

/// Compact badge suffix for narrow NowPlaying quality pills (`320px–360px` screens)
/// so `np_eq` and `btn_np_more` are never pushed out of the top bar.
pub fn uncensor_compact_pill_tag(raw: &str) -> &'static str {
    let up = raw.trim().to_ascii_uppercase();
    match up.as_str() {
        "LOCAL" => "LOCAL",
        "EXPLICIT" => "E",
        "ORIGINAL" => "ОРИГ",
        "UNCENSOR" => "Б/Ц",
        "YT UNCUT" | "YT_UNCUT" | "ЯМ · UNCUT" => "ЯМ · UNCUT",
        "YT FALLBACK" | "YT_FALLBACK" | "ЯМ → YT" => "ЯМ → YT",
        "YT" | "YTMUSIC" | "YOUTUBE" | "ТОЛЬКО YT" => "ТОЛЬКО YT",
        "FLAC" | "YM FLAC" => "FLAC",
        _ => "ОРИГ",
    }
}

pub fn uncensor_source_badge(raw: &str) -> &'static str {
    let up = raw.trim().to_ascii_uppercase();
    match up.as_str() {
        "LOCAL" => "ЛОКАЛЬНЫЙ ФАЙЛ",
        "EXPLICIT" => "EXPLICIT",
        "ORIGINAL" => "ОРИГИНАЛ",
        "UNCENSOR" => "БЕЗ ЦЕНЗУРЫ",
        "YT UNCUT" | "YT_UNCUT" | "ЯМ · UNCUT" => "ЯМ · UNCUT",
        "YT FALLBACK" | "YT_FALLBACK" | "ЯМ → YT" => "ЯМ → YT",
        "YT" | "YTMUSIC" | "YOUTUBE" | "ТОЛЬКО YT" => "ТОЛЬКО YT",
        "FLAC" | "YM FLAC" => "YM FLAC",
        _ => "ОРИГИНАЛ",
    }
}

pub fn uncensor_list_tag(raw: &str) -> &'static str {
    let up = raw.trim().to_ascii_uppercase();
    match up.as_str() {
        "LOCAL" => "Локальный",
        "EXPLICIT" => "Explicit",
        "ORIGINAL" => "Оригинал",
        "UNCENSOR" => "Без цензуры",
        "YT UNCUT" | "YT_UNCUT" | "ЯМ · UNCUT" => "ЯМ · Uncut",
        "YT FALLBACK" | "YT_FALLBACK" | "ЯМ → YT" => "ЯМ → YT",
        "YT" | "YTMUSIC" | "YOUTUBE" | "ТОЛЬКО YT" => "Только YT",
        "FLAC" | "YM FLAC" => "YM FLAC",
        _ => "Оригинал",
    }
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}

pub fn format_short_dir_label(path: &Path) -> String {
    let default_dir = default_local_audio_dir();
    if path == default_dir {
        return "local_audio".to_owned();
    }
    path.file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, 18))
        .unwrap_or_else(|| truncate_chars(&path.display().to_string(), 18))
}

pub fn track_uncensor_status(st: &PlayerUiState, track: &Track) -> TrackUncensorStatus {
    let m = &st.settings.modules;
    if let Some(path) = m.local_audio_overrides.get(&track.id) {
        return TrackUncensorStatus::LocalFile(path.clone());
    }
    if let Some(target_id) = m.uncensor_track_overrides.get(&track.id) {
        if target_id == &track.id {
            return TrackUncensorStatus::PinnedOriginal;
        }
        let is_explicit = m
            .uncensor_track_override_labels
            .get(&track.id)
            .is_some_and(|lbl| {
                lbl.to_ascii_lowercase().contains("explicit") || lbl.contains("[E]")
            });
        return TrackUncensorStatus::ManualCatalog {
            replacement_id: target_id.clone(),
            is_explicit,
        };
    }
    if st
        .current_track
        .as_ref()
        .is_some_and(|cur| cur.id == track.id)
        && let Some(ref badge) = st.current_track_uncensor_badge
        && !badge.trim().is_empty()
    {
        return TrackUncensorStatus::ActiveBadge(badge.clone());
    }
    if m.prefer_original_tracks && st.uncensor_manifest_ids.contains(&track.id) {
        return TrackUncensorStatus::ManifestAvailable;
    }
    TrackUncensorStatus::None
}

pub fn track_list_subtitle(st: &PlayerUiState, track: &Track) -> String {
    let artists = track.artist_names();
    match track_uncensor_status(st, track).list_tag() {
        Some(tag) if !artists.is_empty() => format!("{artists} · {tag}"),
        Some(tag) => tag.to_owned(),
        None => artists,
    }
}

fn format_manifest_catalog_counts(tracks: usize, albums: usize, lyrics: usize) -> String {
    let mut parts = Vec::new();
    if tracks > 0 {
        parts.push(plural_ru(tracks, "трек", "трека", "треков"));
    }
    if albums > 0 {
        parts.push(plural_ru(albums, "альбом", "альбома", "альбомов"));
    }
    if lyrics > 0 {
        parts.push(plural_ru(lyrics, "текст", "текста", "текстов"));
    }
    parts.join(" · ")
}

pub fn settings_uncensor_summary(
    st: &PlayerUiState,
    cache_len: usize,
) -> UncensorSettingsSummary {
    let m = &st.settings.modules;
    let enabled = m.prefer_original_tracks;
    let urls = m.effective_uncensor_manifest_urls();
    let man_n = urls.len();
    let man_tracks = st.uncensor_manifest_count;
    let man_albums = st.uncensor_manifest_albums_count;
    let man_lyrics = st.uncensor_manifest_lyrics_count;
    let local_n = m.local_audio_overrides.len();
    let cat_n = m.uncensor_track_overrides.len();
    let manual_total = m.manual_uncensor_override_count();

    let manifests_value = if man_n == 0 {
        if enabled { "Нет" } else { "Выкл" }.to_owned()
    } else if enabled && man_tracks > 0 {
        format!("{man_n} · {man_tracks}")
    } else {
        plural_ru(man_n, "база", "базы", "баз")
    };

    let local_dir_value = format_short_dir_label(&m.effective_local_audio_dir());

    let overrides_value = if manual_total > 0 {
        plural_ru(manual_total, "замена", "замены", "замен")
    } else if enabled && cache_len > 0 {
        format!("кэш: {cache_len}")
    } else {
        "Нет".to_owned()
    };

    let mut parts = Vec::new();
    if enabled {
        parts.push("Автопоиск оригиналов включён".to_owned());
        if man_n > 0 {
            let counts = format_manifest_catalog_counts(man_tracks, man_albums, man_lyrics);
            if !counts.is_empty() {
                parts.push(format!("Баз: {man_n} ({counts})"));
            } else {
                parts.push(format!("Баз: {man_n}"));
            }
        }
        if cache_len > 0 {
            parts.push(format!("В кэше: {cache_len}"));
        }
    } else {
        parts.push("Выключено (кэш и базы в памяти очищены)".to_owned());
    }
    if manual_total > 0 {
        parts.push(format!(
            "Ручных замен: {manual_total} (файлы: {local_n}, каталог: {cat_n})"
        ));
    }
    if let Some(ref badge) = st.current_track_uncensor_badge
        && !badge.trim().is_empty()
    {
        parts.push(format!("Сейчас: {}", uncensor_source_badge(badge)));
    }
    let status_note = parts.join(" · ");

    UncensorSettingsSummary {
        enabled,
        manifests_value,
        local_dir_value,
        overrides_value,
        status_note,
    }
}

pub fn build_manifest_choices(st: &PlayerUiState) -> (String, String, Vec<ChoiceEntry>) {
    let m = &st.settings.modules;
    let active_urls = m.effective_uncensor_manifest_urls();
    let mut options = Vec::new();

    let enabled = m.prefer_original_tracks;
    for preset in KNOWN_UNCENSOR_MANIFESTS {
        let is_on = active_urls.iter().any(|u| u == preset.url);
        let status = st
            .uncensor_manifest_statuses
            .iter()
            .find(|(u, _, _)| u == preset.url);
        let label = if is_on {
            if !enabled {
                format!("{} · пауза (автоподбор выкл)", preset.name)
            } else {
                match status {
                    Some((_, _, Some(_))) => {
                        format!("{} · ошибка (нажмите, чтобы убрать)", preset.name)
                    }
                    Some((_, cnt, None)) if *cnt > 0 => format!("{} · {} тр.", preset.name, cnt),
                    _ => format!("{} · подключена", preset.name),
                }
            }
        } else {
            format!("+ {} ({})", preset.name, preset.hint)
        };
        options.push(ChoiceEntry::new(
            ChoiceValue::UncensorToggleManifest(preset.url.to_owned()),
            label,
            is_on,
        ));
    }

    for url in &active_urls {
        if KNOWN_UNCENSOR_MANIFESTS.iter().any(|p| p.url == url) {
            continue;
        }
        let status = st
            .uncensor_manifest_statuses
            .iter()
            .find(|(u, _, _)| u == url);
        let short = truncate_chars(url, 32);
        let label = if !enabled {
            format!("Своя: {short} · пауза")
        } else {
            match status {
                Some((_, _, Some(_))) => format!("Своя: {short} · ошибка"),
                Some((_, cnt, None)) if *cnt > 0 => format!("Своя: {short} · {cnt} тр."),
                _ => format!("Своя: {short}"),
            }
        };
        options.push(ChoiceEntry::new(
            ChoiceValue::UncensorToggleManifest(url.clone()),
            label,
            true,
        ));
    }

    options.push(ChoiceEntry::new(
        ChoiceValue::UncensorPasteManifest,
        "Добавить ссылку или путь .json из буфера",
        false,
    ));

    if !active_urls.is_empty() {
        options.push(ChoiceEntry::new(
            ChoiceValue::UncensorReloadManifests,
            "Обновить подключённые базы",
            false,
        ));
        options.push(ChoiceEntry::new(
            ChoiceValue::UncensorClearManifests,
            "Отключить все базы подмен",
            false,
        ));
    }

    let hint = if active_urls.is_empty() {
        "Внешние базы поддерживаются сторонними людьми, не Noctune. Аудиофайлы не проверяются — подключайте на свой риск.".to_owned()
    } else if !enabled {
        format!(
            "Сохранено баз: {}. Автоподбор выключен (базы выгружены из памяти) — включите модуль или нажмите «Обновить».",
            active_urls.len()
        )
    } else {
        let mut extras = Vec::new();
        if st.uncensor_manifest_albums_count > 0 {
            extras.push(plural_ru(
                st.uncensor_manifest_albums_count,
                "альбом",
                "альбома",
                "альбомов",
            ));
        }
        if st.uncensor_manifest_lyrics_count > 0 {
            extras.push(plural_ru(
                st.uncensor_manifest_lyrics_count,
                "текст",
                "текста",
                "текстов",
            ));
        }
        if extras.is_empty() {
            format!(
                "Подключено баз: {} · уникальных треков: {}. Нажмите на активную базу, чтобы отключить её.",
                active_urls.len(),
                st.uncensor_manifest_count
            )
        } else {
            format!(
                "Подключено баз: {} · уникальных треков: {} · {}. Нажмите на активную базу, чтобы отключить её.",
                active_urls.len(),
                st.uncensor_manifest_count,
                extras.join(" · ")
            )
        }
    };

    ("Базы подмен (Uncensor)".to_owned(), hint, options)
}

pub fn build_manifest_confirm_choices(
    name: &str,
    url: String,
) -> (String, String, Vec<ChoiceEntry>) {
    (
        format!("Подключить «{}»?", truncate_chars(name, 28)),
        "Внешняя база поддерживается не Noctune. Аудио по ссылкам не проверяется (возможны перезаливы или ошибки зеркал). Подключайте на свой риск.".to_owned(),
        vec![ChoiceEntry::new(
            ChoiceValue::UncensorConfirmManifest(url),
            "Понял, подключить базу",
            false,
        )],
    )
}

pub fn platform_local_dir_presets(current_dir: &Path) -> Vec<(String, String, bool)> {
    let default_dir = default_local_audio_dir();
    let mut presets = vec![(
        "Папка Noctune (local_audio)".to_owned(),
        String::new(),
        current_dir == default_dir,
    )];

    for (label, path) in noctune_cache::settings::platform_local_audio_dirs() {
        let raw = path.display().to_string();
        presets.push((label, raw, current_dir == path));
    }

    presets
}

pub fn build_local_dir_choices(st: &PlayerUiState) -> (String, String, Vec<ChoiceEntry>) {
    let active_dir = st.settings.modules.effective_local_audio_dir();
    let active_str = active_dir.display().to_string();
    let presets = platform_local_dir_presets(&active_dir);
    let matched_preset = presets.iter().any(|(_, _, is_cur)| *is_cur);
    let mut options: Vec<ChoiceEntry> = Vec::new();
    if !matched_preset {
        options.push(ChoiceEntry::new(
            ChoiceValue::SetLocalAudioDir(active_str.clone()),
            format!("Своя папка: {}", format_short_dir_label(&active_dir)),
            true,
        ));
    }
    options.extend(presets.into_iter().map(|(label, raw, is_cur)| {
        ChoiceEntry::new(ChoiceValue::SetLocalAudioDir(raw), label, is_cur)
    }));

    options.push(ChoiceEntry::new(
        ChoiceValue::ScanLocalAudioDir,
        "Проверить папку (найти аудиофайлы)",
        false,
    ));
    options.push(ChoiceEntry::new(
        ChoiceValue::CopyLocalAudioDir(active_str.clone()),
        "Скопировать путь папки",
        false,
    ));
    options.push(ChoiceEntry::new(
        ChoiceValue::PasteLocalAudioDir,
        "Вставить путь папки из буфера",
        false,
    ));
    #[cfg(target_os = "android")]
    options.push(ChoiceEntry::new(
        ChoiceValue::RequestAudioStoragePermission,
        "Разрешить доступ к аудиофайлам (Android)",
        false,
    ));

    let hint = format!(
        "Папка: {active_str}. Форматы: .flac, .mp3, .m4a, .ogg, .wav, .mp4, .mka."
    );
    ("Папка локальных файлов".to_owned(), hint, options)
}

fn track_display_for_id(st: &PlayerUiState, tid: &str) -> String {
    if let Some(saved) = st.settings.modules.uncensor_track_override_labels.get(tid)
        && !saved.trim().is_empty()
    {
        return truncate_chars(saved, 40);
    }
    if let Some(c) = st.current_track.as_ref().filter(|t| t.id == tid) {
        return truncate_chars(&format!("{} — {}", c.artist_names(), c.display_title()), 40);
    }
    for list in [&st.queue, &st.liked_tracks, &st.history_tracks] {
        if let Some(t) = list.iter().find(|t| t.id == tid) {
            return truncate_chars(&format!("{} — {}", t.artist_names(), t.display_title()), 40);
        }
    }
    if let Some((t, _)) = st.offline_tracks.iter().find(|(t, _)| t.id == tid) {
        return truncate_chars(&format!("{} — {}", t.artist_names(), t.display_title()), 40);
    }
    format!("Трек #{tid}")
}

pub fn build_overrides_choices(
    st: &PlayerUiState,
    cache_len: usize,
) -> (String, String, Vec<ChoiceEntry>) {
    let m = &st.settings.modules;
    let mut options = Vec::new();

    if let Some(ref cur) = st.current_track {
        options.push(ChoiceEntry::new(
            ChoiceValue::UncensorSearchTrack(cur.clone()),
            format!(
                "Найти оригинал: {}",
                truncate_chars(&cur.display_title(), 26)
            ),
            false,
        ));
        options.push(ChoiceEntry::new(
            ChoiceValue::UncensorPickLocalForTrack(cur.clone()),
            "Привязать локальный файл к текущему",
            false,
        ));
    }

    let mut local_items: Vec<(&String, &String)> = m.local_audio_overrides.iter().collect();
    local_items.sort_by(|a, b| a.0.cmp(b.0));
    for (tid, path) in local_items {
        let fname = Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(path);
        let label = if let Some(rep_id) = m.uncensor_track_overrides.get(tid) {
            let cat_action = if rep_id == tid {
                "и закрепление"
            } else {
                "и версию"
            };
            format!(
                "Убрать файл {cat_action}: {} ({})",
                track_display_for_id(st, tid),
                truncate_chars(fname, 20)
            )
        } else {
            format!(
                "Убрать файл: {} ({})",
                track_display_for_id(st, tid),
                truncate_chars(fname, 20)
            )
        };
        options.push(ChoiceEntry::new(
            ChoiceValue::UncensorRevertTrack {
                track_id: tid.clone(),
                pin_original: false,
            },
            label,
            false,
        ));
    }

    let mut cat_items: Vec<(&String, &String)> = m
        .uncensor_track_overrides
        .iter()
        .filter(|(tid, _)| !m.local_audio_overrides.contains_key(*tid))
        .collect();
    cat_items.sort_by(|a, b| a.0.cmp(b.0));
    for (tid, rep_id) in cat_items {
        let prefix = if rep_id == tid {
            "Снять закрепление:"
        } else {
            "Сбросить версию:"
        };
        let label = format!("{prefix} {}", track_display_for_id(st, tid));
        options.push(ChoiceEntry::new(
            ChoiceValue::UncensorRevertTrack {
                track_id: tid.clone(),
                pin_original: false,
            },
            label,
            false,
        ));
    }

    options.push(ChoiceEntry::new(
        ChoiceValue::UncensorClearCache,
        if cache_len > 0 {
            format!("Очистить кэш автоподбора ({cache_len})")
        } else {
            "Очистить кэш автоподбора".to_owned()
        },
        false,
    ));

    if m.manual_uncensor_override_count() > 0 {
        options.push(ChoiceEntry::new(
            ChoiceValue::UncensorClearAllOverrides,
            "Сбросить все ручные подмены",
            false,
        ));
    }

    let hint = format!(
        "Локальных файлов: {} · Версий из каталога: {} · В базах: {} · Кэш поиска: {}",
        m.local_audio_overrides.len(),
        m.uncensor_track_overrides.len(),
        st.uncensor_manifest_count,
        cache_len
    );
    ("Замены треков".to_owned(), hint, options)
}

pub fn format_candidate_choice_label(cand: &UncensorCandidate) -> String {
    let t = &cand.track;
    let prefix = if t.is_explicit() { "[E] " } else { "" };
    let tag = match cand.kind {
        UncensorCandidateKind::SubstitutedOriginal => " · Оригинал",
        UncensorCandidateKind::ExplicitTwin => " · Explicit",
        UncensorCandidateKind::CatalogAlternative => "",
    };
    format!(
        "{prefix}{} · {}{tag}",
        truncate_chars(&t.display_title(), 28),
        fmt_time(t.duration_secs())
    )
}

pub fn format_local_file_choice_label(file: &LocalAudioFile) -> String {
    let mb = file.size_bytes as f64 / 1_048_576.0;
    let prefix = if file.score >= 70 { "★ " } else { "" };
    format!(
        "{prefix}{} · {} · {:.1} МБ",
        truncate_chars(&file.file_name, 26),
        file.codec,
        mb
    )
}

pub fn build_track_versions_choices(
    st: &PlayerUiState,
    track: &Track,
    candidates: Result<Vec<UncensorCandidate>, String>,
) -> (String, String, Vec<ChoiceEntry>) {
    let status = track_uncensor_status(st, track);
    let m = &st.settings.modules;
    let active_manual_id = m.uncensor_track_overrides.get(&track.id).map(String::as_str);
    let mut options = Vec::new();

    if status.can_revert() {
        match &status {
            TrackUncensorStatus::PinnedOriginal => {
                options.push(ChoiceEntry::new(
                    ChoiceValue::UncensorRevertTrack {
                        track_id: track.id.clone(),
                        pin_original: false,
                    },
                    "Снять закрепление исходной версии",
                    false,
                ));
            }
            TrackUncensorStatus::LocalFile(_) => {
                options.push(ChoiceEntry::new(
                    ChoiceValue::UncensorRevertTrack {
                        track_id: track.id.clone(),
                        pin_original: m.prefer_original_tracks,
                    },
                    if m.prefer_original_tracks {
                        "Убрать файл и закрепить исходную"
                    } else {
                        "Убрать локальный файл (вернуть исходную)"
                    },
                    false,
                ));
                if m.prefer_original_tracks {
                    options.push(ChoiceEntry::new(
                        ChoiceValue::UncensorRevertTrack {
                            track_id: track.id.clone(),
                            pin_original: false,
                        },
                        "Убрать файл (оставить автоподбор)",
                        false,
                    ));
                }
            }
            TrackUncensorStatus::ManualCatalog { .. } => {
                options.push(ChoiceEntry::new(
                    ChoiceValue::UncensorRevertTrack {
                        track_id: track.id.clone(),
                        pin_original: m.prefer_original_tracks,
                    },
                    "Вернуть исходную версию",
                    false,
                ));
                if m.prefer_original_tracks {
                    options.push(ChoiceEntry::new(
                        ChoiceValue::UncensorRevertTrack {
                            track_id: track.id.clone(),
                            pin_original: false,
                        },
                        "Сбросить выбор (включить автоподбор)",
                        false,
                    ));
                }
            }
            TrackUncensorStatus::ActiveBadge(_) | TrackUncensorStatus::ManifestAvailable => {
                options.push(ChoiceEntry::new(
                    ChoiceValue::UncensorRevertTrack {
                        track_id: track.id.clone(),
                        pin_original: true,
                    },
                    "Вернуть исходную версию",
                    false,
                ));
            }
            TrackUncensorStatus::None => {}
        }
    }

    let search_note = match candidates {
        Ok(list) if !list.is_empty() => {
            let count = list.len();
            for cand in list {
                let is_cur = active_manual_id == Some(cand.track.id.as_str());
                let label = format_candidate_choice_label(&cand);
                let save_label = format!(
                    "{}{}",
                    if cand.track.is_explicit() { "[E] " } else { "" },
                    cand.track.display_title()
                );
                options.push(ChoiceEntry::new(
                    ChoiceValue::UncensorApplyCatalog {
                        track_id: track.id.clone(),
                        replacement_id: cand.track.id,
                        label: save_label,
                    },
                    label,
                    is_cur,
                ));
            }
            format!(
                "Найдено вариантов в каталоге: {count}."
            )
        }
        Ok(_) => "В каталоге Яндекса других версий не найдено — можно привязать локальный аудиофайл.".to_owned(),
        Err(err) => format!("Поиск в каталоге недоступен ({err}). Можно привязать локальный файл."),
    };

    options.push(ChoiceEntry::new(
        ChoiceValue::UncensorPickLocalForTrack(track.clone()),
        "Выбрать локальный аудиофайл…",
        false,
    ));
    options.push(ChoiceEntry::new(
        ChoiceValue::UncensorPasteLocalForTrack(track.clone()),
        "Вставить путь к аудиофайлу из буфера",
        false,
    ));

    let status_prefix = match &status {
        TrackUncensorStatus::LocalFile(p) => {
            let fname = Path::new(p)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(p);
            format!("Сейчас локальный файл: {}. ", truncate_chars(fname, 28))
        }
        TrackUncensorStatus::ManualCatalog { .. } => "Сейчас выбрана ручная версия каталога. ".to_owned(),
        TrackUncensorStatus::PinnedOriginal => "Закреплена исходная версия. ".to_owned(),
        TrackUncensorStatus::ActiveBadge(b) => {
            format!("Сейчас играет: {}. ", uncensor_source_badge(b))
        }
        TrackUncensorStatus::ManifestAvailable => "Есть подмена в подключённой базе. ".to_owned(),
        TrackUncensorStatus::None => String::new(),
    };

    (
        format!("Версии: {}", truncate_chars(&track.display_title(), 26)),
        format!("{status_prefix}{search_note}"),
        options,
    )
}

pub fn build_local_files_choices(
    st: &PlayerUiState,
    track: &Track,
    dir: &Path,
    files: Vec<LocalAudioFile>,
    scan_error: Option<String>,
) -> (String, String, Vec<ChoiceEntry>) {
    let active_path = st
        .settings
        .modules
        .local_audio_overrides
        .get(&track.id)
        .map(String::as_str);
    let mut options = Vec::new();

    if active_path.is_some() {
        options.push(ChoiceEntry::new(
            ChoiceValue::UncensorRevertTrack {
                track_id: track.id.clone(),
                pin_original: false,
            },
            "Убрать локальную подмену",
            false,
        ));
    }

    const MAX_LOCAL_FILE_CHOICES: usize = 40;
    let found_count = files.len();
    let active_idx = active_path.and_then(|ap| {
        files
            .iter()
            .position(|f| f.path.display().to_string() == ap)
    });
    let mut selected: Vec<LocalAudioFile> =
        Vec::with_capacity(found_count.min(MAX_LOCAL_FILE_CHOICES));
    let take_prefix = if active_idx.is_some_and(|i| i >= MAX_LOCAL_FILE_CHOICES) {
        MAX_LOCAL_FILE_CHOICES - 1
    } else {
        MAX_LOCAL_FILE_CHOICES
    };
    for (idx, file) in files.into_iter().enumerate() {
        if idx < take_prefix || active_idx == Some(idx) {
            selected.push(file);
        }
        if selected.len() >= MAX_LOCAL_FILE_CHOICES {
            break;
        }
    }
    for file in selected {
        let path_str = file.path.display().to_string();
        let is_cur = active_path == Some(path_str.as_str());
        options.push(ChoiceEntry::new(
            ChoiceValue::UncensorBindLocalFile {
                track_id: track.id.clone(),
                path: path_str,
            },
            format_local_file_choice_label(&file),
            is_cur,
        ));
    }

    #[cfg(target_os = "android")]
    if scan_error.is_some() {
        options.push(ChoiceEntry::new(
            ChoiceValue::RequestAudioStoragePermission,
            "Разрешить доступ к аудиофайлам (Android)",
            false,
        ));
    }
    options.push(ChoiceEntry::new(
        ChoiceValue::UncensorPasteLocalForTrack(track.clone()),
        "Вставить путь к файлу из буфера",
        false,
    ));
    options.push(ChoiceEntry::new(
        ChoiceValue::CopyLocalAudioDir(dir.display().to_string()),
        "Скопировать путь папки",
        false,
    ));
    options.push(ChoiceEntry::new(
        ChoiceValue::OpenLocalAudioDirPicker,
        "Сменить папку локальных файлов",
        false,
    ));

    let dir_disp = dir.display();
    let hint = if let Some(err) = scan_error {
        format!(
            "Нет доступа к {dir_disp} ({err}). Разрешите доступ к аудио или выберите папку Noctune (local_audio)."
        )
    } else if found_count == 0 {
        format!(
            "В {dir_disp} нет аудиофайлов (.flac, .mp3, .m4a, .ogg, .wav, .mp4, .mka). Скопируйте файл туда или вставьте путь."
        )
    } else if found_count > MAX_LOCAL_FILE_CHOICES {
        format!(
            "Найдено: {} в {dir_disp} (показаны первые {MAX_LOCAL_FILE_CHOICES}). Лучшие совпадения отмечены ★.",
            plural_ru(found_count, "файл", "файла", "файлов")
        )
    } else {
        format!(
            "Найдено: {} в {dir_disp}. Лучшие совпадения отмечены ★.",
            plural_ru(found_count, "файл", "файла", "файлов")
        )
    };

    (
        format!("Локальный файл: {}", truncate_chars(&track.display_title(), 20)),
        hint,
        options,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use noctune_api::Artist;
    use std::path::PathBuf;

    fn sample_track(id: &str, title: &str, artist: &str, explicit: bool) -> Track {
        Track {
            id: id.into(),
            title: title.into(),
            duration_ms: 215_000,
            available: true,
            artists: vec![Artist {
                id: "a1".into(),
                name: artist.into(),
                ..Default::default()
            }],
            content_warning: explicit.then(|| "explicit".to_owned()),
            ..Default::default()
        }
    }

    #[test]
    fn track_uncensor_status_prioritizes_local_then_manual_then_badge_then_manifest() {
        let track = sample_track("42", "Starboy (Clean)", "The Weeknd", false);
        let mut st = PlayerUiState::default();
        assert_eq!(track_uncensor_status(&st, &track), TrackUncensorStatus::None);
        assert_eq!(track_list_subtitle(&st, &track), "The Weeknd");

        // Manifest covered when enabled
        st.settings.modules.prefer_original_tracks = true;
        st.uncensor_manifest_ids.insert("42".into());
        assert_eq!(
            track_uncensor_status(&st, &track),
            TrackUncensorStatus::ManifestAvailable
        );
        assert_eq!(track_list_subtitle(&st, &track), "The Weeknd · Без цензуры");

        // Active runtime badge overrides manifest hint
        st.current_track = Some(track.clone());
        st.current_track_uncensor_badge = Some("EXPLICIT".into());
        assert_eq!(
            track_uncensor_status(&st, &track),
            TrackUncensorStatus::ActiveBadge("EXPLICIT".into())
        );
        assert_eq!(track_list_subtitle(&st, &track), "The Weeknd · Explicit");

        // Pinned original suppresses auto-replacement
        st.settings
            .modules
            .uncensor_track_overrides
            .insert("42".into(), "42".into());
        assert_eq!(
            track_uncensor_status(&st, &track),
            TrackUncensorStatus::PinnedOriginal
        );
        assert_eq!(track_list_subtitle(&st, &track), "The Weeknd");

        // Manual catalog override
        st.settings
            .modules
            .uncensor_track_overrides
            .insert("42".into(), "99".into());
        st.settings
            .modules
            .uncensor_track_override_labels
            .insert("42".into(), "[E] Starboy".into());
        assert_eq!(
            track_uncensor_status(&st, &track),
            TrackUncensorStatus::ManualCatalog {
                replacement_id: "99".into(),
                is_explicit: true,
            }
        );
        assert_eq!(track_list_subtitle(&st, &track), "The Weeknd · Explicit");

        // Local file override takes highest priority
        st.settings
            .modules
            .local_audio_overrides
            .insert("42".into(), "/music/starboy.flac".into());
        assert_eq!(
            track_uncensor_status(&st, &track),
            TrackUncensorStatus::LocalFile("/music/starboy.flac".into())
        );
        assert_eq!(track_list_subtitle(&st, &track), "The Weeknd · Локальный");
    }

    #[test]
    fn settings_summary_reflects_off_and_on_states_and_counts() {
        let mut st = PlayerUiState::default();
        let off = settings_uncensor_summary(&st, 0);
        assert!(!off.enabled);
        assert_eq!(off.manifests_value, "Выкл");
        assert_eq!(off.overrides_value, "Нет");
        assert!(off.status_note.contains("очищены"));

        st.settings.modules.prefer_original_tracks = true;
        st.settings
            .modules
            .uncensor_manifest_urls
            .push(KNOWN_UNCENSOR_MANIFESTS[0].url.into());
        st.uncensor_manifest_count = 3300;
        st.settings
            .modules
            .local_audio_overrides
            .insert("1".into(), "/tmp/1.flac".into());
        st.settings
            .modules
            .uncensor_track_overrides
            .insert("2".into(), "20".into());
        st.current_track_uncensor_badge = Some("ORIGINAL".into());

        let on = settings_uncensor_summary(&st, 5);
        assert!(on.enabled);
        assert_eq!(on.manifests_value, "1 · 3300");
        assert_eq!(on.overrides_value, "2 замены");
        assert!(on.status_note.contains("3300 треков"));
        assert!(on.status_note.contains("Ручных замен: 2"));
        assert!(on.status_note.contains("Сейчас: ОРИГИНАЛ"));

        st.uncensor_manifest_albums_count = 84;
        st.uncensor_manifest_lyrics_count = 1600;
        let enriched = settings_uncensor_summary(&st, 5);
        assert!(
            enriched
                .status_note
                .contains("Баз: 1 (3300 треков · 84 альбома · 1600 текстов)"),
            "unexpected status_note: {}",
            enriched.status_note
        );
        let (_, hint, _) = build_manifest_choices(&st);
        assert!(
            hint.contains("уникальных треков: 3300 · 84 альбома · 1600 текстов"),
            "unexpected manifest hint: {hint}"
        );
    }

    #[test]
    fn build_track_versions_and_local_choices_handle_empty_and_populated_cases() {
        let track = sample_track("10", "Song (Clean)", "Artist", false);
        let mut st = PlayerUiState::default();
        let cand = UncensorCandidate {
            track: sample_track("11", "Song (Explicit)", "Artist", true),
            kind: UncensorCandidateKind::ExplicitTwin,
        };
        let (title, hint, opts) = build_track_versions_choices(&st, &track, Ok(vec![cand]));
        assert!(title.contains("Song"));
        assert!(hint.contains("Найдено вариантов"));
        assert!(opts.iter().any(|o| matches!(
            &o.value,
            ChoiceValue::UncensorApplyCatalog { replacement_id, .. } if replacement_id == "11"
        )));
        assert!(opts
            .iter()
            .any(|o| matches!(o.value, ChoiceValue::UncensorPickLocalForTrack(_))));
        assert!(!opts
            .iter()
            .any(|o| matches!(o.value, ChoiceValue::UncensorRevertTrack { .. })));

        // When overridden with auto-uncensor off, revert unpins directly
        st.settings
            .modules
            .uncensor_track_overrides
            .insert("10".into(), "11".into());
        let (_, _, opts_after) = build_track_versions_choices(&st, &track, Ok(Vec::new()));
        assert!(matches!(
            opts_after[0].value,
            ChoiceValue::UncensorRevertTrack {
                ref track_id,
                pin_original: false
            } if track_id == "10"
        ));

        // When auto-uncensor is ON, "Вернуть исходную версию" pins original so auto-uncensor
        // doesn't immediately re-substitute the track on the first tap.
        st.settings.modules.prefer_original_tracks = true;
        let (_, _, opts_auto) = build_track_versions_choices(&st, &track, Ok(Vec::new()));
        assert!(matches!(
            opts_auto[0].value,
            ChoiceValue::UncensorRevertTrack {
                ref track_id,
                pin_original: true
            } if track_id == "10"
        ));
        assert!(matches!(
            opts_auto[1].value,
            ChoiceValue::UncensorRevertTrack {
                ref track_id,
                pin_original: false
            } if track_id == "10"
        ));

        // Local files empty and populated
        let dir = PathBuf::from("/tmp/noctune-audio");
        let (_, empty_hint, empty_opts) =
            build_local_files_choices(&st, &track, &dir, Vec::new(), None);
        assert!(empty_hint.contains("нет аудиофайлов"));
        assert!(!empty_hint.contains(".opus"));
        assert!(!empty_opts.is_empty());

        let files = vec![LocalAudioFile {
            path: dir.join("Song.flac"),
            file_name: "Song.flac".into(),
            codec: "FLAC".into(),
            size_bytes: 25 * 1_048_576,
            score: 90,
        }];
        let (_, found_hint, found_opts) =
            build_local_files_choices(&st, &track, &dir, files, None);
        assert!(found_hint.contains("1 файл"));
        assert!(found_opts.iter().any(|o| o.label.starts_with("★ Song.flac")));
    }

    #[test]
    fn manifest_choices_include_all_known_presets_and_custom_urls() {
        let mut st = PlayerUiState::default();
        st.settings
            .modules
            .uncensor_manifest_urls
            .push(KNOWN_UNCENSOR_MANIFESTS[0].url.into());
        st.settings
            .modules
            .uncensor_manifest_urls
            .push("https://custom.example/list_v2.json".into());
        st.uncensor_manifest_count = 123;

        let (_, _, opts) = build_manifest_choices(&st);
        let active_preset = opts
            .iter()
            .find(|o| {
                o.value == ChoiceValue::UncensorToggleManifest(KNOWN_UNCENSOR_MANIFESTS[0].url.into())
            })
            .unwrap();
        assert!(active_preset.current);
        assert!(opts.iter().any(|o| {
            o.value == ChoiceValue::UncensorToggleManifest("https://custom.example/list_v2.json".into())
                && o.current
        }));
        assert!(opts
            .iter()
            .any(|o| o.value == ChoiceValue::UncensorClearManifests));
    }

    #[test]
    fn truncate_chars_preserves_multibyte_utf8_boundaries() {
        assert_eq!(truncate_chars("Привет мир", 6), "Привет…");
        assert_eq!(truncate_chars("Кот", 6), "Кот");
    }

    #[test]
    fn yt_badges_surface_expected_labels() {
        assert_eq!(uncensor_short_badge("YT UNCUT"), "ЯМ · UNCUT");
        assert_eq!(uncensor_short_badge("yt fallback"), "ЯМ → YT");
        assert_eq!(uncensor_short_badge("yt"), "ТОЛЬКО YT");
        assert_eq!(uncensor_short_badge("flac"), "FLAC");
        assert_eq!(uncensor_compact_pill_tag("YT UNCUT"), "ЯМ · UNCUT");
        assert_eq!(uncensor_compact_pill_tag("YT FALLBACK"), "ЯМ → YT");
        assert_eq!(uncensor_source_badge("YT"), "ТОЛЬКО YT");
        assert_eq!(uncensor_list_tag("YT UNCUT"), "ЯМ · Uncut");
    }

    #[test]
    fn build_overrides_choices_deduplicates_local_and_catalog_override() {
        let mut st = PlayerUiState::default();
        st.settings
            .modules
            .local_audio_overrides
            .insert("42".into(), "/music/42.flac".into());
        st.settings
            .modules
            .uncensor_track_overrides
            .insert("42".into(), "99".into());
        st.settings
            .modules
            .uncensor_track_overrides
            .insert("77".into(), "77".into());

        let (_, _, opts) = build_overrides_choices(&st, 0);
        let track_42_rows: Vec<&ChoiceEntry> = opts
            .iter()
            .filter(|o| {
                matches!(
                    &o.value,
                    ChoiceValue::UncensorRevertTrack { track_id, .. } if track_id == "42"
                )
            })
            .collect();
        assert_eq!(track_42_rows.len(), 1);
        assert!(track_42_rows[0].label.contains("Убрать файл и версию:"));

        let track_77_rows: Vec<&ChoiceEntry> = opts
            .iter()
            .filter(|o| {
                matches!(
                    &o.value,
                    ChoiceValue::UncensorRevertTrack { track_id, .. } if track_id == "77"
                )
            })
            .collect();
        assert_eq!(track_77_rows.len(), 1);
        assert!(track_77_rows[0].label.contains("Снять закрепление:"));
    }

    #[test]
    fn build_local_files_choices_keeps_active_file_past_cap_and_notes_truncation() {
        let track = sample_track("10", "Song", "Artist", false);
        let dir = PathBuf::from("/tmp/noctune-audio");
        let files: Vec<LocalAudioFile> = (0..45)
            .map(|i| LocalAudioFile {
                path: dir.join(format!("track_{i:02}.flac")),
                file_name: format!("track_{i:02}.flac"),
                codec: "FLAC".into(),
                size_bytes: 10 * 1_048_576,
                score: 0,
            })
            .collect();
        let active = files[44].path.display().to_string();
        let mut st = PlayerUiState::default();
        st.settings
            .modules
            .local_audio_overrides
            .insert("10".into(), active.clone());

        let (_, hint, opts) = build_local_files_choices(&st, &track, &dir, files, None);
        assert!(hint.contains("45 файлов"));
        assert!(hint.contains("показаны первые 40"));

        let file_opts: Vec<&ChoiceEntry> = opts
            .iter()
            .filter(|o| matches!(&o.value, ChoiceValue::UncensorBindLocalFile { .. }))
            .collect();
        assert_eq!(file_opts.len(), 40);
        assert!(file_opts.iter().any(|o| {
            o.current
                && matches!(
                    &o.value,
                    ChoiceValue::UncensorBindLocalFile { path, .. } if path == &active
                )
        }));
    }
}
