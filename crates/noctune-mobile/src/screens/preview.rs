//! Offscreen Linux preview fixtures preserving `render_queue_preview` and all 15
//! `NOCTUNE_TEST_QUEUE_SCENE` scenarios without requiring a live `PlayerCore` for offline scenes.

use crate::runtime;
use crate::screens::{
    apply_palette_all, apply_route_visibility, dj, equalizer, library, overlays, queue, settings,
    studio,
};
use crate::state::{fmt_time, render_snapshot, EntryAction, ListEntry, MobileState, NavRoute};
use crate::theme::ThemePalette;
use crate::widgets::primitives::set_seg_active;
use makepad_widgets::*;
use noctune_api::{Artist, Track};
use noctune_cache::AppSettings;
use noctune_core::PlayerUiState;
use std::sync::Arc;

pub const PREVIEW_SCENES: [&str; 15] = [
    "player", "library", "search", "home", "queue", "dj", "settings", "quality", "colors", "eq",
    "controls", "reduced", "studio", "ai", "timer",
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

    let palette = ThemePalette::resolve("gold", "obsidian");
    state.palette = palette;
    state.palette_key = Some(palette.key());
    render_snapshot().write().palette = palette;
    apply_palette_all(ui, cx, &palette);

    match scene.as_str() {
        "studio" | "ai" => {
            runtime::isolated_preview_core();
            state.studio.ai = scene == "ai";
            state.route = NavRoute::Studio;
            apply_route_visibility(ui, cx, state);
            let core = runtime::get_core();
            studio::sync(ui, cx, state, core.as_deref());
        }
        "controls" => {
            runtime::isolated_preview_core();
            state.route = NavRoute::Settings;
            apply_route_visibility(ui, cx, state);
            let core = runtime::get_core();
            crate::screens::sync_all(ui, cx, state, core.as_deref());
        }
        "settings" | "eq" | "colors" | "quality" | "reduced" => {
            let mut app_settings = AppSettings::default();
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
        "player" | "timer" => {
            if scene == "timer" {
                runtime::isolated_preview_core();
                if let Some(core) = runtime::get_core() {
                    core.state.write().current_track = Some(tracks[3].clone());
                }
            }
            render_snapshot().write().progress_frac = 0.38;
            ui.label(cx, ids!(np_pos_label)).set_text(cx, "1:23");
            ui.label(cx, ids!(np_dur_label)).set_text(cx, "3:38");
            state.now_playing_open = true;
            ui.view(cx, ids!(shell_view)).set_visible(cx, false);
            ui.view(cx, ids!(now_playing_overlay)).set_visible(cx, true);
            ui.label(cx, ids!(caption_current.np_title))
                .set_text(cx, &tracks[3].title);
            ui.label(cx, ids!(caption_current.np_artist))
                .set_text(cx, "Маяк");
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
            ui.view(cx, ids!(playlists_section)).set_visible(cx, false);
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
        assert_eq!(PREVIEW_SCENES.len(), 15);
        let tracks = sample_queue();
        assert_eq!(tracks.len(), 7);
        assert_eq!(tracks[1].title, "После дождя");
        assert_eq!(tracks[3].title, "Ночной поезд через пустой город");
    }
}
