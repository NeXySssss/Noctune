//! MiniPlayerView (MonolithDeck top strip) and responsive NowPlayingOverlay (M2 Плеер & M3 Текст,
//! fixed 2-line caption reserve, CarouselMotion, PlayerSlideMotion, KaraokeFollower, and PlayerRail).

#[path = "classic/player.rs"]
pub(crate) mod classic;

use crate::gestures::{carousel_commit, pull_destination_with_velocity, pull_offset, Contact};
use crate::motion::{
    carousel_neighbor, slide_progress, CarouselMotion, CarouselStep, PlayerSlideMotion,
};
use crate::runtime;
use crate::state::{
    fmt_time, render_snapshot, ChoiceEntry, ChoiceValue, ConnectSheetMode, MobileState, UiAction,
};
use crate::theme::{srgba, ThemePalette};
use crate::widgets::lists::visible_cover;
use crate::widgets::primitives::{tint, tint_with_border, PlayerRailTarget};
use crate::widgets::route_stage::RouteStageWidgetRefExt;
use crate::widgets::seek_bar::SeekBarAction;
use crate::widgets::touch_pad::{contact, tapped, touch_action, TouchAction};
use makepad_widgets::*;
use noctune_api::{Track, TrackLyrics};
use noctune_cache::RepeatMode;
use noctune_core::{JamRole, PlayerCore, PlayerUiState};
use std::path::PathBuf;
use std::sync::{mpsc, Arc};

pub fn is_compact_layout(width: f64, height: f64) -> bool {
    height > 0.0 && (height < 540.0 || width > height * 1.15)
}

#[derive(Default)]
pub(crate) struct PlayerDriver {
    pub slide_frame: Option<NextFrame>,
    slide_last_time: Option<f64>,
    pub carousel_frame: Option<NextFrame>,
    pub carousel_timeout: Timer,
    carousel_last_time: Option<f64>,
    pub karaoke_frame: Option<NextFrame>,
    pub karaoke_last_time: f64,
    pub lyrics_rx: Option<mpsc::Receiver<Option<TrackLyrics>>>,
    pub carousel_target: Option<(usize, Track)>,
    pub carousel_artwork: Option<PathBuf>,
}

#[derive(Clone, PartialEq, Eq)]
struct PlayerGlowKey {
    bg_outer: [u32; 4],
    accent: [u32; 4],
    track_id: Option<String>,
    derived_avg: Option<String>,
    derived_mini: Option<String>,
}

struct PlayerSyncCache {
    np_uid: WidgetUid,
    glow_key: Option<PlayerGlowKey>,
    quality_dot: Option<[u32; 4]>,
    devices_dot: Option<[u32; 4]>,
}

std::thread_local! {
    static PLAYER_SYNC_CACHE: std::cell::RefCell<Option<PlayerSyncCache>> =
        const { std::cell::RefCell::new(None) };
}

fn vec4_bits(v: Vec4f) -> [u32; 4] {
    [v.x.to_bits(), v.y.to_bits(), v.z.to_bits(), v.w.to_bits()]
}

fn make_glow_key(palette: &ThemePalette, track: Option<&Track>) -> PlayerGlowKey {
    let (track_id, derived_avg, derived_mini) = match track {
        Some(tr) => (
            Some(tr.id.clone()),
            tr.derived_colors.as_ref().and_then(|dc| dc.average.clone()),
            tr.derived_colors
                .as_ref()
                .and_then(|dc| dc.mini_player.clone()),
        ),
        None => (None, None, None),
    };
    PlayerGlowKey {
        bg_outer: vec4_bits(palette.bg_outer),
        accent: vec4_bits(palette.accent_primary),
        track_id,
        derived_avg,
        derived_mini,
    }
}

fn glow_matches_cache(np_uid: WidgetUid, palette: &ThemePalette, track: Option<&Track>) -> bool {
    let bg_outer = vec4_bits(palette.bg_outer);
    let accent = vec4_bits(palette.accent_primary);
    let (tid, avg, mini) = match track {
        Some(tr) => (
            Some(tr.id.as_str()),
            tr.derived_colors.as_ref().and_then(|dc| dc.average.as_deref()),
            tr.derived_colors
                .as_ref()
                .and_then(|dc| dc.mini_player.as_deref()),
        ),
        None => (None, None, None),
    };
    PLAYER_SYNC_CACHE.with(|cell| {
        let cache = cell.borrow();
        let Some(entry) = cache.as_ref() else {
            return false;
        };
        if entry.np_uid != np_uid {
            return false;
        }
        let Some(key) = entry.glow_key.as_ref() else {
            return false;
        };
        key.bg_outer == bg_outer
            && key.accent == accent
            && key.track_id.as_deref() == tid
            && key.derived_avg.as_deref() == avg
            && key.derived_mini.as_deref() == mini
    })
}

fn record_glow_cache(np_uid: WidgetUid, key: PlayerGlowKey) {
    PLAYER_SYNC_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        match cache.as_mut() {
            Some(entry) if entry.np_uid == np_uid => {
                entry.glow_key = Some(key);
            }
            _ => {
                *cache = Some(PlayerSyncCache {
                    np_uid,
                    glow_key: Some(key),
                    quality_dot: None,
                    devices_dot: None,
                });
            }
        }
    });
}

fn update_quality_dot_if_changed(cx: &mut Cx, ui: &WidgetRef, np_uid: WidgetUid, color: Vec4f) {
    let bits = vec4_bits(color);
    let changed = PLAYER_SYNC_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        match cache.as_mut() {
            Some(entry) if entry.np_uid == np_uid => {
                if entry.quality_dot == Some(bits) {
                    false
                } else {
                    entry.quality_dot = Some(bits);
                    true
                }
            }
            _ => {
                *cache = Some(PlayerSyncCache {
                    np_uid,
                    glow_key: None,
                    quality_dot: Some(bits),
                    devices_dot: None,
                });
                true
            }
        }
    });
    if changed {
        tint(cx, ui.widget(cx, ids!(np_quality_dot)), color);
    }
}

fn update_devices_dots_if_changed(cx: &mut Cx, ui: &WidgetRef, np_uid: WidgetUid, color: Vec4f) {
    let bits = vec4_bits(color);
    let changed = PLAYER_SYNC_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        match cache.as_mut() {
            Some(entry) if entry.np_uid == np_uid => {
                if entry.devices_dot == Some(bits) {
                    false
                } else {
                    entry.devices_dot = Some(bits);
                    true
                }
            }
            _ => {
                *cache = Some(PlayerSyncCache {
                    np_uid,
                    glow_key: None,
                    quality_dot: None,
                    devices_dot: Some(bits),
                });
                true
            }
        }
    });
    if changed {
        tint(cx, ui.widget(cx, ids!(mini_devices_dot)), color);
        tint(cx, ui.widget(cx, ids!(np_devices_dot)), color);
    }
}

fn sync_glow_for_reveal(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    if !crate::screens::is_liquid_glass(ui, cx) {
        return;
    }
    let np_uid = ui.widget(cx, ids!(now_playing_overlay)).widget_uid();
    let track_opt = if let Some(core) = runtime::get_core() {
        let st = core.state.read();
        if glow_matches_cache(np_uid, palette, st.current_track.as_ref()) {
            None
        } else {
            Some(st.current_track.clone())
        }
    } else if glow_matches_cache(np_uid, palette, None) {
        None
    } else {
        Some(None)
    };
    if let Some(tr) = track_opt {
        apply_glow(ui, cx, palette, tr.as_ref());
    }
}

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    set_type_default() do #(DrawLyricsVRail::script_shader(vm)){
        ..mod.draw.DrawQuad
        progress: 0.0
        track_bg: #xffffff18
        accent: #xff6b2c
        ivory: #xf3efe8
        pixel: fn() {
            let sdf = Sdf2d.viewport(self.pos * self.rect_size)
            let w = self.rect_size.x
            let h = self.rect_size.y
            let pad = 12.0
            let track_h = max(h - pad * 2.0, 1.0)
            let cx = w * 0.5
            let p = clamp(self.progress, 0.0, 1.0)

            sdf.box(cx - 1.0, pad, 2.0, track_h, 0.5)
            sdf.fill(self.track_bg)

            let fill_h = track_h * p
            if fill_h > 1.0 {
                sdf.box(cx - 1.0, pad, 2.0, fill_h, 0.5)
                sdf.fill(self.accent)
            }

            let dy = pad + fill_h
            sdf.box(cx - 4.0, dy - 4.0, 8.0, 8.0, 2.0)
            sdf.fill(self.accent)
            sdf.box(cx - 2.5, dy - 2.5, 5.0, 5.0, 1.25)
            sdf.fill(self.ivory)

            return sdf.result
        }
    }

    mod.widgets.LyricsVRailBase = #(LyricsVRail::register_widget(vm))
    mod.widgets.LyricsVRail = set_type_default() do mod.widgets.LyricsVRailBase{
        width: 10
        height: Fill
    }

    mod.widgets.IconDevices = mod.widgets.TintVector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 5h12a2 2 0 0 1 2 2v3M4 5v11h5M13 10h7a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1h-7a1 1 0 0 1-1-1v-9a1 1 0 0 1 1-1zM16.5 18.5h0.01"
            fill: false stroke: #xf3efe8 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }

    mod.widgets.MiniPlayerView = RoundedView{
        new_batch: true
        visible: false
        width: Fill height: 54
        margin: 0
        flow: Overlay
        draw_bg.color: #x08080a
        draw_bg.border_radius: 0.0
        draw_bg.border_size: 0.0
        draw_bg.border_color: #x00000000

        mini_progress := mod.widgets.MiniProgressBar{
            width: Fill height: 2
        }

        View{
            width: Fill height: Fill
            padding: Inset{left: 16 right: 4 top: 2}
            flow: Right spacing: 0
            align: Align{y: 0.5}

            mini_open_hit := View{
                width: Fill height: Fill flow: Overlay clip_x: true
                mini_current := MiniCard{}
                mini_neighbor := MiniCard{visible: false}
                row_pad := mod.widgets.TouchPad{pull_player: true swipe_tracks: true}
            }
            btn_mini_devices := TabItem{
                width: 40 height: 48
                View{
                    width: Fit height: Fit flow: Right spacing: 2 align: Center
                    mod.widgets.IconDevices{ width: 18 height: 18 }
                    mini_devices_dot := RoundedView{
                        visible: false
                        width: 5 height: 5
                        draw_bg.color: #xff6b2c
                        draw_bg.border_radius: 1.25
                    }
                }
                press_pad := mod.widgets.TouchPad{ a11y_name: "Устройства Noctune Connect" }
            }
            btn_mini_like := TabItem{
                width: 40 height: 48
                liked := View{visible: false width: Fit height: Fit IconHeartFilled{}}
                unliked := View{width: Fit height: Fit IconHeartOutline{}}
                press_pad := mod.widgets.TouchPad{ a11y_name: "Отметить трек сердечком" }
            }
            btn_mini_play := View{
                flow: Overlay
                width: 40 height: 48
                align: Center
                show_bg: true
                cursor: MouseCursor.Hand
                draw_bg.color: #x00000000
                mini_ico_play := View{ visible: true width: Fit height: Fit IconPlayWhite{} }
                mini_ico_pause := View{ visible: false width: Fit height: Fit IconPauseWhite{} }
                press_pad := mod.widgets.TouchPad{ a11y_name: "Воспроизведение или пауза" }
            }
            btn_mini_next := View{
                flow: Overlay
                width: 40 height: 48
                align: Center
                show_bg: true
                cursor: MouseCursor.Hand
                draw_bg.color: #x00000000
                IconNext{}
                press_pad := mod.widgets.TouchPad{ a11y_name: "Следующий трек" }
            }
        }
    }

    mod.widgets.NowPlayingResponsiveBase = #(NowPlayingOverlay::register_widget(vm))
    mod.widgets.NowPlayingResponsive = set_type_default() do mod.widgets.NowPlayingResponsiveBase{
        width: Fill height: Fill
        flow: Down spacing: 4
        padding: Inset{
            top: mod.widgets.SAFE_INSET_PAD_TOP + 2.0
            right: mod.widgets.SAFE_INSET_PAD_RIGHT + 24.0
            bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 4.0
            left: mod.widgets.SAFE_INSET_PAD_LEFT + 24.0
        }

        // >= 48dp drag handle touch height with 32x3 pill (hidden in M3 lyrics mode)
        drag_handle := View{
            width: Fill height: 48 flow: Overlay
            align: Align{x: 0.5 y: 0.45}
            handle_pad := mod.widgets.TouchPad{pull_player: true a11y_name: "Свернуть плеер"}
            RoundedView{ width: 32 height: 3 draw_bg.color: #xffffff4d draw_bg.border_radius: 0.75 }
        }

        // M2 Top controls bar (hidden in M3 lyrics mode)
        np_top_bar := View{
            width: Fill height: 48
            flow: Right spacing: 4
            align: Align{y: 0.5}
            btn_np_close := View{
                flow: Overlay
                width: 48 height: 48
                align: Center
                show_bg: true
                cursor: MouseCursor.Hand
                draw_bg.color: #x00000000
                IconChevronDown{width: 22 height: 22}
                press_pad := mod.widgets.TouchPad{ a11y_name: "Свернуть плеер" }
            }
            View{
                width: Fill height: 48
                padding: Inset{left: 4 right: 4}
                align: Center
                clip_x: true
                np_quality_pill := TabItem{
                    width: Fit height: 48
                    pill := View{
                        width: Fit height: 24
                        padding: Inset{left: 6 right: 6}
                        flow: Right spacing: 6
                        align: Center
                        np_quality_dot := RoundedView{
                            width: 5 height: 5
                            draw_bg.color: #x38d9a9
                            draw_bg.border_radius: 1.25
                        }
                        np_quality_label := Label{
                            width: Fit padding: 0
                            max_lines: 1 text_overflow: Ellipsis
                            text: "FLAC"
                            draw_text.color: #x9c9891
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                    }
                    press_pad := mod.widgets.TouchPad{ width: Fill height: Fill a11y_name: "Источник и версии с YouTube" }
                }
            }
            np_eq := TabItem{
                width: 48 height: 48
                View{
                    width: Fit height: Fit
                    flow: Right spacing: 5 align: Center
                    label := Label{
                        padding: 0
                        text: "EQ"
                        draw_text.color: #xf3efe8
                        draw_text.text_style: theme.font_code{font_size: 8.75}
                    }
                    np_eq_dot := RoundedView{
                        visible: false
                        width: 4 height: 4
                        draw_bg.color: #xff6b2c
                        draw_bg.border_radius: 1.0
                    }
                }
                press_pad := mod.widgets.TouchPad{ a11y_name: "Эквалайзер" }
            }
            btn_np_devices := TabItem{
                width: 48 height: 48
                View{
                    width: Fit height: Fit flow: Right spacing: 3 align: Center
                    mod.widgets.IconDevices{ width: 20 height: 20 }
                    np_devices_dot := RoundedView{
                        visible: false
                        width: 5 height: 5
                        draw_bg.color: #xff6b2c
                        draw_bg.border_radius: 1.25
                    }
                }
                press_pad := mod.widgets.TouchPad{ a11y_name: "Устройства Noctune Connect" }
            }
            btn_np_more := HeaderIcon{
                show_bg: true draw_bg.color: #x00000000
                IconMoreDots{width: 20 height: 20}
                press_pad.a11y_name: "Действия с треком"
            }
        }

        np_remote_banner := RoundedView{
            visible: false
            width: Fill height: 48
            padding: Inset{left: 12 right: 4}
            flow: Right spacing: 8 align: Align{y: 0.5}
            draw_bg.color: #x18181c
            draw_bg.border_radius: 8.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #xff6b2c55
            np_remote_dot := RoundedView{
                width: 6 height: 6
                draw_bg.color: #xff6b2c
                draw_bg.border_radius: 1.5
            }
            np_remote_label := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf3efe8
                draw_text.text_style: theme.font_regular{font_size: 9.25}
            }
            btn_np_listen_here := TabItem{
                width: Fit height: 48
                content := View{
                    width: Fit height: Fill
                    padding: Inset{left: 10 right: 10}
                    align: Center
                    label := Label{
                        padding: 0
                        max_lines: 1 text_overflow: Ellipsis
                        text: "Слушать здесь"
                        draw_text.color: #xff6b2c
                        draw_text.text_style: theme.font_bold{font_size: 9.25}
                    }
                }
                press_pad := mod.widgets.TouchPad{ width: Fill height: Fill a11y_name: "Слушать здесь" }
            }
        }

        // M3 Compact lyrics header (visible only in lyrics_open mode)
        lyrics_header := View{
            visible: false
            width: Fill height: 58
            flow: Right spacing: 10
            align: Align{y: 0.5}

            lyrics_cover_wrap := RoundedView{
                width: 40 height: 40 flow: Overlay align: Center padding: 0
                draw_bg.color: #x111114
                draw_bg.border_radius: 2.0
                draw_bg.border_size: 0.0
                draw_bg.border_color: #x00000000
                lyrics_cover_placeholder := View{
                    visible: true width: Fit height: Fit
                    mod.widgets.Record{ width: 28 height: 28 }
                }
                lyrics_cover := Image{
                    visible: false
                    width: Fill height: Fill
                    fit: ImageFit.CropToFill
                    draw_bg.border_radius: 2.0
                }
            }
            View{
                width: Fill height: Fit
                flow: Down spacing: 2
                btn_lyrics_title := View{
                    width: Fill height: 28
                    flow: Overlay
                    align: Align{y: 0.5}
                    cursor: MouseCursor.Hand
                    lyrics_title := Label{
                        width: Fill padding: 0
                        max_lines: 1 text_overflow: Ellipsis
                        text: ""
                        draw_text.color: #xf3efe8
                        draw_text.text_style: theme.font_bold{font_size: 11.25}
                    }
                    press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Открыть альбом трека" }
                }
                btn_lyrics_artist := View{
                    width: Fill height: 26
                    flow: Overlay
                    align: Align{y: 0.5}
                    cursor: MouseCursor.Hand
                    lyrics_artist := Label{
                        width: Fill padding: 0
                        max_lines: 1 text_overflow: Ellipsis
                        text: ""
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_regular{font_size: 9.0}
                    }
                    press_pad := mod.widgets.TouchPad{ width: Fill height: Fill radius: 6.0 a11y_name: "Открыть артиста" }
                }
            }
            btn_lyrics_offset := TabItem{
                width: Fit height: 48
                View{
                    width: Fit height: Fit
                    padding: Inset{left: 6 right: 4}
                    align: Center
                    lyrics_offset_label := Label{
                        padding: 0
                        text: "СДВИГ 0ms"
                        draw_text.color: #x9c9891
                        draw_text.text_style: theme.font_code{font_size: 8.25}
                    }
                }
                press_pad := mod.widgets.TouchPad{ a11y_name: "Сдвиг текста" }
            }
            btn_lyrics_close := HeaderIcon{
                width: 48 height: 48
                IconClose{ width: 18 height: 18 }
                press_pad.a11y_name: "Закрыть текст"
            }
        }

        // Responsive body: vertical stack in portrait, two columns in compact/landscape
        np_body := View{
            width: Fill height: Fill
            flow: Down spacing: 8

            np_stage_wrap := mod.widgets.RouteStage{
                width: Fill height: Fill
                flow: Overlay
                clip_x: true clip_y: true
                edge_zone_dp: 0.0
                allow_full_width_swipe: true

                np_cover_stage := RoundedView{
                    flow: Overlay
                    visible: true
                    width: Fill height: Fill
                    draw_bg.color: #x00000000
                    draw_bg.border_radius: 4.0
                    draw_bg.border_size: 0.0
                    draw_bg.border_color: #x00000000
                    align: Center
                    clip_x: true
                    art_current := View{
                        width: Fill height: Fill flow: Overlay align: Center
                        ArtCard{}
                    }
                    art_neighbor := View{
                        visible: false width: Fill height: Fill flow: Overlay align: Center
                        ArtCard{}
                    }
                    press_pad := mod.widgets.TouchPad{pull_player: true swipe_tracks: true}
                }

                np_lyrics_stage := View{
                    visible: false
                    width: Fill height: Fill
                    flow: Overlay

                    View{
                        width: Fill height: Fill
                        flow: Right spacing: 10
                        lyrics_list := mod.widgets.LyricsList{ width: Fill height: Fill }
                        lyrics_v_rail := mod.widgets.LyricsVRail{}
                    }

                    View{
                        width: Fill height: Fill
                        align: Align{x: 0.5 y: 1.0}
                        padding: Inset{bottom: 6}
                        flow: Down spacing: 6

                        lyrics_return := TabItem{
                            visible: false
                            width: Fit height: 48
                            pill := RoundedView{
                                width: Fit height: 34
                                padding: Inset{left: 14 right: 14}
                                flow: Right spacing: 6 align: Center
                                draw_bg.color: #x18181c
                                draw_bg.border_radius: 8.5
                                draw_bg.border_size: 0.0
                                draw_bg.border_color: #x00000000
                                IconArrowUp{ width: 14 height: 14 }
                                label := Label{
                                    padding: 0
                                    text: "К текущей строке"
                                    draw_text.color: #xf3efe8
                                    draw_text.text_style: theme.font_regular{font_size: 9.0}
                                }
                            }
                            press_pad := mod.widgets.TouchPad{ width: Fill height: Fill a11y_name: "К текущей строке" }
                        }

                        lyrics_retry := MatteBtn{
                            visible: false
                            height: 48
                            content.label.text: "Повторить"
                            press_pad.a11y_name: "Повторить загрузку текста"
                        }
                    }
                }
            }

            np_controls_col := View{
                width: Fill height: Fit
                flow: Down spacing: 8

                // Track Title + Artist + Offline + Heart (hidden in M3 lyrics mode)
                np_track_header := View{
                    width: Fill height: Fit
                    flow: Right spacing: 2
                    align: Align{y: 0.5}
                    caption_clip := View{
                        width: Fill height: 112 flow: Overlay clip_x: true clip_y: true
                        align: Align{y: 0.5}
                        caption_current := CaptionCard{}
                        caption_neighbor := CaptionCard{visible: false}
                    }
                    btn_np_offline := TabItem{
                        width: 48 height: 48
                        np_off_idle := View{ visible: true width: Fit height: Fit IconDownload{width: 20 height: 20} }
                        np_off_saved := View{ visible: false width: Fit height: Fit IconDownloadMint{width: 20 height: 20} }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Сохранить для офлайна" }
                    }
                    btn_np_like := View{
                        flow: Overlay
                        width: 48 height: 48
                        align: Center
                        show_bg: true
                        cursor: MouseCursor.Hand
                        draw_bg.color: #x00000000
                        np_heart_off := View{ visible: true width: Fit height: Fit IconHeartOutline{width: 22 height: 22} }
                        np_heart_on := View{ visible: false width: Fit height: Fit IconHeartFilled{width: 22 height: 22} }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Отметить трек сердечком" }
                    }
                }

                // 46-bar sculpted waveform SeekBar + Timestamps (shared by M2 and M3)
                View{
                    width: Fill height: Fit
                    flow: Down spacing: 2
                    np_seek := SeekBar{ waveform: true height: 48.0 }
                    np_time_row := View{
                        width: Fill height: Fit
                        padding: Inset{left: 4 right: 4}
                        flow: Right align: Align{y: 0.5}
                        np_pos_label := Label{
                            width: Fit padding: 0 text: "0:00"
                            draw_text.color: #xff6b2c
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                        np_source_label := Label{
                            width: Fill padding: Inset{left: 8 right: 8}
                            align: Align{x: 0.5}
                            max_lines: 1 text_overflow: Ellipsis
                            text: ""
                            draw_text.color: #x8a8680
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                        np_dur_label := Label{
                            width: Fit padding: 0 text: "0:00"
                            draw_text.color: #x9c9891
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }
                    }
                }

                // Main Transport Controls (5 controls in M2, 3 controls in M3)
                np_transport_row := View{
                    width: Fill height: 68
                    flow: Right spacing: 0
                    align: Align{y: 0.5}

                    btn_np_shuffle := View{
                        flow: Overlay
                        width: Fill height: 48
                        align: Center
                        show_bg: true
                        cursor: MouseCursor.Hand
                        draw_bg.color: #x00000000
                        View{
                            width: Fit height: Fit flow: Down spacing: 4 align: Center
                            np_shuf_off := View{ visible: true width: Fit height: Fit IconShuffleOff{} }
                            np_shuf_on := View{ visible: false width: Fit height: Fit IconShuffleOn{} }
                            np_shuf_dot := RoundedView{
                                visible: false width: 4 height: 4
                                draw_bg.color: #xff6b2c draw_bg.border_radius: 1.0
                            }
                        }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Перемешивание" }
                    }
                    btn_np_prev := View{
                        flow: Overlay
                        width: Fill height: 50
                        align: Center
                        show_bg: true
                        cursor: MouseCursor.Hand
                        draw_bg.color: #x00000000
                        IconPrev{width: 26 height: 26}
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Предыдущий трек" }
                    }
                    btn_np_play := RoundedView{
                        flow: Overlay
                        width: 56 height: 56
                        align: Center
                        cursor: MouseCursor.Hand
                        draw_bg.color: #xf3efe8
                        draw_bg.border_radius: 14.0
                        draw_bg.border_size: 0.0
                        draw_bg.border_color: #x00000000
                        np_ico_play := View{
                            visible: true width: Fit height: Fit flow: Overlay
                            dark := View{ visible: true width: Fit height: Fit IconPlayDark{width: 24 height: 24} }
                            light := View{ visible: false width: Fit height: Fit IconPlayWhite{width: 24 height: 24} }
                        }
                        np_ico_pause := View{
                            visible: false width: Fit height: Fit flow: Overlay
                            dark := View{ visible: true width: Fit height: Fit IconPauseDark{width: 24 height: 24} }
                            light := View{ visible: false width: Fit height: Fit IconPauseWhite{width: 24 height: 24} }
                        }
                        press_pad := mod.widgets.TouchPad{ radius: 14.0 a11y_name: "Воспроизведение или пауза" }
                    }
                    btn_np_next := View{
                        flow: Overlay
                        width: Fill height: 50
                        align: Center
                        show_bg: true
                        cursor: MouseCursor.Hand
                        draw_bg.color: #x00000000
                        IconNext{width: 26 height: 26}
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Следующий трек" }
                    }
                    btn_np_repeat := View{
                        flow: Overlay
                        width: Fill height: 48
                        align: Center
                        show_bg: true
                        cursor: MouseCursor.Hand
                        draw_bg.color: #x00000000
                        View{
                            width: Fit height: Fit flow: Down spacing: 4 align: Center
                            np_rep_off := View{ visible: true width: Fit height: Fit IconRepeatOff{} }
                            np_rep_on := View{ visible: false width: Fit height: Fit IconRepeatOn{} }
                            np_rep_dot := RoundedView{
                                visible: false width: 4 height: 4
                                draw_bg.color: #xff6b2c draw_bg.border_radius: 1.0
                            }
                        }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Повтор" }
                    }
                }
            }
        }

        np_rail := mod.widgets.PlayerRail{}
    }

    mod.widgets.NowPlayingOverlay = View{
        visible: false
        width: Fill height: Fill
        flow: Overlay
        show_bg: true
        draw_bg +: {
            bg_color: instance(#x08080a)
            glow_color: instance(#x1e120d)
            pixel: fn() {
                let uv = self.pos
                let d = length((uv - vec2(0.5, 0.22)) * vec2(1.0, 1.35))
                let glow = exp(-d * d * 2.6)
                let col = mix(self.bg_color.rgb, self.glow_color.rgb, glow * 0.65)
                return vec4(col.x, col.y, col.z, 1.0)
            }
        }
        mod.widgets.NowPlayingResponsive{}
    }
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawLyricsVRail {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    progress: f32,
    #[live]
    track_bg: Vec4f,
    #[live]
    accent: Vec4f,
    #[live]
    ivory: Vec4f,
}

#[derive(Script, ScriptHook, Widget)]
pub struct LyricsVRail {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawLyricsVRail,
    #[rust]
    area: Area,
}

impl Widget for LyricsVRail {
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        let (palette, progress) = {
            let snap = render_snapshot().read();
            let p = match (&snap.lyrics, snap.active_line) {
                (Some(lyrics), Some(act)) if lyrics.synced && lyrics.lines.len() > 1 => {
                    act as f32 / (lyrics.lines.len() - 1) as f32
                }
                _ => snap.progress_frac,
            };
            (snap.palette, p.clamp(0.0, 1.0))
        };
        self.draw_bg.progress = progress;
        self.draw_bg.track_bg = srgba(0xffffff, 0.10);
        self.draw_bg.accent = palette.accent_primary;
        self.draw_bg.ivory = palette.ivory;

        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        if rect.size.x > 0.0 && rect.size.y > 0.0 {
            self.draw_bg.draw_abs(cx, rect);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

#[derive(Script, Widget)]
pub struct NowPlayingOverlay {
    #[deref]
    view: View,
    #[rust]
    compact: Option<bool>,
    #[rust]
    width_tier: Option<u8>,
    #[rust]
    portrait_bottom_pad: Option<f64>,
    #[rust]
    base_left_pad: Option<f64>,
    #[rust]
    base_right_pad: Option<f64>,
    #[rust]
    base_gutter: Option<f64>,
}

impl ScriptHook for NowPlayingOverlay {
    fn on_after_apply(
        &mut self,
        _vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        if apply.is_reload() {
            self.compact = None;
            self.width_tier = None;
            self.portrait_bottom_pad = None;
            self.base_left_pad = None;
            self.base_right_pad = None;
            self.base_gutter = None;
        }
    }
}

impl NowPlayingOverlay {
    fn apply_responsive_layout(&mut self, cx: &mut Cx, compact: bool, width: f64) {
        let narrow = width > 0.0 && width < 380.0;
        let ultra_narrow = width > 0.0 && width < 350.0;
        let base_bottom = *self
            .portrait_bottom_pad
            .get_or_insert(self.view.layout.padding.bottom);
        let base_left = *self.base_left_pad.get_or_insert_with(|| {
            let inset = cx.display_context.safe_area_insets.left;
            if inset.is_finite() {
                inset.max(0.0)
            } else {
                0.0
            }
        });
        let base_right = *self.base_right_pad.get_or_insert_with(|| {
            let inset = cx.display_context.safe_area_insets.right;
            if inset.is_finite() {
                inset.max(0.0)
            } else {
                0.0
            }
        });
        let base_gutter = *self.base_gutter.get_or_insert_with(|| {
            let derived = self.view.layout.padding.left - base_left;
            if derived.is_finite() && derived > 0.0 {
                derived
            } else {
                24.0
            }
        });
        let gutter = if narrow {
            base_gutter.min(16.0)
        } else {
            base_gutter
        };
        self.view.layout.padding.left = base_left + gutter;
        self.view.layout.padding.right = base_right + gutter;
        self.view.layout.spacing = if compact { 2.0 } else { 4.0 };
        self.view.layout.padding.bottom = if compact {
            (base_bottom - 2.0).max(2.0)
        } else {
            base_bottom
        };
        if let Some(mut handle) = self.view.view(cx, ids!(drag_handle)).borrow_mut() {
            handle.walk.height = Size::Fixed(if compact { 28.0 } else { 48.0 });
        }
        if let Some(mut top_bar) = self.view.view(cx, ids!(np_top_bar)).borrow_mut() {
            top_bar.walk.height = Size::Fixed(48.0);
        }
        if let Some(mut body) = self.view.view(cx, ids!(np_body)).borrow_mut() {
            if compact {
                body.layout.flow = Flow::Right {
                    row_align: makepad_widgets::makepad_draw::turtle::RowAlign::Center,
                    wrap: false,
                };
                body.layout.spacing = 16.0;
            } else {
                body.layout.flow = Flow::Down;
                body.layout.spacing = 8.0;
            }
        }
        if let Some(mut controls) = self.view.view(cx, ids!(np_controls_col)).borrow_mut() {
            controls.layout.spacing = if compact { 4.0 } else { 8.0 };
        }
        if let Some(mut transport) = self.view.view(cx, ids!(np_transport_row)).borrow_mut() {
            transport.walk.height = Size::Fixed(if compact { 56.0 } else { 68.0 });
        }
        if let Some(mut caption) = self.view.view(cx, ids!(caption_clip)).borrow_mut() {
            caption.walk.height = Size::Fixed(if compact {
                96.0
            } else if ultra_narrow {
                98.0
            } else if narrow {
                102.0
            } else {
                112.0
            });
        }
        let title_size = if compact {
            14.0
        } else if ultra_narrow {
            14.0
        } else if narrow {
            15.0
        } else {
            18.0
        };
        for id in [
            ids!(caption_current.np_title) as &[LiveId],
            ids!(caption_neighbor.np_title),
        ] {
            if let Some(mut lbl) = self.view.label(cx, id).borrow_mut() {
                lbl.draw_text.text_style.font_size = title_size;
            }
        }
        // In LiquidGlass narrow viewports (e.g. 320x568), compact the right Clear capsule children
        // to 38dp width (preserving 48dp touch height) so `np_quality_pill` never crushes to zero.
        let right_pill = self.view.widget(cx, ids!(np_pill_actions));
        if right_pill.widget_uid() != WidgetUid(0) {
            let item_w = if ultra_narrow { 38.0 } else { 48.0 };
            for btn_id in [
                ids!(np_eq) as &[LiveId],
                ids!(btn_np_devices),
                ids!(btn_np_more),
            ] {
                if let Some(mut v) = right_pill.view(cx, btn_id).borrow_mut() {
                    v.walk.width = Size::Fixed(item_w);
                }
            }
            if let Some(mut qpill) = self.view.view(cx, ids!(np_pill_quality.pill)).borrow_mut() {
                let hpad = if ultra_narrow { 8.0 } else { 12.0 };
                qpill.layout.padding.left = hpad;
                qpill.layout.padding.right = hpad;
            }
            right_pill.redraw(cx);
        }
        self.view.redraw(cx);
    }
}

impl Widget for NowPlayingOverlay {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let rect = cx.peek_walk_turtle(walk);
        if rect.size.x.is_finite() && rect.size.y.is_finite() && rect.size.y > 0.0 {
            let compact = is_compact_layout(rect.size.x, rect.size.y);
            let tier = if rect.size.x > 0.0 && rect.size.x < 350.0 {
                0
            } else if rect.size.x > 0.0 && rect.size.x < 380.0 {
                1
            } else {
                2
            };
            if self.compact != Some(compact) || self.width_tier != Some(tier) {
                self.compact = Some(compact);
                self.width_tier = Some(tier);
                self.apply_responsive_layout(cx, compact, rect.size.x);
            }
        }
        self.view.draw_walk(cx, scope, walk)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

pub(crate) fn format_np_quality(badge: &str) -> String {
    let trimmed = badge.trim();
    if trimmed.is_empty() {
        return "Аудио".to_owned();
    }
    let clean = trimmed
        .strip_prefix("MANIFEST · ")
        .or_else(|| trimmed.strip_prefix("LOCAL · "))
        .or_else(|| trimmed.strip_prefix("CACHED · "))
        .unwrap_or(trimmed);
    if clean.starts_with("FLAC ") && clean.ends_with('k') {
        clean.trim_end_matches('k').to_owned()
    } else {
        clean.to_owned()
    }
}

pub(crate) fn format_np_quality_pill(st: &PlayerUiState) -> (String, bool, bool) {
    let base_qual = if st.quality_badge.is_empty() {
        "Аудио".to_owned()
    } else {
        format_np_quality(&st.quality_badge)
    };
    let unc_badge = st
        .current_track_uncensor_badge
        .as_deref()
        .filter(|b| !b.trim().is_empty());
    let is_local_unc = unc_badge.is_some_and(|b| b.eq_ignore_ascii_case("LOCAL"));
    let is_yt = st.current_playback_origin.is_youtube()
        || st.current_track.as_ref().is_some_and(|t| t.is_youtube())
        || unc_badge.is_some_and(|b| b.to_ascii_uppercase().contains("YT"));
    let origin_badge = if st.current_playback_origin.is_youtube() {
        Some(crate::uncensor_ui::uncensor_source_badge(
            st.current_playback_origin.badge(),
        ))
    } else if st.current_track.as_ref().is_some_and(|t| t.is_youtube()) {
        Some("YT")
    } else {
        None
    };

    let text = match unc_badge {
        Some(b) => {
            let compact = crate::uncensor_ui::uncensor_compact_pill_tag(b);
            if base_qual.eq_ignore_ascii_case(compact)
                || base_qual.eq_ignore_ascii_case("MANIFEST")
                || base_qual.eq_ignore_ascii_case("LOCAL")
                || base_qual == "Аудио"
            {
                crate::uncensor_ui::uncensor_short_badge(b).to_owned()
            } else {
                format!("{base_qual} · {compact}")
            }
        }
        None => match origin_badge {
            Some(ob) => {
                if base_qual == "Аудио" || base_qual.eq_ignore_ascii_case(ob) {
                    ob.to_owned()
                } else if base_qual.to_ascii_uppercase().contains("YT") {
                    if ob != "YT" && !base_qual.to_ascii_uppercase().contains(ob) {
                        format!("{ob} · {}", base_qual.trim_start_matches("YT · "))
                    } else {
                        base_qual.clone()
                    }
                } else {
                    format!("{ob} · {base_qual}")
                }
            }
            None => base_qual.clone(),
        },
    };

    let is_mint = !is_yt && (base_qual.to_ascii_uppercase().contains("FLAC") || is_local_unc);
    let is_accent = is_yt || (unc_badge.is_some() && !is_local_unc);
    (text, is_mint, is_accent)
}

pub fn format_np_source(st: &PlayerUiState, saved: bool) -> String {
    let mut parts: Vec<&'static str> = Vec::with_capacity(4);
    let is_yt_wave = st.wave_active && st.settings.effective_provider_mode().is_youtube_only();
    if st.wave_generative_active {
        parts.push("НЕЙРОМУЗЫКА");
    } else if is_yt_wave {
        parts.push("ВОЛНА YT");
    } else if st.wave_active {
        parts.push("МОЯ ВОЛНА");
    } else if st.jam.role != JamRole::Off {
        parts.push("NOCTUNE JAM");
    } else if st.dj_mixing {
        parts.push("DJ-СЕТ");
    }
    if saved {
        parts.push("СКАЧАНО");
    }
    if let Some(badge) = st
        .current_track_uncensor_badge
        .as_deref()
        .filter(|b| !b.trim().is_empty())
    {
        parts.push(crate::uncensor_ui::uncensor_source_badge(badge));
    } else if st.current_playback_origin.is_youtube() {
        if !(is_yt_wave && matches!(st.current_playback_origin, noctune_core::PlaybackOrigin::Yt)) {
            parts.push(crate::uncensor_ui::uncensor_source_badge(
                st.current_playback_origin.badge(),
            ));
        }
    } else if st.current_track.as_ref().is_some_and(|t| t.is_youtube()) && !is_yt_wave {
        parts.push("YOUTUBE");
    }
    parts.join(" · ")
}

fn translate_x(cx: &mut Cx, view: WidgetRef, x: f64) {
    let mut walk = view.walk(cx);
    walk.margin.left = x;
    walk.margin.right = -x;
    view.as_view().set_walk(cx, walk);
}

fn adjacent_track_index(st: &PlayerUiState, next: bool) -> Option<usize> {
    carousel_neighbor(
        st.queue.len(),
        st.queue_index,
        next,
        st.repeat == RepeatMode::Playlist,
        |i| !PlayerCore::is_track_blocked_in_state(st, &st.queue[i]),
    )
}

fn skip_track(next: bool, source_rev: u64, source_idx: usize, source_id: String, target: Option<usize>) {
    let Some(core) = runtime::get_core() else {
        return;
    };
    runtime::spawn(async move {
        {
            let st = core.state.read();
            if st.jam.role == JamRole::Guest
                || st.queue_revision != source_rev
                || st.queue_index != source_idx
                || st.current_track.as_ref().map(|t| &t.id) != Some(&source_id)
                || adjacent_track_index(&st, next) != target
            {
                return;
            }
        }
        if next || target.is_some() {
            core.mobile_skip(next, false).await;
        }
        runtime::notify_ui();
    });
}

fn place_cards(ui: &WidgetRef, cx: &mut Cx, carousel: &CarouselMotion) {
    let x = carousel.offset;
    let has_target = carousel.target_index.is_some();
    let mut pair = |front, back, width: f64| {
        let card = ui.widget(cx, front);
        translate_x(cx, card, x * width);
        let peek = ui.widget(cx, back);
        peek.set_visible(cx, has_target && x != 0.0);
        if has_target {
            translate_x(cx, peek, (x - carousel.dir) * width);
        }
    };
    if carousel.full {
        // Translate full-width Views, since ArtCard measures a centered square
        // and cannot be moved through the generic ViewRef API itself.
        pair(ids!(art_current), ids!(art_neighbor), carousel.width);
        pair(
            ids!(caption_current),
            ids!(caption_neighbor),
            carousel.caption_width,
        );
    } else {
        pair(ids!(mini_current), ids!(mini_neighbor), carousel.width);
    }
}

pub(crate) fn clear_carousel(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut PlayerDriver,
) {
    if let Some(mut carousel) = state.carousel.take() {
        carousel.offset = 0.0;
        place_cards(ui, cx, &carousel);
    }
    ui.image(cx, ids!(art_neighbor.np_cover)).set_texture(cx, None);
    ui.image(cx, ids!(mini_neighbor.cover_wrap.mini_cover))
        .set_texture(cx, None);
    driver.carousel_frame = None;
    driver.carousel_last_time = None;
    if !driver.carousel_timeout.is_empty() {
        cx.stop_timer(driver.carousel_timeout);
        driver.carousel_timeout = Timer::empty();
    }
    driver.carousel_target = None;
    driver.carousel_artwork = None;
}

pub(crate) fn preview_cover(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    driver: &mut PlayerDriver,
) {
    let Some(carousel) = &state.carousel else {
        return;
    };
    let Some((_, track)) = &driver.carousel_target else {
        return;
    };
    if driver.carousel_artwork.is_some() {
        return;
    }
    let id = if carousel.full {
        ids!(art_neighbor.np_cover) as &[LiveId]
    } else {
        ids!(mini_neighbor.cover_wrap.mini_cover)
    };
    let path = track
        .cover_url(300)
        .and_then(|u| visible_cover(&u))
        .or_else(|| {
            let snap = render_snapshot().read();
            track
                .cover_url(400)
                .and_then(|u| snap.cover_paths.get(&u).cloned())
                .or_else(|| {
                    track
                        .cover_url(200)
                        .and_then(|u| snap.cover_paths.get(&u).cloned())
                })
        });
    let image = ui.image(cx, id);
    if let Some(p) = path {
        if image.load_image_file_in_background(cx, &p).is_ok() {
            driver.carousel_artwork = Some(p);
        }
    }
    let has_art = driver.carousel_artwork.is_some();
    ui.widget(cx, id).set_visible(cx, has_art);
    if carousel.full {
        ui.view(cx, ids!(art_neighbor.np_placeholder))
            .set_visible(cx, !has_art);
    } else {
        ui.view(cx, ids!(mini_neighbor.cover_wrap.placeholder))
            .set_visible(cx, !has_art);
    }
}

pub(crate) fn check_carousel(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut PlayerDriver,
    core: Option<&PlayerCore>,
) {
    let Some(carousel) = &state.carousel else {
        return;
    };
    let should_clear = match core {
        None => true,
        Some(core) => {
            let st = core.state.read();
            carousel.should_clear(
                st.queue_revision,
                st.queue_index,
                st.current_track.as_ref().map(|t| t.id.as_str()),
                st.jam.role == JamRole::Guest,
            )
        }
    };
    if should_clear {
        clear_carousel(ui, cx, state, driver);
    }
}

fn begin_swipe(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut PlayerDriver,
    next: bool,
    skip_preview: bool,
) {
    clear_carousel(ui, cx, state, driver);
    let full = state.now_playing_open;
    let stage = if full {
        ids!(np_cover_stage)
    } else {
        ids!(mini_open_hit)
    };
    let width = ui.widget(cx, stage).area().rect(cx).size.x;
    if width < 1.0 {
        return;
    }
    let Some(core) = runtime::get_core() else {
        return;
    };
    let st = core.state.read();
    let Some(current) = &st.current_track else {
        return;
    };
    if st.jam.role == JamRole::Guest {
        return;
    }
    let target = adjacent_track_index(&st, next).map(|i| (i, st.queue[i].clone()));
    let source_rev = st.queue_revision;
    let source_idx = st.queue_index;
    let source_id = current.id.clone();
    drop(st);

    if let Some((_, track)) = &target {
        let (title_id, artist_id) = if full {
            (
                ids!(caption_neighbor.np_title),
                ids!(caption_neighbor.np_artist),
            )
        } else {
            (
                ids!(mini_neighbor.mini_title),
                ids!(mini_neighbor.mini_artist),
            )
        };
        ui.label(cx, title_id)
            .set_text(cx, &track.display_title());
        ui.label(cx, artist_id)
            .set_text(cx, &track.artist_names());
        let img_id = if full {
            ids!(art_neighbor.np_cover) as &[LiveId]
        } else {
            ids!(mini_neighbor.cover_wrap.mini_cover)
        };
        ui.image(cx, img_id).set_texture(cx, None);
    }

    let caption_width = ui.widget(cx, ids!(caption_clip)).area().rect(cx).size.x;
    let target_index = target.as_ref().map(|(i, _)| *i);
    driver.carousel_target = target;
    driver.carousel_artwork = None;
    state.carousel = Some(CarouselMotion::new(
        full,
        next,
        width,
        caption_width,
        source_rev,
        source_idx,
        source_id,
        target_index,
    ));
    if !skip_preview {
        preview_cover(ui, cx, state, driver);
    }
}

pub(crate) fn track_gesture(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
    driver: &mut PlayerDriver,
) -> bool {
    let pad = if state.now_playing_open {
        ids!(np_cover_stage.press_pad)
    } else {
        ids!(mini_open_hit.row_pad)
    };
    let act = touch_action(ui.widget(cx, pad), actions);
    let (dx, vx, release) = match act {
        TouchAction::DragX { dx, vx } => (dx, vx, false),
        TouchAction::DropX { dx, vx } => (dx, vx, true),
        TouchAction::Left => (-64, -500.0, true),
        TouchAction::Right => (64, 500.0, true),
        _ => return false,
    };
    if state.carousel.as_ref().is_some_and(|c| c.is_locked()) {
        return true;
    }
    let reduce_motion = render_snapshot().read().reduce_motion;
    let next = dx < 0;
    if dx != 0
        && state
            .carousel
            .as_ref()
            .is_none_or(|c| next != (c.dir < 0.0))
    {
        begin_swipe(ui, cx, state, driver, next, release && reduce_motion);
    }
    let Some(carousel) = state.carousel.as_mut() else {
        return true;
    };
    let dx_f = f64::from(dx);
    if !release {
        carousel.drag(dx_f);
        place_cards(ui, cx, carousel);
        return true;
    }
    let commit = carousel_commit(dx_f, vx, carousel.width);
    let wave_active = runtime::get_core().is_some_and(|c| c.state.read().wave_active);
    let target = carousel.target_index;
    let source_rev = carousel.source_revision;
    let source_idx = carousel.source_index;
    let source_id = carousel.source_track_id.clone();

    if (reduce_motion || target.is_none()) && commit && (target.is_some() || (next && wave_active)) {
        skip_track(next, source_rev, source_idx, source_id, target);
        clear_carousel(ui, cx, state, driver);
        return true;
    }

    match carousel.begin_settle(commit, reduce_motion) {
        CarouselStep::Clear => {
            clear_carousel(ui, cx, state, driver);
        }
        CarouselStep::CommitSkip { to_next } => {
            skip_track(to_next, source_rev, source_idx, source_id, target);
            clear_carousel(ui, cx, state, driver);
        }
        CarouselStep::Active => {
            if !state.suspended {
                driver.carousel_frame = Some(cx.new_next_frame());
            }
        }
    }
    true
}

fn move_player(ui: &WidgetRef, cx: &mut Cx, offset: f64, scrim_alpha: f32) {
    let player = ui.widget(cx, ids!(now_playing_overlay));
    let mut walk = player.walk(cx);
    walk.margin.top = offset;
    walk.margin.bottom = -offset;
    player.as_view().set_walk(cx, walk);

    tint(
        cx,
        ui.widget(cx, ids!(player_shade)),
        vec4f(0.0, 0.0, 0.0, scrim_alpha),
    );
    ui.redraw(cx);
}

pub(crate) fn finish_slide(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut PlayerDriver,
) {
    state.player_slide = None;
    state.pull_height = None;
    driver.slide_frame = None;
    driver.slide_last_time = None;
    move_player(ui, cx, 0.0, 0.0);
    ui.view(cx, ids!(player_shade)).set_visible(cx, false);
    ui.view(cx, ids!(shell_view))
        .set_visible(cx, !state.now_playing_open);
    ui.view(cx, ids!(now_playing_overlay))
        .set_visible(cx, state.now_playing_open);
    crate::screens::apply_route_visibility(ui, cx, state);
    crate::screens::clear_liquid_glass_held_snapshots(ui, cx);
    ui.redraw(cx);
}

pub(crate) fn slide_player(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut PlayerDriver,
    opening: bool,
) {
    clear_carousel(ui, cx, state, driver);
    let reduce_motion = render_snapshot().read().reduce_motion;
    if let Some(slide) = state.player_slide.as_mut() {
        let height = slide.height;
        slide.interrupt(opening, height, reduce_motion);
        state.now_playing_open = opening;
        if slide.reduce_motion || slide.height <= 1.0 || state.suspended || slide.is_finished() {
            finish_slide(ui, cx, state, driver);
        } else {
            driver.slide_last_time = None;
            driver.slide_frame = Some(cx.new_next_frame());
        }
        return;
    }

    let source = if opening {
        ids!(shell_view)
    } else {
        ids!(now_playing_overlay)
    };
    let height = ui.widget(cx, source).area().rect(cx).size.y;
    let from = if opening { 0.0 } else { 1.0 };
    settle_player(ui, cx, state, driver, opening, from, height);
}

fn settle_player(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut PlayerDriver,
    opening: bool,
    from: f64,
    height: f64,
) {
    clear_carousel(ui, cx, state, driver);
    state.now_playing_open = opening;
    let reduce_motion = render_snapshot().read().reduce_motion;
    if height <= 1.0 || state.suspended || reduce_motion {
        finish_slide(ui, cx, state, driver);
        return;
    }
    let motion = PlayerSlideMotion::start(opening, from, height, reduce_motion);
    if motion.is_finished() {
        finish_slide(ui, cx, state, driver);
        return;
    }
    driver.slide_last_time = None;
    sync_glow_for_reveal(ui, cx, &state.palette);
    ui.view(cx, ids!(shell_view)).set_visible(cx, true);
    ui.view(cx, ids!(player_shade)).set_visible(cx, true);
    ui.view(cx, ids!(now_playing_overlay)).set_visible(cx, true);
    move_player(ui, cx, motion.offset(), motion.scrim_alpha());
    state.player_slide = Some(motion);
    if state.interface == crate::state::MobileInterface::LiquidGlass {
        let has_track = runtime::get_core()
            .map(|c| c.state.read().current_track.is_some())
            .unwrap_or_else(|| render_snapshot().read().current_track_id.is_some());
        crate::screens::sync_liquid_glass_chrome(ui, cx, state, has_track);
        crate::screens::clear_liquid_glass_held_snapshots(ui, cx);
    }
    crate::screens::sync_route_stage_config(ui, cx, state);
    driver.slide_frame = Some(cx.new_next_frame());
}

pub(crate) fn has_pending_pull_release(
    ui: &WidgetRef,
    cx: &Cx,
    state: &MobileState,
) -> bool {
    let control = if state.now_playing_open {
        ids!(np_cover_stage.press_pad)
    } else {
        ids!(mini_open_hit.row_pad)
    };
    let is_release = |id: &[LiveId]| {
        matches!(
            touch_action(ui.widget(cx, id), &cx.new_actions),
            TouchAction::Release { .. }
        )
    };
    is_release(control) || (state.now_playing_open && is_release(ids!(handle_pad)))
}

pub(crate) fn pull_player(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
    driver: &mut PlayerDriver,
) -> bool {
    let control = if state.now_playing_open {
        ids!(np_cover_stage.press_pad)
    } else {
        ids!(mini_open_hit.row_pad)
    };
    let mut act = touch_action(ui.widget(cx, control), actions);
    if state.now_playing_open && act == TouchAction::None {
        act = touch_action(ui.widget(cx, ids!(handle_pad)), actions);
    }
    let (TouchAction::Pull { dy, vy } | TouchAction::Release { dy, vy }) = act else {
        return state.pull_height.is_some();
    };
    let open = state.now_playing_open;
    let height = match state.pull_height {
        Some(h) => h,
        None => {
            let source = if open {
                ids!(now_playing_overlay)
            } else {
                ids!(shell_view)
            };
            let h = ui.widget(cx, source).area().rect(cx).size.y;
            if h <= 1.0 || (open && dy <= 0) || (!open && dy >= 0) {
                return true;
            }
            state.pull_height = Some(h);
            sync_glow_for_reveal(ui, cx, &state.palette);
            ui.view(cx, ids!(shell_view)).set_visible(cx, true);
            ui.view(cx, ids!(player_shade)).set_visible(cx, true);
            ui.view(cx, ids!(now_playing_overlay)).set_visible(cx, true);
            if state.interface == crate::state::MobileInterface::LiquidGlass {
                let has_track = runtime::get_core()
                    .map(|c| c.state.read().current_track.is_some())
                    .unwrap_or_else(|| render_snapshot().read().current_track_id.is_some());
                crate::screens::sync_liquid_glass_chrome(ui, cx, state, has_track);
                crate::screens::clear_liquid_glass_held_snapshots(ui, cx);
            }
            crate::screens::sync_route_stage_config(ui, cx, state);
            h
        }
    };
    let offset = pull_offset(open, f64::from(dy), height);
    let progress = slide_progress(offset, height);
    if matches!(act, TouchAction::Release { .. }) {
        state.pull_height = None;
        let target = pull_destination_with_velocity(open, f64::from(dy), vy, height);
        settle_player(ui, cx, state, driver, target, progress, height);
        return true;
    }
    move_player(ui, cx, offset, PlayerSlideMotion::scrim_alpha_at(progress));
    true
}

pub(crate) fn request_lyrics(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut PlayerDriver,
    core: &Arc<PlayerCore>,
    track_id: String,
) {
    let (send, receive) = mpsc::channel();
    driver.lyrics_rx = Some(receive);
    let list = ui.portal_list(cx, ids!(lyrics_list.list));
    let travel = list.user_scroll_travel();
    state.karaoke.reset(travel);
    list.set_first_id_and_scroll(0, 0.0);
    ui.view(cx, ids!(lyrics_return)).set_visible(cx, false);
    ui.view(cx, ids!(lyrics_retry)).set_visible(cx, false);

    let client = core.client();
    let core_for_la = Arc::clone(core);
    runtime::spawn(async move {
        let lyrics = if let Some(lyr) = core_for_la.cached_live_lyrics_for(&track_id) {
            Some(lyr)
        } else {
            // Unconditionally invoke PlayerCore::load_lyrics so YoutubeOnly (native YT Music
            // lyrics / LRCLIB), Hybrid (Cross-Karaoke / YT fallback), and YandexOnly all load
            // cleanly and keep Live Activity state updated.
            core_for_la.load_lyrics(track_id.clone()).await;
            if let Some(lyr) = core_for_la.cached_live_lyrics_for(&track_id) {
                Some(lyr)
            } else if let Some(client) = client {
                let target_id = if let Some(vid) = track_id.strip_prefix(noctune_api::YT_ID_PREFIX)
                {
                    core_for_la
                        .cache()
                        .get_canonical_link_for_yt(vid)
                        .map(|link| link.ym_track_id)
                } else {
                    Some(track_id.clone())
                };
                let fetched = match target_id {
                    Some(id) => client.get_lyrics(&id).await.ok().map(|mut lyr| {
                        lyr.track_id = track_id.clone();
                        lyr
                    }),
                    None => None,
                };
                if let Some(ref lyr) = fetched {
                    core_for_la.cache_live_lyrics(lyr.clone());
                }
                fetched
            } else {
                None
            }
        };
        let _ = send.send(lyrics);
        runtime::notify_ui();
    });
}

pub(crate) fn poll_lyrics(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut PlayerDriver,
    core: Option<&PlayerCore>,
) {
    let result = match driver.lyrics_rx.as_ref().map(|r| r.try_recv()) {
        None | Some(Err(mpsc::TryRecvError::Empty)) => return,
        Some(Ok(lyrics)) => lyrics,
        Some(Err(mpsc::TryRecvError::Disconnected)) => None,
    };
    driver.lyrics_rx = None;
    let failed = {
        let mut snap = render_snapshot().write();
        if matches!(
            result.as_ref(),
            Some(lyrics) if Some(&lyrics.track_id) != snap.lyrics_track_id.as_ref()
        ) {
            return;
        }
        let mut filtered = result;
        if let Some(lyrics) = filtered.as_mut().filter(|l| l.synced) {
            lyrics
                .lines
                .sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
        }
        let failed = filtered.is_none();
        snap.lyrics_loading = false;
        snap.lyrics_failed = failed;
        snap.lyrics = filtered.map(Arc::new);
        failed
    };
    ui.view(cx, ids!(lyrics_retry)).set_visible(cx, failed);
    ui.widget(cx, ids!(np_lyrics_stage)).redraw(cx);
    if let Some(core) = core {
        sync_lyrics(
            ui,
            cx,
            state,
            driver,
            core.playback_clock_snapshot().position_secs,
            Some(core),
        );
    }
}

fn update_active_lyric_line(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    pos: f64,
) {
    let mut snap = render_snapshot().write();
    let Some(lyrics) = snap.lyrics.as_ref().filter(|l| l.synced) else {
        return;
    };
    let active = crate::motion::KaraokeFollower::active_line_at(
        &lyrics.lines,
        pos,
        state.karaoke.offset_secs,
    );
    let word = active.and_then(|index| {
        crate::motion::KaraokeFollower::word_at(&lyrics.lines, index, pos + state.karaoke.offset_secs)
    });
    let word_changed = snap.active_word != word;
    snap.active_word = word;
    if active == snap.active_line {
        if word_changed {
            drop(snap);
            ui.widget(cx, ids!(lyrics_list)).redraw(cx);
        }
        return;
    }
    snap.previous_line = snap.active_line;
    snap.active_line = active;
    snap.lyrics_blend = if snap.reduce_motion { 1.0 } else { 0.0 };
    drop(snap);

    state.karaoke.auto_scrolling = state.karaoke.follow_enabled;
    state.karaoke.remaining_center_secs = 0.5;
    ui.widget(cx, ids!(np_lyrics_stage)).redraw(cx);
}

pub(crate) fn follow_lyrics_now(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut PlayerDriver,
) {
    let travel = ui.portal_list(cx, ids!(lyrics_list.list)).user_scroll_travel();
    state.karaoke.follow_now(travel);
    ui.view(cx, ids!(lyrics_return)).set_visible(cx, false);
    if !state.suspended {
        driver.karaoke_frame = Some(cx.new_next_frame());
    }
}

pub(crate) fn sync_lyrics(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &mut MobileState,
    driver: &mut PlayerDriver,
    live_pos: f64,
    core: Option<&PlayerCore>,
) {
    if !state.now_playing_open || !state.lyrics_open || state.suspended {
        return;
    }
    let is_playing = if let Some(core) = core {
        let st = core.state.read();
        state.karaoke.follow_enabled = st.settings.mobile_follow_lyrics;
        state.karaoke.offset_secs = st.settings.mobile_lyrics_offset_ms as f64 / 1000.0;
        st.is_playing
    } else {
        false
    };
    update_active_lyric_line(ui, cx, state, live_pos);
    let (active, fade, has_synced, reduce_motion) = {
        let snap = render_snapshot().read();
        (
            snap.active_line,
            snap.lyrics_blend < 1.0,
            snap.lyrics.as_ref().is_some_and(|l| l.synced),
            snap.reduce_motion,
        )
    };
    if has_synced && reduce_motion && state.karaoke.auto_scrolling && !state.karaoke.is_manual() {
        let id = active.unwrap_or_default();
        let list = ui.portal_list(cx, ids!(lyrics_list.list));
        list.set_first_id_and_scroll(id.saturating_sub(1), 0.0);
        list.redraw(cx);
        state.karaoke.auto_scrolling = false;
    }
    let should_animate = has_synced
        && !reduce_motion
        && (is_playing || fade || (state.karaoke.auto_scrolling && !state.karaoke.is_manual()));
    if should_animate && driver.karaoke_frame.is_none() {
        driver.karaoke_frame = Some(cx.new_next_frame());
    }
}

pub(crate) fn on_next_frame(
    ui: &WidgetRef,
    cx: &mut Cx,
    ne: &NextFrameEvent,
    state: &mut MobileState,
    driver: &mut PlayerDriver,
    core: Option<&PlayerCore>,
) {
    // 1. PlayerSlideMotion
    if driver.slide_frame.is_some_and(|f| ne.set.contains(&f)) {
        driver.slide_frame = None;
        if state.suspended || render_snapshot().read().reduce_motion {
            finish_slide(ui, cx, state, driver);
        } else if let Some(slide) = state.player_slide.as_mut() {
            let dt = if ne.time.is_finite() {
                driver
                    .slide_last_time
                    .replace(ne.time)
                    .map_or(0.016, |last| (ne.time - last).clamp(0.0, 0.05))
            } else {
                0.016
            };
            if slide.advance(dt) {
                move_player(ui, cx, slide.offset(), slide.scrim_alpha());
                driver.slide_frame = Some(cx.new_next_frame());
            } else {
                finish_slide(ui, cx, state, driver);
            }
        }
    }

    // 2. CarouselMotion
    if driver.carousel_frame.is_some_and(|f| ne.set.contains(&f)) {
        driver.carousel_frame = None;
        if state.suspended {
            clear_carousel(ui, cx, state, driver);
        } else if let Some(carousel) = state.carousel.as_mut() {
            let dt = driver.carousel_last_time.replace(ne.time)
                .map_or(0.016, |last| (ne.time - last).clamp(0.0, 0.05));
            match carousel.advance(dt) {
                CarouselStep::Active => {
                    place_cards(ui, cx, carousel);
                    driver.carousel_frame = Some(cx.new_next_frame());
                }
                CarouselStep::Clear => {
                    clear_carousel(ui, cx, state, driver);
                }
                CarouselStep::CommitSkip { to_next } => {
                    place_cards(ui, cx, carousel);
                    skip_track(to_next, carousel.source_revision, carousel.source_index,
                        carousel.source_track_id.clone(), carousel.target_index);
                    // The last frame stays still until the core confirms the switch.
                    driver.carousel_timeout = cx.start_timeout(crate::motion::CAROUSEL_WAIT_TIMEOUT_SECS);
                }
            }
        }
    }

    // 3. KaraokeFollower
    if driver.karaoke_frame.is_some_and(|f| ne.set.contains(&f)) {
        driver.karaoke_frame = None;
        if !state.lyrics_open || !state.now_playing_open || state.suspended {
            driver.karaoke_last_time = 0.0;
            return;
        }
        let Some(core) = core else {
            driver.karaoke_last_time = 0.0;
            return;
        };
        if !render_snapshot()
            .read()
            .lyrics
            .as_ref()
            .is_some_and(|l| l.synced)
        {
            driver.karaoke_last_time = 0.0;
            return;
        }
        let dt = if driver.karaoke_last_time <= 0.0 {
            0.0
        } else {
            (ne.time - driver.karaoke_last_time).clamp(0.0, 0.05)
        };
        driver.karaoke_last_time = ne.time;
        let clock = core.playback_clock_snapshot();
        update_active_lyric_line(ui, cx, state, clock.position_secs);

        let list = ui.portal_list(cx, ids!(lyrics_list.list));
        if state.karaoke.observe_scroll_travel(list.user_scroll_travel()) {
            ui.view(cx, ids!(lyrics_return)).set_visible(cx, true);
        }
        if state.karaoke.tick(dt) {
            ui.view(cx, ids!(lyrics_return)).set_visible(cx, false);
        }

        let (active, fade, reduce_motion) = {
            let mut snap = render_snapshot().write();
            let fade = snap.lyrics_blend < 1.0;
            snap.lyrics_blend = (snap.lyrics_blend + dt as f32 / 0.22).min(1.0);
            (snap.active_line, fade, snap.reduce_motion)
        };

        if state.karaoke.auto_scrolling && !state.karaoke.is_manual() {
            let id = active.unwrap_or_default();
            state.karaoke.remaining_center_secs -= dt;
            if let Some(mut rows) = list.borrow_mut() {
                let top = (rows.area().rect(cx).size.y * 0.34).min(120.0);
                if let Some(y) = rows.position_of_item(cx, id) {
                    let delta = top - y;
                    let ease = if reduce_motion {
                        1.0
                    } else {
                        1.0 - (-16.0 * dt).exp()
                    };
                    let first = rows.first_id();
                    let scroll = rows.first_scroll();
                    rows.set_first_id_and_scroll(first, scroll + delta * ease);
                    state.karaoke.auto_scrolling = delta.abs() > 0.6;
                } else {
                    rows.set_first_id_and_scroll(id.saturating_sub(1), 0.0);
                }
            }
            state.karaoke.auto_scrolling &= state.karaoke.remaining_center_secs > 0.0;
            list.redraw(cx);
        } else if fade {
            list.redraw(cx);
        }

        let is_playing = clock.is_playing;
        if !reduce_motion
            && (is_playing
                || fade
                || (state.karaoke.auto_scrolling && !state.karaoke.is_manual()))
        {
            driver.karaoke_frame = Some(cx.new_next_frame());
        } else {
            driver.karaoke_last_time = 0.0;
        }
    }
}

pub(crate) fn on_cover_decode_failed(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    driver: &mut PlayerDriver,
    failed_path: &std::path::Path,
    reset_current_track: bool,
) {
    if driver.carousel_artwork.as_deref() == Some(failed_path) {
        driver.carousel_artwork = None;
        let full = state.carousel.as_ref().is_some_and(|c| c.full);
        if full {
            ui.image(cx, ids!(art_neighbor.np_cover))
                .set_texture(cx, None);
            ui.widget(cx, ids!(art_neighbor.np_cover))
                .set_visible(cx, false);
            ui.view(cx, ids!(art_neighbor.np_placeholder))
                .set_visible(cx, true);
        } else {
            ui.image(cx, ids!(mini_neighbor.cover_wrap.mini_cover))
                .set_texture(cx, None);
            ui.widget(cx, ids!(mini_neighbor.cover_wrap.mini_cover))
                .set_visible(cx, false);
            ui.view(cx, ids!(mini_neighbor.cover_wrap.placeholder))
                .set_visible(cx, true);
        }
    }
    if reset_current_track {
        ui.image(cx, ids!(mini_current.cover_wrap.mini_cover))
            .set_texture(cx, None);
        ui.widget(cx, ids!(mini_current.cover_wrap.mini_cover))
            .set_visible(cx, false);
        ui.view(cx, ids!(mini_current.cover_wrap.placeholder))
            .set_visible(cx, true);

        ui.image(cx, ids!(art_current.np_cover))
            .set_texture(cx, None);
        ui.widget(cx, ids!(art_current.np_cover))
            .set_visible(cx, false);
        ui.view(cx, ids!(art_current.np_placeholder))
            .set_visible(cx, true);

        if state.interface != crate::state::MobileInterface::Classic {
            ui.image(cx, ids!(lyrics_cover)).set_texture(cx, None);
            ui.widget(cx, ids!(lyrics_cover)).set_visible(cx, false);
            ui.view(cx, ids!(lyrics_cover_placeholder))
                .set_visible(cx, true);
        }

        ui.image(cx, ids!(queue_now_cover)).set_texture(cx, None);
        ui.widget(cx, ids!(queue_now_cover)).set_visible(cx, false);
        ui.view(cx, ids!(queue_now_placeholder))
            .set_visible(cx, true);
    }
}

pub(crate) fn sync(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    core: Option<&PlayerCore>,
) {
    if state.player_slide.is_none() && state.pull_height.is_none() {
        let prev_np_visible = ui.view(cx, ids!(now_playing_overlay)).visible();
        ui.view(cx, ids!(player_shade)).set_visible(cx, false);
        ui.view(cx, ids!(shell_view))
            .set_visible(cx, !state.now_playing_open);
        ui.view(cx, ids!(now_playing_overlay))
            .set_visible(cx, state.now_playing_open);
        if state.interface == crate::state::MobileInterface::LiquidGlass
            && prev_np_visible != state.now_playing_open
        {
            crate::screens::clear_liquid_glass_held_snapshots(ui, cx);
        }
    }
    if state.interface == crate::state::MobileInterface::LiquidGlass {
        let has_track = core
            .map(|c| c.state.read().current_track.is_some())
            .unwrap_or_else(|| render_snapshot().read().current_track_id.is_some());
        crate::screens::sync_liquid_glass_chrome(ui, cx, state, has_track);
    }
    if state.interface == crate::state::MobileInterface::Classic {
        classic::sync(ui, cx, state, core);
        return;
    }
    let lyrics_open = state.lyrics_open;
    let np_stage = ui.route_stage(cx, ids!(np_stage_wrap));
    let np_transitioning = np_stage.is_transitioning();
    ui.view(cx, ids!(drag_handle)).set_visible(cx, !lyrics_open);
    ui.view(cx, ids!(np_top_bar)).set_visible(cx, !lyrics_open);
    ui.view(cx, ids!(lyrics_header)).set_visible(cx, lyrics_open);
    if !np_transitioning {
        ui.view(cx, ids!(np_cover_stage))
            .set_visible(cx, !lyrics_open);
        ui.view(cx, ids!(np_lyrics_stage))
            .set_visible(cx, lyrics_open);
    }
    crate::screens::sync_route_stage_config(ui, cx, state);
    ui.view(cx, ids!(np_track_header))
        .set_visible(cx, !lyrics_open);
    ui.view(cx, ids!(np_time_row)).set_visible(cx, !lyrics_open);
    ui.view(cx, ids!(btn_np_shuffle))
        .set_visible(cx, !lyrics_open);
    ui.view(cx, ids!(btn_np_repeat))
        .set_visible(cx, !lyrics_open);

    let play_size = if lyrics_open { 48.0 } else { 56.0 };
    let play_radius = if lyrics_open { 12.0 } else { 14.0 };
    let radius_changed = ui
        .widget(cx, ids!(btn_np_play.press_pad))
        .borrow_mut::<crate::widgets::touch_pad::TouchPad>()
        .is_some_and(|mut pad| {
            if (pad.radius - play_radius as f32).abs() > f32::EPSILON {
                pad.radius = play_radius as f32;
                true
            } else {
                false
            }
        });
    if let Some(mut play_btn) = ui.view(cx, ids!(btn_np_play)).borrow_mut() {
        if play_btn.walk.width != Size::Fixed(play_size)
            || play_btn.walk.height != Size::Fixed(play_size)
        {
            play_btn.walk.width = Size::Fixed(play_size);
            play_btn.walk.height = Size::Fixed(play_size);
        }
    }
    if radius_changed {
        let mut play_w = ui.widget(cx, ids!(btn_np_play));
        script_apply_eval!(cx, play_w, {
            draw_bg +: { border_radius: #(play_radius) }
        });
    }

    let np_uid = ui.widget(cx, ids!(now_playing_overlay)).widget_uid();
    let np_visible =
        state.now_playing_open || state.pull_height.is_some() || state.player_slide.is_some();

    crate::screens::set_player_rail_active(
        ui,
        cx,
        ids!(np_rail),
        if lyrics_open {
            PlayerRailTarget::Lyrics
        } else {
            PlayerRailTarget::Player
        },
    );

    let devices_active = state.connect.is_remote || state.connect.connected;
    ui.view(cx, ids!(mini_devices_dot))
        .set_visible(cx, devices_active);
    ui.view(cx, ids!(np_devices_dot))
        .set_visible(cx, devices_active);
    if devices_active {
        update_devices_dots_if_changed(cx, ui, np_uid, state.palette.accent_primary);
    }
    ui.view(cx, ids!(np_remote_banner))
        .set_visible(cx, !lyrics_open && state.connect.is_remote);
    if state.connect.is_remote {
        let label = if state.connect.active_device_name.trim().is_empty() {
            "Играет на другом устройстве".to_owned()
        } else {
            format!("Играет на {}", state.connect.active_device_name)
        };
        ui.label(cx, ids!(np_remote_label)).set_text(cx, &label);
    }

    let Some(core) = core else {
        if let Some(tr) = render_snapshot().read().current_track.clone() {
            let title = tr.display_title();
            let artist = tr.artist_names();
            ui.label(cx, ids!(mini_current.mini_title))
                .set_text(cx, &title);
            ui.label(cx, ids!(mini_current.mini_artist))
                .set_text(cx, &artist);
            ui.label(cx, ids!(caption_current.np_title))
                .set_text(cx, &title);
            ui.label(cx, ids!(caption_current.np_artist))
                .set_text(cx, &artist);
            ui.label(cx, ids!(lyrics_title)).set_text(cx, &title);
            ui.label(cx, ids!(lyrics_artist)).set_text(cx, &artist);
        }
        return;
    };
    let clock = core.playback_clock_snapshot();
    let st = core.state.read();

    let (cover_candidates, quality_dot_color) = if let Some(ref tr) = st.current_track {
        let clock_matches = clock.track_id.as_deref() == Some(tr.id.as_str());
        let duration = if clock_matches {
            clock.duration_secs
        } else if st.duration_secs.is_finite() && st.duration_secs > 0.0 {
            st.duration_secs
        } else {
            0.0
        };
        let clamped_pos = if duration > 0.0 {
            let raw = if clock_matches {
                clock.position_secs
            } else if st.position_secs.is_finite() {
                st.position_secs
            } else {
                0.0
            };
            raw.clamp(0.0, duration)
        } else {
            0.0
        };
        let frac = if duration > 0.5 {
            (clamped_pos / duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let display_pos = {
            let mut snap = render_snapshot().write();
            snap.progress_frac = frac;
            if snap.seek_dragging {
                (snap.seek_preview_frac as f64 * duration).clamp(0.0, duration)
            } else {
                clamped_pos
            }
        };

        let saved = st.offline_tracks.iter().any(|(t, _)| t.id == tr.id);
        ui.view(cx, ids!(btn_np_offline.np_off_idle))
            .set_visible(cx, !saved);
        ui.view(cx, ids!(btn_np_offline.np_off_saved))
            .set_visible(cx, saved);

        let mini_title = if st.dj_mixing {
            if let Some(ref nxt) = st.dj_next_track {
                format!("{} › {}", tr.display_title(), nxt.display_title())
            } else {
                tr.display_title()
            }
        } else {
            tr.display_title()
        };
        ui.label(cx, ids!(mini_current.mini_title))
            .set_text(cx, &mini_title);
        let artist_line = if st.current_playback_origin.is_youtube() {
            format!("{} · {}", st.current_playback_origin.badge(), tr.artist_names())
        } else if tr.is_youtube() {
            format!("YT · {}", tr.artist_names())
        } else {
            tr.artist_names()
        };
        let mini_artist = if state.connect.is_remote {
            let dev = if state.connect.active_device_name.trim().is_empty() {
                "другом устройстве"
            } else {
                state.connect.active_device_name.as_str()
            };
            format!("На {dev} · {artist_line}")
        } else {
            artist_line
        };
        ui.label(cx, ids!(mini_current.mini_artist))
            .set_text(cx, &mini_artist);
        ui.view(cx, ids!(mini_ico_play))
            .set_visible(cx, !st.is_playing);
        ui.view(cx, ids!(mini_ico_pause))
            .set_visible(cx, st.is_playing);

        let is_liked = st.liked_ids.contains(&tr.id);
        ui.view(cx, ids!(btn_mini_like.liked))
            .set_visible(cx, is_liked);
        ui.view(cx, ids!(btn_mini_like.unliked))
            .set_visible(cx, !is_liked);

        let title = tr.display_title();
        let artist = tr.artist_names();
        ui.label(cx, ids!(caption_current.np_title))
            .set_text(cx, &title);
        ui.label(cx, ids!(caption_current.np_artist))
            .set_text(cx, &artist);
        ui.label(cx, ids!(lyrics_title)).set_text(cx, &title);
        ui.label(cx, ids!(lyrics_artist)).set_text(cx, &artist);

        ui.view(cx, ids!(np_heart_off)).set_visible(cx, !is_liked);
        ui.view(cx, ids!(np_heart_on)).set_visible(cx, is_liked);
        ui.view(cx, ids!(np_ico_play))
            .set_visible(cx, !st.is_playing);
        ui.view(cx, ids!(np_ico_pause))
            .set_visible(cx, st.is_playing);

        let shuf_on = st.shuffle || st.smart_shuffle;
        ui.view(cx, ids!(np_shuf_off)).set_visible(cx, !shuf_on);
        ui.view(cx, ids!(np_shuf_on)).set_visible(cx, shuf_on);
        ui.view(cx, ids!(np_shuf_dot)).set_visible(cx, shuf_on);
        let rep_on = st.repeat != RepeatMode::None;
        ui.view(cx, ids!(np_rep_off)).set_visible(cx, !rep_on);
        ui.view(cx, ids!(np_rep_on)).set_visible(cx, rep_on);
        ui.view(cx, ids!(np_rep_dot)).set_visible(cx, rep_on);

        let (qual_display, is_mint, is_accent) = format_np_quality_pill(&st);
        ui.label(cx, ids!(np_quality_label))
            .set_text(cx, &qual_display);
        let palette = render_snapshot().read().palette;
        let dot_color = if is_mint {
            palette.mint
        } else {
            palette.accent_primary
        };

        let src_lbl = ui.label(cx, ids!(np_source_label));
        src_lbl.set_text(cx, &format_np_source(&st, saved));
        src_lbl.set_text_color(
            cx,
            if is_mint && st.current_track_uncensor_badge.is_some() {
                palette.mint
            } else if is_accent {
                palette.accent_primary
            } else {
                palette.text_muted
            },
        );
        ui.label(cx, ids!(np_pos_label))
            .set_text(cx, &fmt_time(display_pos));
        ui.label(cx, ids!(np_dur_label))
            .set_text(cx, &fmt_time(duration));

        (
            Some((
                tr.cover_url(400),
                tr.cover_url(300),
                tr.cover_url(200),
                st.current_cover_path.clone(),
            )),
            dot_color,
        )
    } else {
        let palette = {
            let mut snap = render_snapshot().write();
            snap.progress_frac = 0.0;
            snap.palette
        };
        ui.label(cx, ids!(mini_current.mini_title))
            .set_text(cx, "");
        ui.label(cx, ids!(mini_current.mini_artist))
            .set_text(cx, "");
        ui.label(cx, ids!(caption_current.np_title))
            .set_text(cx, "");
        ui.label(cx, ids!(caption_current.np_artist))
            .set_text(cx, "");
        ui.label(cx, ids!(lyrics_title)).set_text(cx, "");
        ui.label(cx, ids!(lyrics_artist)).set_text(cx, "");
        ui.label(cx, ids!(np_pos_label)).set_text(cx, "0:00");
        ui.label(cx, ids!(np_dur_label)).set_text(cx, "0:00");
        ui.label(cx, ids!(np_quality_label)).set_text(cx, "");
        ui.label(cx, ids!(np_source_label)).set_text(cx, "");
        ui.view(cx, ids!(btn_np_offline.np_off_idle))
            .set_visible(cx, true);
        ui.view(cx, ids!(btn_np_offline.np_off_saved))
            .set_visible(cx, false);
        ui.view(cx, ids!(btn_mini_like.liked))
            .set_visible(cx, false);
        ui.view(cx, ids!(btn_mini_like.unliked))
            .set_visible(cx, true);
        ui.view(cx, ids!(np_heart_off)).set_visible(cx, true);
        ui.view(cx, ids!(np_heart_on)).set_visible(cx, false);
        ui.view(cx, ids!(mini_ico_play)).set_visible(cx, true);
        ui.view(cx, ids!(mini_ico_pause)).set_visible(cx, false);
        ui.view(cx, ids!(np_ico_play)).set_visible(cx, true);
        ui.view(cx, ids!(np_ico_pause)).set_visible(cx, false);
        (None, palette.text_muted)
    };

    let eq_enabled = st.settings.eq.enabled;
    let offset_ms = st.settings.mobile_lyrics_offset_ms;
    let is_lg = crate::screens::is_liquid_glass(ui, cx);
    let glow_track = if np_visible
        && is_lg
        && !glow_matches_cache(np_uid, &state.palette, st.current_track.as_ref())
    {
        Some(st.current_track.clone())
    } else {
        None
    };
    drop(st);

    update_quality_dot_if_changed(cx, ui, np_uid, quality_dot_color);

    if let Some(tr) = glow_track {
        apply_glow(ui, cx, &state.palette, tr.as_ref());
    }

    let has_track = cover_candidates.is_some();
    if let Some((url400, url300, url200, current_cover_path)) = cover_candidates {
        let resolved_cover = {
            let snap = render_snapshot().read();
            url400
                .as_deref()
                .and_then(|u| snap.cover_paths.get(u).cloned())
                .or_else(|| url300.as_deref().and_then(|u| snap.cover_paths.get(u).cloned()))
                .or_else(|| url200.as_deref().and_then(|u| snap.cover_paths.get(u).cloned()))
                .or(current_cover_path)
        }
        .or_else(|| url400.as_deref().and_then(visible_cover));

        ui.view(cx, ids!(mini_current.cover_wrap.placeholder))
            .set_visible(cx, resolved_cover.is_none());
        ui.widget(cx, ids!(mini_current.cover_wrap.mini_cover))
            .set_visible(cx, resolved_cover.is_some());
        ui.widget(cx, ids!(art_current.np_cover))
            .set_visible(cx, resolved_cover.is_some());
        ui.view(cx, ids!(art_current.np_placeholder))
            .set_visible(cx, resolved_cover.is_none());
        ui.widget(cx, ids!(lyrics_cover))
            .set_visible(cx, resolved_cover.is_some());
        ui.view(cx, ids!(lyrics_cover_placeholder))
            .set_visible(cx, resolved_cover.is_none());

        if let Some(ref p) = resolved_cover {
            let _ = ui
                .image(cx, ids!(mini_current.cover_wrap.mini_cover))
                .load_image_file_in_background(cx, p);
            let _ = ui
                .image(cx, ids!(art_current.np_cover))
                .load_image_file_in_background(cx, p);
            let _ = ui
                .image(cx, ids!(lyrics_cover))
                .load_image_file_in_background(cx, p);
        } else {
            ui.image(cx, ids!(mini_current.cover_wrap.mini_cover))
                .set_texture(cx, None);
            ui.image(cx, ids!(art_current.np_cover))
                .set_texture(cx, None);
            ui.image(cx, ids!(lyrics_cover)).set_texture(cx, None);
        }
    } else {
        ui.view(cx, ids!(mini_current.cover_wrap.placeholder))
            .set_visible(cx, true);
        ui.widget(cx, ids!(mini_current.cover_wrap.mini_cover))
            .set_visible(cx, false);
        ui.image(cx, ids!(mini_current.cover_wrap.mini_cover))
            .set_texture(cx, None);
        ui.view(cx, ids!(art_current.np_placeholder))
            .set_visible(cx, true);
        ui.widget(cx, ids!(art_current.np_cover))
            .set_visible(cx, false);
        ui.image(cx, ids!(art_current.np_cover))
            .set_texture(cx, None);
        ui.view(cx, ids!(lyrics_cover_placeholder))
            .set_visible(cx, true);
        ui.widget(cx, ids!(lyrics_cover)).set_visible(cx, false);
        ui.image(cx, ids!(lyrics_cover)).set_texture(cx, None);
    }

    // Keep btn_np_more visible when a track is active even for Jam Guest so Guest can open
    // TrackActionsSheet (M15); hide it when current_track is None.
    ui.view(cx, ids!(btn_np_more)).set_visible(cx, has_track);
    ui.label(cx, ids!(np_eq.label)).set_text(cx, "EQ");
    ui.view(cx, ids!(np_eq_dot)).set_visible(cx, eq_enabled);

    let offset_txt = if offset_ms == 0 {
        "СДВИГ 0ms".to_owned()
    } else {
        format!("СДВИГ {offset_ms:+}ms")
    };
    ui.label(cx, ids!(lyrics_offset_label))
        .set_text(cx, &offset_txt);
}

fn mix_vec4_rgb(a: Vec4f, b: Vec4f, t: f32) -> Vec4f {
    let t = t.clamp(0.0, 1.0);
    vec4f(
        a.x + (b.x - a.x) * t,
        a.y + (b.y - a.y) * t,
        a.z + (b.z - a.z) * t,
        1.0,
    )
}

fn parse_derived_hex(hex: &str) -> Option<Vec4f> {
    let s = hex.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(crate::theme::srgb(v))
}

/// Compute luminous dominant & secondary ambient wash colors for `LiquidGlassNowPlayingOverlay`
/// so top `Clear` pills and bottom `np_rail` refract rich album color while preserving WCAG text
/// contrast.
pub(crate) fn compute_player_glow_colors(
    palette: &ThemePalette,
    track: Option<&Track>,
) -> (Vec4f, Vec4f) {
    let base = palette.bg_outer;
    let accent = palette.accent_primary;
    let (raw_primary, raw_secondary) = if let Some(tr) = track {
        let [r, g, b] = noctune_core::lights::extract_track_rgb(tr);
        let primary = vec4f(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0);
        let secondary = tr
            .derived_colors
            .as_ref()
            .and_then(|dc| {
                dc.average
                    .as_deref()
                    .and_then(parse_derived_hex)
                    .or_else(|| dc.mini_player.as_deref().and_then(parse_derived_hex))
            })
            .filter(|c| (c.x - primary.x).abs() + (c.y - primary.y).abs() + (c.z - primary.z).abs() > 0.12)
            .unwrap_or_else(|| mix_vec4_rgb(primary, accent, 0.45));
        (mix_vec4_rgb(primary, accent, 0.22), secondary)
    } else {
        // Palette-derived dual-lobe wash when no track metadata is loaded yet
        let secondary = vec4f(
            (accent.z * 0.55 + base.x * 0.45).clamp(0.0, 1.0),
            (accent.x * 0.30 + accent.y * 0.45 + 0.12).clamp(0.0, 1.0),
            (accent.y * 0.35 + accent.z * 0.65 + 0.22).clamp(0.0, 1.0),
            1.0,
        );
        (accent, secondary)
    };
    // Calibrate over `bg_outer` to stay luminous & vivid behind glass yet safe for #f5f3ee text.
    let clamp_luma = |c: Vec4f, max_luma: f32| {
        let luma = 0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z;
        if luma > max_luma && luma > 0.001 {
            let s = max_luma / luma;
            vec4f(c.x * s, c.y * s, c.z * s, 1.0)
        } else {
            c
        }
    };
    let glow_primary = clamp_luma(mix_vec4_rgb(base, raw_primary, 0.42), 0.34);
    let glow_secondary = clamp_luma(mix_vec4_rgb(base, raw_secondary, 0.32), 0.26);
    (glow_primary, glow_secondary)
}

pub(crate) fn apply_glow(
    ui: &WidgetRef,
    cx: &mut Cx,
    palette: &ThemePalette,
    track: Option<&Track>,
) {
    let (glow_primary, glow_secondary) = compute_player_glow_colors(palette, track);
    let mut np = ui.widget(cx, ids!(now_playing_overlay));
    let np_uid = np.widget_uid();
    script_apply_eval!(cx, np, {
        draw_bg +: {
            bg_color: #(palette.bg_outer)
            glow_color: #(glow_primary)
            glow_secondary: #(glow_secondary)
        }
    });
    let fade_bg = mix_vec4_rgb(palette.bg_outer, glow_primary, 0.62);
    let mut lyrics_fade = ui.widget(cx, ids!(lyrics_top_fade));
    if lyrics_fade.widget_uid() != WidgetUid(0) {
        script_apply_eval!(cx, lyrics_fade, {
            draw_bg +: {
                bg_color: #(fade_bg)
                hairline: #(srgba(0xffffff, 0.12))
            }
        });
    }
    record_glow_cache(np_uid, make_glow_key(palette, track));
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    if crate::screens::is_classic(ui, cx) {
        classic::apply_palette(ui, cx, palette);
        return;
    }
    let is_lg = crate::screens::is_liquid_glass(ui, cx);
    if !is_lg {
        tint_with_border(
            cx,
            ui.widget(cx, ids!(mini_player)),
            palette.bg_outer,
            Vec4f::default(),
        );
    }
    ui.label(cx, ids!(mini_current.mini_title))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(mini_current.mini_artist))
        .set_text_color(cx, palette.text_secondary);

    if is_lg {
        let track = runtime::get_core().and_then(|c| c.state.read().current_track.clone());
        apply_glow(ui, cx, palette, track.as_ref());
    } else {
        let mut np = ui.widget(cx, ids!(now_playing_overlay));
        script_apply_eval!(cx, np, {
            draw_bg +: {
                bg_color: #(palette.bg_outer)
                glow_color: #(palette.accent_surface)
            }
        });
    }

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_np_play)),
        palette.cta_bg,
        Vec4f::default(),
    );
    ui.view(cx, ids!(np_ico_play.dark)).set_visible(cx, true);
    ui.view(cx, ids!(np_ico_play.light)).set_visible(cx, false);
    ui.view(cx, ids!(np_ico_pause.dark)).set_visible(cx, true);
    ui.view(cx, ids!(np_ico_pause.light)).set_visible(cx, false);

    ui.label(cx, ids!(np_quality_label))
        .set_text_color(cx, palette.text_secondary);
    tint(cx, ui.widget(cx, ids!(np_quality_dot)), palette.mint);
    ui.label(cx, ids!(np_eq.label))
        .set_text_color(cx, palette.ivory);
    tint(cx, ui.widget(cx, ids!(np_eq_dot)), palette.accent_primary);
    let np_uid = ui.widget(cx, ids!(now_playing_overlay)).widget_uid();
    PLAYER_SYNC_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        match cache.as_mut() {
            Some(entry) if entry.np_uid == np_uid => {
                if !is_lg {
                    entry.glow_key = None;
                }
                entry.quality_dot = Some(vec4_bits(palette.mint));
                entry.devices_dot = Some(vec4_bits(palette.accent_primary));
            }
            _ => {
                *cache = Some(PlayerSyncCache {
                    np_uid,
                    glow_key: None,
                    quality_dot: Some(vec4_bits(palette.mint)),
                    devices_dot: Some(vec4_bits(palette.accent_primary)),
                });
            }
        }
    });

    tint(
        cx,
        ui.widget(cx, ids!(mini_devices_dot)),
        palette.accent_primary,
    );
    tint(
        cx,
        ui.widget(cx, ids!(np_devices_dot)),
        palette.accent_primary,
    );
    let glass = palette.glass_palette();
    tint_with_border(
        cx,
        ui.widget(cx, ids!(np_remote_banner)),
        if is_lg {
            glass.glass_inner_card_bg
        } else {
            palette.bg_hover
        },
        if is_lg {
            srgba(palette.accent_hex, 0.48)
        } else {
            palette.accent_primary
        },
    );
    tint(
        cx,
        ui.widget(cx, ids!(np_remote_dot)),
        palette.accent_primary,
    );
    ui.label(cx, ids!(np_remote_label))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(btn_np_listen_here.content.label))
        .set_text_color(cx, palette.accent_primary);

    ui.label(cx, ids!(lyrics_title))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(lyrics_artist))
        .set_text_color(cx, palette.text_secondary);
    ui.label(cx, ids!(lyrics_offset_label))
        .set_text_color(cx, palette.text_secondary);

    ui.label(cx, ids!(np_pos_label))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(np_source_label))
        .set_text_color(cx, palette.text_muted);
    ui.label(cx, ids!(np_dur_label))
        .set_text_color(cx, palette.text_secondary);
    tint(cx, ui.widget(cx, ids!(np_shuf_dot)), palette.accent_primary);
    tint(cx, ui.widget(cx, ids!(np_rep_dot)), palette.accent_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(lyrics_return.pill)),
        if is_lg {
            glass.glass_inner_card_bg
        } else {
            palette.bg_hover
        },
        if is_lg {
            glass.glass_inner_card_border
        } else {
            Vec4f::default()
        },
    );
    ui.label(cx, ids!(lyrics_return.pill.label))
        .set_text_color(cx, palette.ivory);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(lyrics_retry)),
        if is_lg {
            glass.glass_inner_card_bg
        } else {
            palette.bg_card
        },
        if is_lg {
            glass.glass_inner_card_border
        } else {
            Vec4f::default()
        },
    );
    ui.label(cx, ids!(lyrics_retry.label))
        .set_text_color(cx, palette.ivory);

    if is_lg {
        use crate::widgets::{GlassMaterialRole, NoctuneGlassPaneWidgetRefExt};
        let glass = palette.glass_palette();
        for pill_id in [
            ids!(np_pill_close) as &[LiveId],
            ids!(np_pill_quality),
            ids!(np_pill_actions),
        ] {
            ui.noctune_glass_pane(cx, pill_id)
                .apply_glass_palette(cx, &glass, GlassMaterialRole::Clear);
        }
    }
    crate::screens::apply_player_rail_palette(ui, cx, ids!(np_rail), palette);

    ui.widget(cx, ids!(mini_progress)).redraw(cx);
    ui.widget(cx, ids!(np_seek)).redraw(cx);
    ui.widget(cx, ids!(lyrics_v_rail)).redraw(cx);
}

fn active_current_track() -> Option<Track> {
    runtime::get_core()
        .and_then(|c| c.state.read().current_track.clone())
        .or_else(|| render_snapshot().read().current_track.clone())
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    const JAM_GUEST_TOAST: &str = "Воспроизведением управляет ведущий Jam";
    let mut out = Vec::new();
    let is_guest =
        runtime::get_core().is_some_and(|core| core.state.read().jam.role == JamRole::Guest);

    if state.now_playing_open {
        if let Some(target) =
            crate::screens::handle_player_rail_actions(ui, cx, ids!(np_rail), actions)
        {
            return vec![UiAction::SwitchPlayerRail(target)];
        }
    }

    if state.now_playing_open && state.lyrics_open {
        if tapped(ui.widget(cx, ids!(btn_lyrics_close)), actions, cx) {
            return vec![UiAction::ToggleLyrics];
        }
        if tapped(ui.widget(cx, ids!(btn_lyrics_artist)), actions, cx) {
            if let Some(track) = active_current_track() {
                return vec![UiAction::OpenTrackArtist(track)];
            }
            return Vec::new();
        }
        if tapped(ui.widget(cx, ids!(btn_lyrics_title)), actions, cx) {
            if let Some(track) = active_current_track() {
                return vec![UiAction::OpenTrackAlbum(track)];
            }
            return Vec::new();
        }
        if tapped(ui.widget(cx, ids!(btn_lyrics_offset)), actions, cx) {
            let current = runtime::get_core()
                .map(|c| c.state.read().settings.mobile_lyrics_offset_ms)
                .unwrap_or(0);
            return vec![UiAction::OpenChoices {
                title: "Сдвиг текста".into(),
                hint: "Минус — текст раньше, плюс — позже.".into(),
                options: [-250, -100, 0, 100, 180, 250, 350]
                    .into_iter()
                    .map(|ms| {
                        ChoiceEntry::new(
                            ChoiceValue::LyricsOffset(ms),
                            if ms == 0 {
                                "Без сдвига".into()
                            } else {
                                format!("{ms:+} мс")
                            },
                            ms == current,
                        )
                    })
                    .collect(),
            }];
        }

        let lyrics = ui.portal_list(cx, ids!(lyrics_list.list));
        for (index, row) in lyrics.items_with_actions(actions) {
            if contact(row.widget(cx, ids!(press_pad)), actions) == Contact::Tap {
                let pos = render_snapshot()
                    .read()
                    .lyrics
                    .as_ref()
                    .filter(|l| l.synced)
                    .and_then(|l| l.lines.get(index))
                    .map(|l| l.time_secs);
                if let (Some(t), Some(core)) = (pos, runtime::get_core()) {
                    if core.state.read().jam.role == JamRole::Guest {
                        return vec![UiAction::ShowToast(JAM_GUEST_TOAST.into())];
                    }
                    runtime::spawn(async move {
                        core.seek_secs(t).await;
                    });
                    out.push(UiAction::FollowLyricsNow);
                }
                return out;
            }
        }
        if tapped(ui.widget(cx, ids!(lyrics_return)), actions, cx) {
            out.push(UiAction::FollowLyricsNow);
            return out;
        }
        if tapped(ui.widget(cx, ids!(lyrics_retry)), actions, cx) {
            render_snapshot().write().lyrics_track_id = None;
            out.push(UiAction::SyncUi);
            return out;
        }
    }

    if state.now_playing_open
        && (!state.lyrics_open
            || state.interface == crate::state::MobileInterface::Classic)
    {
        if tapped(
            ui.widget(cx, ids!(caption_current.btn_np_artist)),
            actions,
            cx,
        ) {
            if let Some(track) = active_current_track() {
                return vec![UiAction::OpenTrackArtist(track)];
            }
            return Vec::new();
        }
        if tapped(
            ui.widget(cx, ids!(caption_current.btn_np_title)),
            actions,
            cx,
        ) {
            if let Some(track) = active_current_track() {
                return vec![UiAction::OpenTrackAlbum(track)];
            }
            return Vec::new();
        }
    }

    if state.now_playing_open && state.interface == crate::state::MobileInterface::Classic {
        if tapped(ui.widget(cx, ids!(btn_np_lyrics)), actions, cx) {
            return vec![UiAction::ToggleLyrics];
        }
        if tapped(ui.widget(cx, ids!(btn_np_queue)), actions, cx) {
            return vec![UiAction::SwitchPlayerRail(PlayerRailTarget::Queue)];
        }
    }
    if state.now_playing_open && tapped(ui.widget(cx, ids!(np_eq)), actions, cx) {
        return vec![UiAction::SwitchPlayerRail(PlayerRailTarget::Equalizer)];
    }
    if state.now_playing_open
        && !state.lyrics_open
        && tapped(ui.widget(cx, ids!(np_quality_pill)), actions, cx)
    {
        if let Some(core) = runtime::get_core() {
            let st = core.state.read();
            if st.settings.effective_provider_mode().uses_youtube()
                && let Some(track) = st.current_track.clone()
            {
                return vec![UiAction::YtVersionsLoad(track)];
            }
        }
        return Vec::new();
    }
    if tapped(ui.widget(cx, ids!(btn_mini_devices)), actions, cx)
        || (state.now_playing_open && tapped(ui.widget(cx, ids!(btn_np_devices)), actions, cx))
    {
        return vec![UiAction::OpenConnectSheet(ConnectSheetMode::Devices)];
    }
    if state.now_playing_open && tapped(ui.widget(cx, ids!(btn_np_listen_here)), actions, cx) {
        return vec![UiAction::ConnectTakeoverLocal];
    }

    let motion = if state.now_playing_open {
        contact(ui.widget(cx, ids!(np_cover_stage.press_pad)), actions)
    } else {
        contact(ui.widget(cx, ids!(mini_open_hit.row_pad)), actions)
    };

    if !state.now_playing_open && (motion == Contact::Up || motion == Contact::Tap) {
        return vec![UiAction::SlidePlayer(true), UiAction::SyncUi];
    }

    let pull_down = contact(ui.widget(cx, ids!(handle_pad)), actions) == Contact::Down;
    if state.now_playing_open
        && (motion == Contact::Down
            || pull_down
            || tapped(ui.widget(cx, ids!(btn_np_close)), actions, cx))
    {
        return vec![UiAction::SlidePlayer(false)];
    }

    if motion == Contact::Tap && state.now_playing_open && !state.lyrics_open {
        return vec![UiAction::ToggleLyrics];
    }

    if state.now_playing_open && tapped(ui.widget(cx, ids!(btn_np_more)), actions, cx) {
        if let Some(core) = runtime::get_core() {
            let st = core.state.read();
            if let Some(track) = st.current_track.clone() {
                let slot = MobileState::current_in_queue(&st)
                    .then_some((st.queue_index, st.queue_revision));
                return vec![UiAction::OpenTrackActions { track, slot }];
            }
        }
        return Vec::new();
    }

    if tapped(ui.widget(cx, ids!(btn_mini_play)), actions, cx)
        || tapped(ui.widget(cx, ids!(btn_np_play)), actions, cx)
    {
        if is_guest {
            return vec![UiAction::ShowToast(JAM_GUEST_TOAST.into())];
        }
        return vec![UiAction::TogglePlayPause];
    }
    if tapped(ui.widget(cx, ids!(btn_mini_next)), actions, cx)
        || tapped(ui.widget(cx, ids!(btn_np_next)), actions, cx)
    {
        if is_guest {
            return vec![UiAction::ShowToast(JAM_GUEST_TOAST.into())];
        }
        return vec![UiAction::NextTrack];
    }
    if tapped(ui.widget(cx, ids!(btn_np_prev)), actions, cx) {
        if is_guest {
            return vec![UiAction::ShowToast(JAM_GUEST_TOAST.into())];
        }
        return vec![UiAction::PrevTrack];
    }
    if tapped(ui.widget(cx, ids!(btn_np_like)), actions, cx)
        || tapped(ui.widget(cx, ids!(btn_mini_like)), actions, cx)
    {
        if let Some(track) = runtime::get_core().and_then(|c| c.state.read().current_track.clone()) {
            return vec![UiAction::ToggleLike(track)];
        }
        return Vec::new();
    }
    if tapped(ui.widget(cx, ids!(btn_np_shuffle)), actions, cx) {
        if is_guest {
            return vec![UiAction::ShowToast(JAM_GUEST_TOAST.into())];
        }
        return vec![UiAction::CycleShuffle];
    }
    if tapped(ui.widget(cx, ids!(btn_np_repeat)), actions, cx) {
        if is_guest {
            return vec![UiAction::ShowToast(JAM_GUEST_TOAST.into())];
        }
        return vec![UiAction::CycleRepeat];
    }
    if tapped(ui.widget(cx, ids!(btn_np_offline)), actions, cx) {
        if let Some(core) = runtime::get_core() {
            let st = core.state.read();
            if let Some(track) = st.current_track.as_ref() {
                if st.offline_tracks.iter().any(|(item, _)| item.id == track.id) {
                    return vec![UiAction::ShowToast("Трек уже доступен офлайн".into())];
                }
                return vec![UiAction::DownloadOffline(track.clone())];
            }
        }
        return Vec::new();
    }

    let seek_uid = ui.widget(cx, ids!(np_seek)).widget_uid();
    if let SeekBarAction::Seeked(val) = actions.find_widget_action(seek_uid).cast() {
        if is_guest {
            render_snapshot().write().seek_dragging = false;
            return vec![UiAction::ShowToast(JAM_GUEST_TOAST.into())];
        }
        return vec![UiAction::SeekFraction(val)];
    }

    out
}

#[cfg(test)]
mod tests {
    use super::{format_np_quality, format_np_quality_pill, format_np_source, is_compact_layout};
    use noctune_core::{PlaybackOrigin, PlayerUiState};

    #[test]
    fn responsive_layout_threshold_detects_portrait_and_landscape() {
        assert!(!is_compact_layout(360.0, 780.0));
        assert!(!is_compact_layout(320.0, 680.0));
        assert!(is_compact_layout(780.0, 360.0));
        assert!(is_compact_layout(480.0, 480.0));
        assert!(is_compact_layout(540.0, 420.0));
    }

    #[test]
    fn quality_and_source_labels_strip_internal_prefixes() {
        assert_eq!(format_np_quality("LOCAL · FLAC 24/48k"), "FLAC 24/48");
        assert_eq!(format_np_quality("MANIFEST · MP3 320"), "MP3 320");
        assert_eq!(format_np_quality(""), "Аудио");

        let mut st = PlayerUiState::default();
        st.wave_active = true;
        assert_eq!(format_np_source(&st, true), "МОЯ ВОЛНА · СКАЧАНО");
        assert_eq!(format_np_source(&st, false), "МОЯ ВОЛНА");

        st.current_track_uncensor_badge = Some("EXPLICIT".into());
        assert_eq!(format_np_source(&st, false), "МОЯ ВОЛНА · EXPLICIT");
        st.wave_active = false;
        st.current_track_uncensor_badge = Some("LOCAL".into());
        assert_eq!(format_np_source(&st, false), "ЛОКАЛЬНЫЙ ФАЙЛ");

        st.current_track_uncensor_badge = None;
        st.current_playback_origin = PlaybackOrigin::YtUncut;
        st.quality_badge = "YT · OPUS".into();
        assert_eq!(format_np_source(&st, false), "ЯМ · UNCUT");
        assert_eq!(
            format_np_quality_pill(&st),
            ("ЯМ · UNCUT · OPUS".to_owned(), false, true)
        );

        st.current_playback_origin = PlaybackOrigin::YtFallback;
        st.quality_badge.clear();
        assert_eq!(format_np_source(&st, false), "ЯМ → YT");
        assert_eq!(
            format_np_quality_pill(&st),
            ("ЯМ → YT".to_owned(), false, true)
        );
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn now_playing_overlay_clears_cached_insets_on_rebake() {
        use super::NowPlayingOverlay;
        use makepad_widgets::*;

        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();

        let mut overlay = cx.with_vm(|vm| {
            crate::makepad_widgets::script_mod(vm);
            crate::screens::script_mod(vm);
            let value = script_eval!(vm, { mod.widgets.NowPlayingResponsive{} });
            NowPlayingOverlay::script_from_value(vm, value)
        });

        // First portrait layout pass caches portrait safe insets (left=0, right=0).
        overlay.apply_responsive_layout(&mut cx, false, 412.0);
        overlay.compact = Some(false);
        overlay.width_tier = Some(2);
        assert_eq!(overlay.base_left_pad, Some(0.0));
        assert!((overlay.view.layout.padding.left - 24.0).abs() < 0.01);

        // Landscape rotation rebakes SAFE_INSET_PAD_LEFT = 48.0.
        let land_insets = SafeAreaInsets {
            top: 24.0,
            right: 0.0,
            bottom: 24.0,
            left: 48.0,
        };
        cx.display_context.safe_area_insets = land_insets;
        cx.update_safe_inset_script_values(land_insets);
        cx.reload_generation += 1;
        cx.with_vm(|vm| {
            let value = vm.with_reload(|vm| {
                crate::makepad_widgets::script_mod(vm);
                crate::screens::script_mod(vm);
                script_eval!(vm, { mod.widgets.NowPlayingResponsive{} })
            });
            overlay.script_apply(vm, &Apply::Rebake, &mut Scope::empty(), value);
        });

        assert_eq!(overlay.compact, None);
        assert_eq!(overlay.width_tier, None);
        assert_eq!(overlay.base_left_pad, None);
        assert_eq!(overlay.base_right_pad, None);
        assert_eq!(overlay.base_gutter, None);
        assert_eq!(overlay.portrait_bottom_pad, None);

        // Next responsive pass must preserve the rebaked 48dp left cutout inset (+ 24dp gutter = 72dp).
        overlay.apply_responsive_layout(&mut cx, true, 915.0);
        assert!(
            (overlay.view.layout.padding.left - 72.0).abs() < 0.01,
            "NowPlayingOverlay clobbered rebaked landscape left inset: got {}",
            overlay.view.layout.padding.left
        );
    }
}
