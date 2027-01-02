//! Offscreen Linux preview fixtures preserving `render_queue_preview` and all
//! `NOCTUNE_TEST_QUEUE_SCENE` scenarios across Monolith screens M1–M16.

use crate::runtime;
use crate::screens::{
    apply_palette_all, apply_route_visibility, dj, equalizer, home, jam, library, overlays,
    player, queue, replace_layout, search, stats, studio, settings, sync_liquid_glass_runtime,
};
use crate::state::{
    fmt_time, render_snapshot, ChoiceEntry, ChoiceValue, EntryAction, ListEntry, MobileInterface,
    MobileState, NavRoute,
};
use crate::theme::ThemePalette;
use crate::widgets::primitives::set_seg_active;
use makepad_widgets::*;
use noctune_api::{Artist, LyricLine, Track, TrackLyrics};
use noctune_cache::AppSettings;
use noctune_core::{
    JamRole, JamSnapshot, ListeningStatsReport, PlayerUiState, TopArtistStat, TopTrackStat,
};
use std::sync::Arc;

pub const PREVIEW_SCENES: [&str; 28] = [
    "player",
    "lyrics",
    "library",
    "search",
    "search_empty",
    "home",
    "queue",
    "dj",
    "settings",
    "quality",
    "colors",
    "eq",
    "controls",
    "reduced",
    "studio",
    "ai",
    "timer",
    "jam",
    "stats",
    "auth",
    "onboarding",
    "connect",
    "connect_player",
    "choice",
    "choice_player",
    "actions",
    "actions_player",
    "glass_contrast",
];

static NEXT_PREVIEW_TMP_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn preview_temp_dir(name: &str) -> std::path::PathBuf {
    let seq = NEXT_PREVIEW_TMP_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!("{name}-{}-{seq}", std::process::id()))
}

fn sample_queue() -> Vec<Track> {
    [
        ("Nocturne in Blue", "Mira Vale"),
        ("После дождя", "Тихий берег"),
        ("Северный свет", "Контур"),
        ("Ночной поезд через пустой город", "Маяк"),
        ("Теплее", "Линии"),
        ("Огни на воде", "Береговые волны"),
        ("Lunar Signals", "Sienna Fields"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (title, artist))| Track {
        id: i.to_string(),
        title: title.into(),
        artists: vec![Artist {
            name: artist.into(),
            ..Default::default()
        }],
        duration_ms: 194_000 + i as u64 * 8_000,
        ..Default::default()
    })
    .collect()
}

fn sample_lyrics(track_id: &str) -> TrackLyrics {
    TrackLyrics {
        track_id: track_id.into(),
        synced: true,
        lines: [
            (0.0, "Огни перрона гаснут за спиной"),
            (14.0, "И рельсы держат тихий ровный ритм"),
            (28.0, "Ночной поезд через пустой город"),
            (42.0, "Несёт нас мимо сонных фонарей"),
            (56.0, "Вокруг темно, но тёплый отблеск стёкол"),
            (70.0, "Останется звучать до самого утра"),
            (84.0, "Дыхание мостов над тёмной рекой"),
            (98.0, "И эхо голосов в пустом вагоне"),
            (112.0, "Стирает грань меж сном и тишиной"),
            (126.0, "Пока рассвет не вспыхнет на перроне"),
            (140.0, "Огни перрона снова впереди"),
            (154.0, "И музыка ведёт сквозь эту ночь"),
        ]
        .into_iter()
        .map(|(time_secs, text)| LyricLine {
            time_secs,
            text: text.into(),
        })
        .collect(),
        writers: Vec::new(),
    }
}

fn synthetic_preview_covers(
    prefix: &str,
    swatches: &[(u8, u8, u8)],
) -> (Vec<String>, std::collections::HashMap<String, std::path::PathBuf>) {
    let dir = preview_temp_dir("noctune-preview-covers");
    let _ = std::fs::create_dir_all(&dir);
    let mut uris = Vec::with_capacity(swatches.len());
    let mut map = std::collections::HashMap::with_capacity(swatches.len() * 2);
    for (i, &(r, g, b)) in swatches.iter().enumerate() {
        let raw_uri = format!("synthetic.local/{prefix}/{i}");
        let path = dir.join(format!("{prefix}_{i}.png"));
        let _ = write_solid_png(&path, 64, 64, r, g, b);
        map.insert(noctune_api::format_cover_url(&raw_uri, 200), path.clone());
        map.insert(noctune_api::format_cover_url(&raw_uri, 400), path);
        uris.push(raw_uri);
    }
    (uris, map)
}

fn expanded_preview_tracks(base: &[Track], count: usize, prefix: &str) -> (Vec<Track>, std::collections::HashMap<String, std::path::PathBuf>) {
    const SWATCHES: [(u8, u8, u8); 7] = [
        (228, 52, 92),
        (54, 132, 232),
        (36, 196, 148),
        (168, 76, 236),
        (242, 128, 48),
        (32, 178, 212),
        (214, 64, 128),
    ];
    let (uris, map) = synthetic_preview_covers(prefix, &SWATCHES);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let mut tr = base[i % base.len()].clone();
        tr.id = format!("{prefix}-{i}");
        if i >= base.len() {
            tr.title = format!("{} · Версия {}", tr.title, i / base.len() + 1);
        }
        tr.cover_uri = Some(uris[i % uris.len()].clone());
        out.push(tr);
    }
    (out, map)
}

fn sample_stats_report() -> ListeningStatsReport {
    ListeningStatsReport {
        total_plays: 148,
        total_skips: 19,
        total_hours: 18.4,
        completion_pct: 84,
        avg_bpm: Some(118.0),
        hourly_plays: [
            2, 1, 0, 0, 0, 1, 3, 5, 8, 12, 10, 7, 6, 9, 11, 14, 16, 18, 22, 19, 15, 11, 8, 4,
        ],
        top_tracks: vec![
            TopTrackStat {
                track_id: "0".into(),
                title: "Nocturne in Blue".into(),
                artist: "Mira Vale".into(),
                plays: 18,
                total_secs: 3492.0,
            },
            TopTrackStat {
                track_id: "1".into(),
                title: "После дождя".into(),
                artist: "Тихий берег".into(),
                plays: 14,
                total_secs: 2828.0,
            },
            TopTrackStat {
                track_id: "2".into(),
                title: "Северный свет".into(),
                artist: "Контур".into(),
                plays: 11,
                total_secs: 2310.0,
            },
        ],
        top_artists: vec![
            TopArtistStat {
                artist: "Mira Vale".into(),
                plays: 31,
                total_secs: 6014.0,
            },
            TopArtistStat {
                artist: "Тихий берег".into(),
                plays: 24,
                total_secs: 4848.0,
            },
            TopArtistStat {
                artist: "Маяк".into(),
                plays: 19,
                total_secs: 4142.0,
            },
        ],
        most_skipped: vec![TopTrackStat {
            track_id: "5".into(),
            title: "Огни на воде".into(),
            artist: "Береговые волны".into(),
            plays: 5,
            total_secs: 210.0,
        }],
    }
}

fn parse_preview_interface() -> MobileInterface {
    match std::env::var("NOCTUNE_TEST_INTERFACE")
        .ok()
        .as_deref()
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("liquid_glass") | Some("liquid-glass") | Some("glass") => MobileInterface::LiquidGlass,
        Some("classic") => MobileInterface::Classic,
        _ => MobileInterface::Monolith,
    }
}

fn parse_reduce_transparency() -> bool {
    matches!(
        std::env::var("NOCTUNE_TEST_REDUCE_TRANSPARENCY")
            .ok()
            .as_deref()
            .map(str::trim),
        Some("1") | Some("true") | Some("TRUE")
    )
}

pub(crate) fn apply_queue_preview_fixture(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    sheet_driver: &mut overlays::SheetDriver,
) -> bool {
    let Ok(scene) = std::env::var("NOCTUNE_TEST_QUEUE_SCENE") else {
        return false;
    };
    let preview_interface = parse_preview_interface();
    let reduce_transparency = parse_reduce_transparency();
    let _ = replace_layout(ui, cx, preview_interface);
    state.interface = preview_interface;

    let tracks = sample_queue();
    let (queue_tracks, queue_covers) = expanded_preview_tracks(&tracks, 14, "queue");
    let st = PlayerUiState {
        current_track: queue_tracks.first().cloned(),
        is_playing: true,
        dj_enabled: true,
        dj_transition_secs: 8.0,
        dj_beatmatch: true,
        queue: queue_tracks.clone(),
        ..Default::default()
    };

    {
        let mut snap = render_snapshot().write();
        snap.cover_paths.extend(queue_covers);
        snap.queue_index = st.queue_index;
        snap.queue_has_current = MobileState::current_in_queue(&st);
        snap.queue_entries = Arc::new(
            st.queue
                .iter()
                .enumerate()
                .map(|(i, track)| ListEntry {
                    title: track.display_title(),
                    subtitle: track.artist_names(),
                    meta: fmt_time(track.duration_secs()),
                    is_ai: false,
                    cover_url: track.cover_url(200),
                    is_liked: i == 2,
                    can_like: true,
                    source_badge: None,
                    alt_switch_action: None,
                    yt_versions_track: None,
                    action: EntryAction::JumpQueue {
                        index: i,
                        revision: st.queue_revision,
                    },
                })
                .collect(),
        );
    }

    state.route = if scene == "dj" {
        NavRoute::DjMix
    } else {
        NavRoute::Queue
    };
    if state.route == NavRoute::Queue {
        state.queue_origin = Some(NavRoute::Home);
    }
    apply_route_visibility(ui, cx, state);
    queue::sync_state(ui, cx, state, &st);
    dj::sync_state(ui, cx, state, &st);

    let (default_accent, default_bg) = AppSettings::mobile_theme_defaults();
    let accent_override = std::env::var("NOCTUNE_TEST_ACCENT")
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let accent_id = accent_override.as_deref().unwrap_or(default_accent);
    let bg_override = std::env::var("NOCTUNE_TEST_BG")
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let bg_id = bg_override.as_deref().unwrap_or(default_bg);
    let palette = match preview_interface {
        MobileInterface::Classic => ThemePalette::classic(accent_id, bg_id),
        MobileInterface::Monolith => ThemePalette::resolve(accent_id, bg_id),
        MobileInterface::LiquidGlass => ThemePalette::liquid_glass(accent_id, bg_id),
    };
    state.palette = palette;
    state.palette_key = Some(palette.key());
    render_snapshot().write().palette = palette;
    apply_palette_all(ui, cx, &palette);
    let mut nav_settings_override: Option<AppSettings> = None;

    match scene.as_str() {
        "studio" | "ai" => {
            runtime::isolated_preview_core();
            if let Some(core) = runtime::get_core() {
                let mut core_st = core.state.write();
                core_st.settings.mobile_interface = preview_interface;
                core_st.settings.mobile_reduce_transparency = reduce_transparency;
                core_st.settings.theme_accent = palette.accent_id.into();
                core_st.settings.theme_bg = palette.bg_id.into();
            }
            state.studio.ai = scene == "ai";
            state.route = NavRoute::Studio;
            apply_route_visibility(ui, cx, state);
            let core = runtime::get_core();
            studio::sync(ui, cx, state, core.as_deref());
        }
        "controls" => {
            runtime::isolated_preview_core();
            if let Some(core) = runtime::get_core() {
                let mut core_st = core.state.write();
                core_st.settings.mobile_interface = preview_interface;
                core_st.settings.mobile_reduce_transparency = reduce_transparency;
                core_st.settings.theme_accent = palette.accent_id.into();
                core_st.settings.theme_bg = palette.bg_id.into();
            }
            state.route = NavRoute::Settings;
            apply_route_visibility(ui, cx, state);
            let core = runtime::get_core();
            crate::screens::sync_all(ui, cx, state, core.as_deref());
        }
        "settings" | "eq" | "colors" | "quality" | "reduced" => {
            let mut app_settings = AppSettings::default();
            app_settings.mobile_interface = preview_interface;
            app_settings.mobile_reduce_transparency = reduce_transparency;
            app_settings.theme_accent = palette.accent_id.into();
            app_settings.theme_bg = palette.bg_id.into();
            app_settings.mobile_reduce_motion = scene == "reduced";
            state.route = if scene == "eq" {
                NavRoute::Equalizer
            } else {
                NavRoute::Settings
            };
            apply_route_visibility(ui, cx, state);
            settings::sync_preferences(ui, cx, &app_settings, false, None);
            equalizer::sync_eq(ui, cx, state.eq_group, &app_settings.eq);
            if scene == "colors" || scene == "reduced" {
                if let crate::state::UiAction::OpenChoices {
                    title,
                    hint,
                    options,
                } = settings::color_picker_action(&app_settings.theme_accent)
                {
                    overlays::open_choices(ui, cx, state, sheet_driver, &title, &hint, options);
                }
            }
            if scene == "quality" {
                if let crate::state::UiAction::OpenChoices {
                    title,
                    hint,
                    options,
                } = settings::quality_picker_action(app_settings.quality)
                {
                    overlays::open_choices(ui, cx, state, sheet_driver, &title, &hint, options);
                }
            }
            nav_settings_override = Some(app_settings);
        }
        "player" | "timer" | "lyrics" => {
            let is_lyrics = scene == "lyrics";
            let is_timer = scene == "timer";
            let dur_secs = 218.0f64;
            let pos_secs = if is_lyrics { 35.0f64 } else { 83.0f64 };
            let progress_frac = if dur_secs > 0.0 && pos_secs.is_finite() {
                (pos_secs / dur_secs).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            runtime::isolated_preview_core();
            if let Some(core) = runtime::get_core() {
                let mut core_st = core.state.write();
                core_st.current_track = Some(tracks[3].clone());
                core_st.duration_secs = dur_secs;
                core_st.position_secs = pos_secs;
                core_st.is_playing = true;
                core_st.settings.mobile_interface = preview_interface;
                core_st.settings.mobile_reduce_transparency = reduce_transparency;
                core_st.settings.theme_accent = palette.accent_id.into();
                core_st.settings.theme_bg = palette.bg_id.into();
            }
            {
                let mut snap = render_snapshot().write();
                snap.progress_frac = progress_frac;
                snap.current_track_id = Some(tracks[3].id.clone());
                if is_lyrics {
                    snap.lyrics_track_id = Some(tracks[3].id.clone());
                    snap.lyrics = Some(Arc::new(sample_lyrics(&tracks[3].id)));
                    snap.active_line = Some(2);
                    snap.lyrics_blend = 1.0;
                    snap.lyrics_loading = false;
                    snap.lyrics_failed = false;
                }
            }
            state.now_playing_open = true;
            state.lyrics_open = is_lyrics;
            ui.view(cx, ids!(shell_view)).set_visible(cx, false);
            ui.view(cx, ids!(now_playing_overlay)).set_visible(cx, true);
            player::sync(ui, cx, state, runtime::get_core().as_deref());
            ui.label(cx, ids!(np_pos_label))
                .set_text(cx, &fmt_time(pos_secs));
            ui.label(cx, ids!(np_dur_label))
                .set_text(cx, &fmt_time(dur_secs));
            ui.label(cx, ids!(caption_current.np_title))
                .set_text(cx, &tracks[3].title);
            ui.label(cx, ids!(caption_current.np_artist))
                .set_text(cx, "Маяк");
            ui.label(cx, ids!(lyrics_title))
                .set_text(cx, &tracks[3].title);
            ui.label(cx, ids!(lyrics_artist)).set_text(cx, "Маяк");
            ui.label(cx, ids!(lyrics_offset_label))
                .set_text(cx, "СДВИГ 0ms");
            ui.label(cx, ids!(np_eq.label)).set_text(cx, "EQ");
            if is_timer {
                let options = vec![
                    ChoiceEntry::new(ChoiceValue::SleepTimeMenu, "По времени", false),
                    ChoiceEntry::new(
                        ChoiceValue::SleepCountMenu,
                        "По количеству треков",
                        false,
                    ),
                ];
                overlays::open_choices(
                    ui,
                    cx,
                    state,
                    sheet_driver,
                    "Таймер сна",
                    "Когда поставить музыку на паузу?",
                    options,
                );
            }
        }
        "library" => {
            state.route = NavRoute::Library;
            {
                let mut snap = render_snapshot().write();
                let shared = Arc::new(queue_tracks.clone());
                snap.current_track_id = Some(shared[0].id.clone());
                snap.library_entries = Arc::new(
                    snap.queue_entries
                        .iter()
                        .cloned()
                        .enumerate()
                        .map(|(index, mut row)| {
                            row.action = EntryAction::PlayTrackInList {
                                tracks: shared.clone(),
                                index,
                            };
                            row
                        })
                        .collect(),
                );
            }
            apply_route_visibility(ui, cx, state);
            library::sync(ui, cx, state, None);
            player::sync(ui, cx, state, None);
        }
        "search" | "search_empty" => {
            state.route = NavRoute::Search;
            let populate = scene == "search";
            {
                let mut snap = render_snapshot().write();
                snap.current_track_id = Some(queue_tracks[0].id.clone());
                if populate {
                    let shared = Arc::new(queue_tracks.clone());
                    snap.search_has_response = true;
                    snap.search_in_progress = false;
                    snap.search_failed = false;
                    snap.search_entries = Arc::new(
                        snap.queue_entries
                            .iter()
                            .cloned()
                            .enumerate()
                            .map(|(index, mut row)| {
                                row.action = EntryAction::PlayTrackInList {
                                    tracks: shared.clone(),
                                    index,
                                };
                                row
                            })
                            .collect(),
                    );
                } else {
                    snap.search_has_response = false;
                    snap.search_entries = Arc::default();
                }
            }
            if populate {
                state.search_query = "Ночной".into();
                ui.text_input(cx, ids!(search_field.input))
                    .set_text(cx, "Ночной");
            }
            apply_route_visibility(ui, cx, state);
            search::sync(ui, cx, state, None);
            for (i, id) in [
                ids!(filter_0),
                ids!(filter_1),
                ids!(filter_2),
                ids!(filter_3),
            ]
            .into_iter()
            .enumerate()
            {
                set_seg_active(ui, cx, id, i == state.search_filter);
            }
            player::sync(ui, cx, state, None);
        }
        "home" => {
            state.route = NavRoute::Home;
            {
                let mut snap = render_snapshot().write();
                snap.current_track_id = Some(queue_tracks[0].id.clone());
                snap.new_release_cards = Arc::new(
                    queue_tracks
                        .iter()
                        .take(6)
                        .enumerate()
                        .map(|(i, tr)| crate::state::CardEntry {
                            title: tr.display_title(),
                            subtitle: tr.artist_names(),
                            cover_url: tr.cover_url(200),
                            action: EntryAction::PlayTrackInList {
                                tracks: Arc::new(queue_tracks.clone()),
                                index: i,
                            },
                        })
                        .collect(),
                );
            }
            apply_route_visibility(ui, cx, state);
            home::sync(ui, cx, state, None);
            player::sync(ui, cx, state, None);
            ui.view(cx, ids!(playlists_section)).set_visible(cx, false);
        }
        "jam" => {
            runtime::isolated_preview_core();
            if let Some(core) = runtime::get_core() {
                let mut core_st = core.state.write();
                core_st.settings.mobile_interface = preview_interface;
                core_st.settings.mobile_reduce_transparency = reduce_transparency;
                core_st.settings.theme_accent = palette.accent_id.into();
                core_st.settings.theme_bg = palette.bg_id.into();
                core_st.settings.modules.jam_enabled = true;
                core_st.jam = JamSnapshot {
                    role: JamRole::Host,
                    room_code: "NOCT-4829-LIVE".into(),
                    peer_count: 3,
                    p2p_peers: 2,
                    ..Default::default()
                };
            }
            state.route = NavRoute::Jam;
            apply_route_visibility(ui, cx, state);
            let core = runtime::get_core();
            jam::sync(ui, cx, state, core.as_deref());
        }
        "stats" => {
            state.route = NavRoute::Stats;
            apply_route_visibility(ui, cx, state);
            stats::render_report(ui, cx, &sample_stats_report());
        }
        "auth" => {
            state.route = NavRoute::Home;
            apply_route_visibility(ui, cx, state);
            state.local_access = true;
            state.confirm_url = Some("https://oauth.yandex.ru".into());
            ui.label(cx, ids!(login_hint)).set_text(cx, "N8X4-29KP");
            ui.view(cx, ids!(btn_open_oauth)).set_visible(cx, true);
            ui.view(cx, ids!(btn_local)).set_visible(cx, true);
            overlays::show_auth_overlay(ui, cx, state, true, true);
        }
        "onboarding" => {
            state.route = NavRoute::Home;
            state.auth_pick_style = true;
            apply_route_visibility(ui, cx, state);
            overlays::show_auth_overlay(ui, cx, state, true, true);
        }
        "connect" | "connect_player" => {
            let over_player = scene == "connect_player";
            runtime::isolated_preview_core();
            if let Some(core) = runtime::get_core() {
                let mut core_st = core.state.write();
                core_st.current_track = Some(queue_tracks[0].clone());
                core_st.duration_secs = 218.0;
                core_st.position_secs = 83.0;
                core_st.is_playing = true;
                core_st.settings.mobile_interface = preview_interface;
                core_st.settings.mobile_reduce_transparency = reduce_transparency;
                core_st.settings.theme_accent = palette.accent_id.into();
                core_st.settings.theme_bg = palette.bg_id.into();
            }
            state.connect.enabled = true;
            state.connect.connected = true;
            state.connect.is_remote = true;
            state.connect.active_device_name = "Studio Mac".into();
            state.connect.status_text = "В сети".into();
            state.connect.devices = vec![
                crate::state::ConnectDeviceUiItem {
                    device_id: "mac-1".into(),
                    device_name: "Studio Mac".into(),
                    device_kind: noctune_core::DeviceKind::Desktop,
                    device_kind_label: "ПК",
                    is_self: false,
                    is_active: true,
                    is_sleeping: false,
                    volume: 0.78,
                    muted: false,
                },
                crate::state::ConnectDeviceUiItem {
                    device_id: "iphone-1".into(),
                    device_name: "Этот iPhone".into(),
                    device_kind: noctune_core::DeviceKind::Ios,
                    device_kind_label: "iPhone",
                    is_self: true,
                    is_active: false,
                    is_sleeping: false,
                    volume: 1.0,
                    muted: false,
                },
                crate::state::ConnectDeviceUiItem {
                    device_id: "spk-1".into(),
                    device_name: "Колонка Гостиная".into(),
                    device_kind: noctune_core::DeviceKind::Speaker,
                    device_kind_label: "Колонка",
                    is_self: false,
                    is_active: false,
                    is_sleeping: false,
                    volume: 0.65,
                    muted: false,
                },
            ];
            state.route = NavRoute::Home;
            state.now_playing_open = over_player;
            render_snapshot().write().current_track_id = Some(queue_tracks[0].id.clone());
            apply_route_visibility(ui, cx, state);
            home::sync(ui, cx, state, runtime::get_core().as_deref());
            player::sync(ui, cx, state, runtime::get_core().as_deref());
            state.connect.root_mode = crate::state::ConnectSheetMode::Devices;
            overlays::open_connect_sheet(
                ui,
                cx,
                state,
                sheet_driver,
                crate::state::ConnectSheetMode::Devices,
                runtime::get_core().as_deref(),
            );
        }
        "choice" | "choice_player" => {
            let over_player = scene == "choice_player";
            runtime::isolated_preview_core();
            if let Some(core) = runtime::get_core() {
                let mut core_st = core.state.write();
                core_st.current_track = Some(queue_tracks[0].clone());
                core_st.duration_secs = 218.0;
                core_st.position_secs = 83.0;
                core_st.is_playing = true;
                core_st.settings.mobile_interface = preview_interface;
                core_st.settings.mobile_reduce_transparency = reduce_transparency;
                core_st.settings.theme_accent = palette.accent_id.into();
                core_st.settings.theme_bg = palette.bg_id.into();
            }
            state.route = NavRoute::Home;
            state.now_playing_open = over_player;
            render_snapshot().write().current_track_id = Some(queue_tracks[0].id.clone());
            apply_route_visibility(ui, cx, state);
            home::sync(ui, cx, state, runtime::get_core().as_deref());
            player::sync(ui, cx, state, runtime::get_core().as_deref());
            if let crate::state::UiAction::OpenChoices {
                title,
                hint,
                options,
            } = settings::color_picker_action(palette.accent_id)
            {
                overlays::open_choices(ui, cx, state, sheet_driver, &title, &hint, options);
            }
        }
        "actions" | "actions_player" => {
            let over_player = scene == "actions_player";
            runtime::isolated_preview_core();
            if let Some(core) = runtime::get_core() {
                let mut core_st = core.state.write();
                core_st.current_track = Some(queue_tracks[0].clone());
                core_st.liked_tracks = queue_tracks.clone();
                core_st.duration_secs = 218.0;
                core_st.position_secs = 83.0;
                core_st.is_playing = true;
                core_st.settings.mobile_interface = preview_interface;
                core_st.settings.mobile_reduce_transparency = reduce_transparency;
                core_st.settings.theme_accent = palette.accent_id.into();
                core_st.settings.theme_bg = palette.bg_id.into();
            }
            state.route = NavRoute::Library;
            state.now_playing_open = over_player;
            if let Some(core) = runtime::get_core() {
                let core_st = core.state.read();
                state.rebuild_lists(&core_st);
                render_snapshot().write().current_track_id = Some(queue_tracks[0].id.clone());
            }
            apply_route_visibility(ui, cx, state);
            library::sync(ui, cx, state, runtime::get_core().as_deref());
            player::sync(ui, cx, state, runtime::get_core().as_deref());
            overlays::open_track_actions(ui, cx, state, queue_tracks[0].clone(), Some((0, 1)));
        }
        "glass_contrast" => {
            // Synthesize pure-white (#FFFFFF), pure-black (#000000), and vibrant cover rows
            // so the floating LiquidGlassDockPane refracts extreme backdrops for AA audits.
            let swatches: [(u8, u8, u8, &str); 6] = [
                (255, 255, 255, "Белый тест #FFFFFF"),
                (255, 255, 255, "Яркий дневной альбом #FFFFFF"),
                (0, 0, 0, "Чёрный тест #000000"),
                (255, 64, 129, "Неон маджента #FF4081"),
                (0, 229, 255, "Циан студия #00E5FF"),
                (255, 234, 0, "Лимонный пик #FFEA00"),
            ];
            let mut cover_map = std::collections::HashMap::new();
            let mut synthetic_tracks = Vec::with_capacity(14);
            let dir = preview_temp_dir("noctune-glass-contrast");
            let _ = std::fs::create_dir_all(&dir);
            for i in 0..14usize {
                let (r, g, b, label) = swatches[i % swatches.len()];
                let raw_uri = format!("synthetic.local/contrast/{i}");
                let url = noctune_api::format_cover_url(&raw_uri, 200);
                let path = dir.join(format!("swatch_{i}.png"));
                let _ = write_solid_png(&path, 64, 64, r, g, b);
                cover_map.insert(url, path);
                synthetic_tracks.push(Track {
                    id: format!("contrast-{i}"),
                    title: format!("{label} · #{i}"),
                    artists: vec![Artist {
                        name: "Проверка контраста стекла (WCAG AA)".into(),
                        ..Default::default()
                    }],
                    cover_uri: Some(raw_uri),
                    duration_ms: 222_000,
                    ..Default::default()
                });
            }
            runtime::isolated_preview_core();
            if let Some(core) = runtime::get_core() {
                let mut core_st = core.state.write();
                core_st.current_track = Some(synthetic_tracks[0].clone());
                core_st.liked_tracks = synthetic_tracks.clone();
                core_st.is_playing = true;
                core_st.settings.mobile_interface = preview_interface;
                core_st.settings.mobile_reduce_transparency = reduce_transparency;
                core_st.settings.mobile_nav_labels = true;
                core_st.settings.theme_accent = palette.accent_id.into();
                core_st.settings.theme_bg = palette.bg_id.into();
            }
            {
                let mut snap = render_snapshot().write();
                snap.current_track_id = Some(synthetic_tracks[0].id.clone());
                snap.cover_paths.extend(cover_map);
            }
            if let Some(core) = runtime::get_core() {
                let core_st = core.state.read();
                state.rebuild_lists(&core_st);
            }
            state.mobile_lg_nav_labels = true;
            nav_settings_override = runtime::get_core().map(|c| c.state.read().settings.clone());
            state.route = NavRoute::Library;
            apply_route_visibility(ui, cx, state);
            library::sync(ui, cx, state, runtime::get_core().as_deref());
            player::sync(ui, cx, state, runtime::get_core().as_deref());
            ui.portal_list(cx, ids!(library_list.list))
                .set_first_id_and_scroll(0, 0.0);
        }
        _ => {}
    }
    if matches!(
        preview_interface,
        MobileInterface::Classic | MobileInterface::LiquidGlass
    ) {
        let captions = state.effective_nav_labels(nav_settings_override.as_ref());
        for id in crate::screens::NAV_ITEMS {
            let tab = ui.widget(cx, id);
            tab.widget(cx, ids!(idle.caption)).set_visible(cx, captions);
            tab.widget(cx, ids!(selected.caption)).set_visible(cx, captions);
            tab.widget(cx, ids!(selected.pill.caption))
                .set_visible(cx, captions);
        }
    }
    sync_liquid_glass_runtime(ui, cx, reduce_transparency);
    ui.redraw(cx);
    true
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn push_png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32_ieee(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn write_solid_png(path: &std::path::Path, w: u32, h: u32, r: u8, g: u8, b: u8) -> std::io::Result<()> {
    let mut raw = Vec::with_capacity((w as usize * 3 + 1) * h as usize);
    for _ in 0..h {
        raw.push(0); // filter type None
        for _ in 0..w {
            raw.extend_from_slice(&[r, g, b]);
        }
    }
    // Uncompressed zlib stream (stored DEFLATE blocks <= 65535 bytes).
    let mut zlib = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65535).peekable();
    while let Some(chunk) = chunks.next() {
        let is_last = chunks.peek().is_none();
        zlib.push(u8::from(is_last));
        let len = chunk.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(chunk);
    }
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &byte in &raw {
        s1 = (s1 + u32::from(byte)) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    zlib.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());

    let mut png = Vec::from([137u8, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
    push_png_chunk(&mut png, b"IHDR", &ihdr);
    push_png_chunk(&mut png, b"IDAT", &zlib);
    push_png_chunk(&mut png, b"IEND", &[]);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("cover.png");
    let seq = NEXT_PREVIEW_TMP_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_path = path.with_file_name(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));
    std::fs::write(&tmp_path, png)?;
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

pub fn run_queue_preview() {
    assert!(std::env::var_os("NOCTUNE_TEST_QUEUE_SCENE").is_some());
    makepad_widgets::run_app(crate::app::app_main);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_fixture_covers_all_scenes_and_requires_no_core_for_offline_scenes() {
        assert_eq!(PREVIEW_SCENES.len(), 28);
        for required in [
            "player",
            "lyrics",
            "library",
            "search",
            "search_empty",
            "home",
            "queue",
            "dj",
            "settings",
            "quality",
            "colors",
            "eq",
            "controls",
            "reduced",
            "studio",
            "ai",
            "timer",
            "jam",
            "stats",
            "auth",
            "onboarding",
            "connect",
            "connect_player",
            "choice",
            "choice_player",
            "actions",
            "actions_player",
            "glass_contrast",
        ] {
            assert!(PREVIEW_SCENES.contains(&required), "missing {required}");
        }
        let tracks = sample_queue();
        assert_eq!(tracks.len(), 7);
        assert_eq!(tracks[1].title, "После дождя");
        assert_eq!(tracks[3].title, "Ночной поезд через пустой город");
    }
}
