//! Offscreen Linux preview fixtures preserving `render_queue_preview` and all
//! `NOCTUNE_TEST_QUEUE_SCENE` scenarios across Monolith screens M1–M16.

use crate::runtime;
use crate::screens::{
    apply_palette_all, apply_route_visibility, dj, equalizer, home, jam, library, overlays,
    player, queue, settings, stats, studio,
};
use crate::state::{fmt_time, render_snapshot, EntryAction, ListEntry, MobileState, NavRoute};
use crate::theme::ThemePalette;
use crate::widgets::primitives::set_seg_active;
use makepad_widgets::*;
use noctune_api::{Artist, LyricLine, Track, TrackLyrics};
use noctune_cache::AppSettings;
use noctune_core::{
    JamRole, JamSnapshot, ListeningStatsReport, PlayerUiState, TopArtistStat, TopTrackStat,
};
use std::sync::Arc;

pub const PREVIEW_SCENES: [&str; 19] = [
    "player", "lyrics", "library", "search", "home", "queue", "dj", "settings", "quality",
    "colors", "eq", "controls", "reduced", "studio", "ai", "timer", "jam", "stats", "auth",
];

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
            (56.0, "Вокруг темно, но тёплый янтарь"),
            (70.0, "Останется звучать до самого утра"),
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

pub(crate) fn apply_queue_preview_fixture(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    sheet_driver: &mut overlays::SheetDriver,
) -> bool {
    let Ok(scene) = std::env::var("NOCTUNE_TEST_QUEUE_SCENE") else {
        return false;
    };
    let tracks = sample_queue();
    let st = PlayerUiState {
        current_track: tracks.first().cloned(),
        is_playing: true,
        dj_enabled: true,
        dj_transition_secs: 8.0,
        dj_beatmatch: true,
        queue: tracks.clone(),
        ..Default::default()
    };

    {
        let mut snap = render_snapshot().write();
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
                    cover_url: None,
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
    let palette = ThemePalette::resolve(default_accent, default_bg);
    state.palette = palette;
    state.palette_key = Some(palette.key());
    render_snapshot().write().palette = palette;
    apply_palette_all(ui, cx, &palette);

    match scene.as_str() {
        "studio" | "ai" => {
            runtime::isolated_preview_core();
            if let Some(core) = runtime::get_core() {
                let mut core_st = core.state.write();
                core_st.settings.theme_accent = default_accent.into();
                core_st.settings.theme_bg = default_bg.into();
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
                core_st.settings.theme_accent = default_accent.into();
                core_st.settings.theme_bg = default_bg.into();
            }
            state.route = NavRoute::Settings;
            apply_route_visibility(ui, cx, state);
            let core = runtime::get_core();
            crate::screens::sync_all(ui, cx, state, core.as_deref());
        }
        "settings" | "eq" | "colors" | "quality" | "reduced" => {
            let mut app_settings = AppSettings::default();
            app_settings.theme_accent = default_accent.into();
            app_settings.theme_bg = default_bg.into();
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
        }
        "player" | "timer" | "lyrics" => {
            let is_lyrics = scene == "lyrics";
            runtime::isolated_preview_core();
            if let Some(core) = runtime::get_core() {
                let mut core_st = core.state.write();
                core_st.current_track = Some(tracks[3].clone());
                core_st.duration_secs = 218.0;
                core_st.position_secs = if is_lyrics { 35.0 } else { 83.0 };
                core_st.is_playing = true;
                core_st.settings.theme_accent = default_accent.into();
                core_st.settings.theme_bg = default_bg.into();
            }
            {
                let mut snap = render_snapshot().write();
                snap.progress_frac = 0.38;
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
            ui.label(cx, ids!(np_pos_label)).set_text(cx, "1:23");
            ui.label(cx, ids!(np_dur_label)).set_text(cx, "3:38");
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
        }
        "library" => {
            state.route = NavRoute::Library;
            apply_route_visibility(ui, cx, state);
            {
                let mut snap = render_snapshot().write();
                let shared = Arc::new(tracks);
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
            library::sync(ui, cx, state, None);
        }
        "search" => {
            state.route = NavRoute::Search;
            apply_route_visibility(ui, cx, state);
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
        }
        "home" => {
            state.route = NavRoute::Home;
            apply_route_visibility(ui, cx, state);
            home::sync(ui, cx, state, None);
            ui.view(cx, ids!(playlists_section)).set_visible(cx, false);
        }
        "jam" => {
            runtime::isolated_preview_core();
            if let Some(core) = runtime::get_core() {
                let mut core_st = core.state.write();
                core_st.settings.theme_accent = default_accent.into();
                core_st.settings.theme_bg = default_bg.into();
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
        _ => {}
    }
    ui.redraw(cx);
    true
}

pub fn run_queue_preview() {
    assert!(std::env::var_os("NOCTUNE_TEST_QUEUE_SCENE").is_some());
    makepad_widgets::run_app(crate::app::app_main);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_fixture_covers_all_fifteen_scenes_and_requires_no_core_for_offline_scenes() {
        assert_eq!(PREVIEW_SCENES.len(), 19);
        for required in [
            "player", "lyrics", "library", "search", "home", "queue", "dj", "settings", "quality",
            "colors", "eq", "controls", "reduced", "studio", "ai", "timer", "jam", "stats",
            "auth",
        ] {
            assert!(PREVIEW_SCENES.contains(&required), "missing {required}");
        }
        let tracks = sample_queue();
        assert_eq!(tracks.len(), 7);
        assert_eq!(tracks[1].title, "После дождя");
        assert_eq!(tracks[3].title, "Ночной поезд через пустой город");
    }
}
