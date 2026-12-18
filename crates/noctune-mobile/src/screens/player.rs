//! MiniPlayerView (2.5dp bottom hairline) and responsive NowPlayingOverlay (portrait/landscape,
//! fixed 2-line caption reserve, CarouselMotion, PlayerSlideMotion, and KaraokeFollower).

use crate::gestures::{carousel_commit, pull_destination_with_velocity, pull_offset, Contact};
use crate::motion::{
    carousel_neighbor, slide_progress, CarouselMotion, CarouselStep, PlayerSlideMotion,
};
use crate::runtime;
use crate::state::{
    fmt_time, render_snapshot, ChoiceEntry, ChoiceValue, MobileState, NavRoute, UiAction,
};
use crate::theme::ThemePalette;
use crate::widgets::lists::visible_cover;
use crate::widgets::primitives::{tint, tint_with_border};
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
    pub carousel_frame: Option<NextFrame>,
    pub karaoke_frame: Option<NextFrame>,
    pub karaoke_last_time: f64,
    pub lyrics_rx: Option<mpsc::Receiver<Option<TrackLyrics>>>,
    pub carousel_target: Option<(usize, Track)>,
    pub carousel_artwork: Option<PathBuf>,
}

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.MiniPlayerView = RoundedView{
        new_batch: true
        visible: false
        width: Fill height: 60
        margin: Inset{left: 10 right: 10 top: 4 bottom: 8}
        flow: Overlay
        draw_bg.color: #x232325
        draw_bg.border_radius: 12.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x30303c

        mini_progress := mod.widgets.ProgressFill{}

        View{
            width: Fill height: 60
            padding: Inset{left: 9 right: 6}
            flow: Right spacing: 2
            align: Align{y: 0.5}

            mini_open_hit := View{
                width: Fill height: Fill flow: Overlay clip_x: true
                mini_current := MiniCard{}
                mini_neighbor := MiniCard{visible: false}
                row_pad := mod.widgets.TouchPad{pull_player: true swipe_tracks: true}
            }
            btn_mini_like := TabItem{
                width: 48 height: 48
                liked := View{visible: false width: Fit height: Fit IconHeartFilled{}}
                unliked := View{width: Fit height: Fit IconHeartOutline{}}
                press_pad := mod.widgets.TouchPad{ a11y_name: "Отметить трек сердечком" }
            }
            btn_mini_play := View{
                flow: Overlay
                width: 48 height: 48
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
                width: 48 height: 48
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
            right: mod.widgets.SAFE_INSET_PAD_RIGHT + 22.0
            bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 22.0
            left: mod.widgets.SAFE_INSET_PAD_LEFT + 22.0
        }

        // >= 48dp drag handle touch height with sleek 4dp visual pill
        drag_handle := View{
            width: Fill height: 48 flow: Overlay
            align: Align{x: 0.5 y: 0.45}
            handle_pad := mod.widgets.TouchPad{pull_player: true a11y_name: "Свернуть плеер"}
            RoundedView{ width: 38 height: 4 draw_bg.color: #x4e4e5c draw_bg.border_radius: 1.0 }
        }

        // Top controls bar
        np_top_bar := View{
            width: Fill height: 48
            flow: Right spacing: 8
            align: Align{y: 0.5}
            btn_np_close := View{
                flow: Overlay
                width: 48 height: 48
                align: Center
                show_bg: true
                cursor: MouseCursor.Hand
                draw_bg.color: #x00000000
                IconChevronDown{width: 26 height: 26}
                press_pad := mod.widgets.TouchPad{ a11y_name: "Свернуть плеер" }
            }
            Filler{}
            np_quality_pill := RoundedView{
                width: Fit height: 24
                padding: Inset{left: 11 right: 11}
                align: Center
                draw_bg.color: #x1d1d26
                draw_bg.border_radius: 6.0
                draw_bg.border_size: 1.0
                draw_bg.border_color: #x2c2c38
                np_quality_label := Label{
                    padding: 0
                    text: "FLAC"
                    draw_text.color: #xe4e4ec
                    draw_text.text_style: theme.font_bold{font_size: 10.5}
                }
            }
            Filler{}
            np_eq := GlassPill{
                height: 48 width: 48
                content.padding: 0
                draw_bg.color: #x00000000
                draw_bg.border_color: #x2c2c38
                content.label.text: "EQ"
                press_pad.a11y_name: "Эквалайзер"
            }
            btn_np_lyrics := View{
                flow: Overlay
                width: 48 height: 48
                align: Center
                show_bg: true
                cursor: MouseCursor.Hand
                draw_bg.color: #x00000000
                np_lyrics_off := View{ visible: true width: Fit height: Fit IconLyricsOff{width: 24 height: 24} }
                np_lyrics_on := View{ visible: false width: Fit height: Fit IconLyricsOn{width: 24 height: 24} }
                press_pad := mod.widgets.TouchPad{ a11y_name: "Текст песни" }
            }
        }

        // Responsive body: vertical stack in portrait, two columns in compact/landscape
        np_body := View{
            width: Fill height: Fill
            flow: Down spacing: 8

            np_stage_wrap := View{
                width: Fill height: Fill
                flow: Overlay
                align: Center

                np_cover_stage := RoundedView{
                    flow: Overlay
                    visible: true
                    width: Fill height: Fill
                    draw_bg.color: #x00000000
                    draw_bg.border_radius: 8.0
                    draw_bg.border_size: 0.0
                    draw_bg.border_color: #x2c2c38
                    align: Center
                    clip_x: true
                    art_current := ArtCard{}
                    art_neighbor := ArtCard{visible: false}
                    press_pad := mod.widgets.TouchPad{pull_player: true swipe_tracks: true}
                }

                np_lyrics_stage := View{
                    visible: false
                    width: Fill height: Fill
                    flow: Down spacing: 6
                    lyrics_list := mod.widgets.LyricsList{}
                    lyrics_return := GlassPill{visible: false height: 48 content.label.text: "К текущей строке"}
                    lyrics_retry := GlassPill{visible: false height: 48 content.label.text: "Повторить"}
                }
            }

            np_controls_col := View{
                width: Fill height: Fit
                flow: Down spacing: 8

                // Track Title + Artist + Heart (fixed 2-line caption height so np_cover_stage never jumps mid-swipe)
                View{
                    width: Fill height: Fit
                    flow: Right spacing: 12
                    align: Align{y: 0.5}
                    caption_clip := View{
                        width: Fill height: 84 flow: Overlay clip_x: true clip_y: true
                        align: Align{y: 0.5}
                        caption_current := CaptionCard{}
                        caption_neighbor := CaptionCard{visible: false}
                    }
                    btn_np_like := View{
                        flow: Overlay
                        width: 48 height: 48
                        align: Center
                        show_bg: true
                        cursor: MouseCursor.Hand
                        draw_bg.color: #x00000000
                        np_heart_off := View{ visible: true width: Fit height: Fit IconHeartOutline{width: 26 height: 26} }
                        np_heart_on := View{ visible: false width: Fit height: Fit IconHeartFilled{width: 26 height: 26} }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Отметить трек сердечком" }
                    }
                }

                // SeekBar + Timestamps
                View{
                    width: Fill height: Fit
                    flow: Down spacing: 2
                    np_seek := SeekBar{}
                    View{
                        width: Fill height: Fit
                        padding: Inset{left: 6 right: 6}
                        flow: Right
                        np_pos_label := Label{ padding: 0 text: "0:00" draw_text.color: #x99999f draw_text.text_style: theme.font_regular{font_size: 11.5} }
                        Filler{}
                        np_dur_label := Label{ padding: 0 text: "0:00" draw_text.color: #x99999f draw_text.text_style: theme.font_regular{font_size: 11.5} }
                    }
                }

                // Main Transport Controls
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
                        np_shuf_off := View{ visible: true width: Fit height: Fit IconShuffleOff{} }
                        np_shuf_on := View{ visible: false width: Fit height: Fit IconShuffleOn{} }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Перемешивание" }
                    }
                    btn_np_prev := View{
                        flow: Overlay
                        width: Fill height: 50
                        align: Center
                        show_bg: true
                        cursor: MouseCursor.Hand
                        draw_bg.color: #x00000000
                        IconPrev{width: 32 height: 32}
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Предыдущий трек" }
                    }
                    btn_np_play := RoundedView{
                        flow: Overlay
                        width: 76 height: 60
                        align: Center
                        cursor: MouseCursor.Hand
                        draw_bg.color: #xffcc00
                        draw_bg.border_radius: 10.0
                        draw_bg.border_size: 1.0
                        draw_bg.border_color: #xffe270
                        np_ico_play := View{
                            visible: true width: Fit height: Fit flow: Overlay
                            dark := View{ visible: true width: Fit height: Fit IconPlayDark{width: 34 height: 34} }
                            light := View{ visible: false width: Fit height: Fit IconPlayWhite{width: 34 height: 34} }
                        }
                        np_ico_pause := View{
                            visible: false width: Fit height: Fit flow: Overlay
                            dark := View{ visible: true width: Fit height: Fit IconPauseDark{width: 34 height: 34} }
                            light := View{ visible: false width: Fit height: Fit IconPauseWhite{width: 34 height: 34} }
                        }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Воспроизведение или пауза" }
                    }
                    btn_np_next := View{
                        flow: Overlay
                        width: Fill height: 50
                        align: Center
                        show_bg: true
                        cursor: MouseCursor.Hand
                        draw_bg.color: #x00000000
                        IconNext{width: 32 height: 32}
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Следующий трек" }
                    }
                    btn_np_repeat := View{
                        flow: Overlay
                        width: Fill height: 48
                        align: Center
                        show_bg: true
                        cursor: MouseCursor.Hand
                        draw_bg.color: #x00000000
                        np_rep_off := View{ visible: true width: Fit height: Fit IconRepeatOff{} }
                        np_rep_on := View{ visible: false width: Fit height: Fit IconRepeatOn{} }
                        press_pad := mod.widgets.TouchPad{ a11y_name: "Повтор" }
                    }
                }

                // Bottom actions row
                View{
                    width: Fill height: 48 flow: Right spacing: 6
                    btn_np_queue := SubtleBtn{
                        draw_bg.color: #x49395f
                        draw_bg.border_color: #x614e7c
                        content.label.draw_text.color: #xf3e7ff
                        width: Fill height: 48
                        content.label.text: "Очередь"
                        press_pad.a11y_name: "Очередь"
                    }
                    btn_np_offline := SubtleBtn{
                        width: Fill height: 48
                        content.label.text: "Скачать"
                        press_pad.a11y_name: "Сохранить для офлайна"
                    }
                    btn_np_more := HeaderIcon{
                        show_bg: true draw_bg.color: #x00000000
                        IconMore{width: 26 height: 26}
                        press_pad.a11y_name: "Действия с треком"
                    }
                }
            }
        }
    }

    mod.widgets.NowPlayingOverlay = View{
        visible: false
        width: Fill height: Fill
        flow: Overlay
        show_bg: true
        draw_bg +: {
            bg_color: instance(#x06060a)
            glow_color: instance(#x241922)
            pixel: fn() {
                let uv = self.pos
                let d = length((uv - vec2(0.5, 0.28)) * vec2(1.0, 1.25))
                let glow = exp(-d * d * 2.4)
                let col = mix(self.bg_color.rgb, self.glow_color.rgb, glow * 0.55)
                return vec4(col.x, col.y, col.z, 1.0)
            }
        }
        mod.widgets.NowPlayingResponsive{}
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct NowPlayingOverlay {
    #[deref]
    view: View,
    #[rust]
    compact: Option<bool>,
    #[rust]
    portrait_bottom_pad: Option<f64>,
}

impl NowPlayingOverlay {
    fn apply_responsive_layout(&mut self, cx: &mut Cx, compact: bool) {
        let base_bottom = *self
            .portrait_bottom_pad
            .get_or_insert(self.view.layout.padding.bottom);
        self.view.layout.spacing = if compact { 2.0 } else { 4.0 };
        self.view.layout.padding.bottom = if compact {
            (base_bottom - 16.0).max(6.0)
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
            transport.walk.height = Size::Fixed(if compact { 52.0 } else { 68.0 });
        }
        if let Some(mut caption) = self.view.view(cx, ids!(caption_clip)).borrow_mut() {
            caption.walk.height = Size::Fixed(if compact { 62.0 } else { 84.0 });
        }
        if let Some(mut play_btn) = self.view.view(cx, ids!(btn_np_play)).borrow_mut() {
            play_btn.walk.height = Size::Fixed(if compact { 48.0 } else { 60.0 });
        }
    }
}

impl Widget for NowPlayingOverlay {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let rect = cx.peek_walk_turtle(walk);
        if rect.size.x.is_finite() && rect.size.y.is_finite() && rect.size.y > 0.0 {
            let compact = is_compact_layout(rect.size.x, rect.size.y);
            if self.compact != Some(compact) {
                self.compact = Some(compact);
                self.apply_responsive_layout(cx, compact);
            }
        }
        self.view.draw_walk(cx, scope, walk)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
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
    driver.carousel_frame = None;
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
        .cover_url(400)
        .and_then(|u| visible_cover(&u))
        .or_else(|| {
            let snap = render_snapshot().read();
            track
                .cover_url(200)
                .and_then(|u| snap.cover_paths.get(&u).cloned())
        });
    let image = ui.image(cx, id);
    if let Some(p) = path {
        if image.load_image_file_by_path_async(cx, &p).is_ok() {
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
    preview_cover(ui, cx, state, driver);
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
    let next = dx < 0;
    if dx != 0
        && state
            .carousel
            .as_ref()
            .is_none_or(|c| next != (c.dir < 0.0))
    {
        begin_swipe(ui, cx, state, driver, next);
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
    let reduce_motion = render_snapshot().read().reduce_motion;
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
            driver.carousel_frame = Some(cx.new_next_frame());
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
    move_player(ui, cx, 0.0, 0.0);
    ui.view(cx, ids!(player_shade)).set_visible(cx, false);
    ui.view(cx, ids!(shell_view))
        .set_visible(cx, !state.now_playing_open);
    ui.view(cx, ids!(now_playing_overlay))
        .set_visible(cx, state.now_playing_open);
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
        if slide.reduce_motion || slide.height <= 1.0 || state.suspended {
            finish_slide(ui, cx, state, driver);
        } else {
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
    ui.view(cx, ids!(shell_view)).set_visible(cx, true);
    ui.view(cx, ids!(player_shade)).set_visible(cx, true);
    ui.view(cx, ids!(now_playing_overlay)).set_visible(cx, true);
    let motion = PlayerSlideMotion::start(opening, from, height, reduce_motion);
    move_player(ui, cx, motion.offset(), motion.scrim_alpha());
    state.player_slide = Some(motion);
    driver.slide_frame = Some(cx.new_next_frame());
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
            ui.view(cx, ids!(shell_view)).set_visible(cx, true);
            ui.view(cx, ids!(player_shade)).set_visible(cx, true);
            ui.view(cx, ids!(now_playing_overlay)).set_visible(cx, true);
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
    runtime::spawn(async move {
        let lyrics = match client {
            Some(client) => client.get_lyrics(&track_id).await.ok(),
            None => None,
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
    let Some(result) = driver
        .lyrics_rx
        .as_ref()
        .and_then(|r| r.try_recv().ok())
    else {
        return;
    };
    driver.lyrics_rx = None;
    let failed = result.is_none();
    {
        let mut snap = render_snapshot().write();
        snap.lyrics_loading = false;
        snap.lyrics_failed = failed;
        let mut filtered = result.filter(|l| Some(&l.track_id) == snap.lyrics_track_id.as_ref());
        if let Some(lyrics) = filtered.as_mut().filter(|l| l.synced) {
            lyrics
                .lines
                .sort_by(|a, b| a.time_secs.total_cmp(&b.time_secs));
        }
        snap.lyrics = filtered.map(Arc::new);
    }
    ui.view(cx, ids!(lyrics_retry)).set_visible(cx, failed);
    ui.widget(cx, ids!(np_lyrics_stage)).redraw(cx);
    if let Some(core) = core {
        sync_lyrics(ui, cx, state, driver, core.live_position_secs(), Some(core));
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
    driver.karaoke_frame = Some(cx.new_next_frame());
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
    if let Some(core) = core {
        let st = core.state.read();
        state.karaoke.follow_enabled = st.settings.mobile_follow_lyrics;
        state.karaoke.offset_secs = st.settings.mobile_lyrics_offset_ms as f64 / 1000.0;
    }
    update_active_lyric_line(ui, cx, state, live_pos);
    if driver.karaoke_frame.is_none() {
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
        if let Some(slide) = state.player_slide.as_mut() {
            let dt = 0.016;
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
        if let Some(carousel) = state.carousel.as_mut() {
            let target = carousel.target_index;
            let source_rev = carousel.source_revision;
            let source_idx = carousel.source_index;
            let source_id = carousel.source_track_id.clone();
            match carousel.advance(0.016) {
                CarouselStep::Active => {
                    place_cards(ui, cx, carousel);
                    driver.carousel_frame = Some(cx.new_next_frame());
                }
                CarouselStep::Clear => {
                    clear_carousel(ui, cx, state, driver);
                }
                CarouselStep::CommitSkip { to_next } => {
                    place_cards(ui, cx, carousel);
                    skip_track(to_next, source_rev, source_idx, source_id, target);
                    driver.carousel_frame = Some(cx.new_next_frame());
                }
            }
        }
    }

    // 3. KaraokeFollower
    if driver.karaoke_frame.is_some_and(|f| ne.set.contains(&f)) {
        driver.karaoke_frame = None;
        if !state.lyrics_open || !state.now_playing_open || state.suspended {
            return;
        }
        let Some(core) = core else {
            return;
        };
        if !render_snapshot()
            .read()
            .lyrics
            .as_ref()
            .is_some_and(|l| l.synced)
        {
            return;
        }
        let dt = if driver.karaoke_last_time <= 0.0 {
            0.0
        } else {
            (ne.time - driver.karaoke_last_time).clamp(0.0, 0.05)
        };
        driver.karaoke_last_time = ne.time;
        update_active_lyric_line(ui, cx, state, core.live_position_secs());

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
                    state.karaoke.remaining_center_secs -= dt;
                    state.karaoke.auto_scrolling =
                        delta.abs() > 0.6 && state.karaoke.remaining_center_secs > 0.0;
                } else {
                    rows.set_first_id_and_scroll(id.saturating_sub(1), 0.0);
                    state.karaoke.remaining_center_secs -= dt;
                    state.karaoke.auto_scrolling = state.karaoke.remaining_center_secs > 0.0;
                }
            }
            list.redraw(cx);
        } else if fade {
            list.redraw(cx);
        }

        if core.state.read().is_playing
            || fade
            || state.karaoke.auto_scrolling
            || (state.karaoke.is_manual() && state.karaoke.follow_enabled)
        {
            driver.karaoke_frame = Some(cx.new_next_frame());
        }
    }
}

pub(crate) fn sync(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    core: Option<&PlayerCore>,
) {
    let Some(core) = core else {
        return;
    };
    let live_pos = core.live_position_secs();
    let st = core.state.read();
    let show_mini =
        st.current_track.is_some() && !(state.route == NavRoute::Queue && !state.queue_show_played);
    ui.view(cx, ids!(mini_player)).set_visible(cx, show_mini);

    if let Some(ref tr) = st.current_track {
        let frac = if st.duration_secs > 0.5 {
            (live_pos / st.duration_secs).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let display_pos = {
            let mut snap = render_snapshot().write();
            snap.progress_frac = frac;
            if snap.seek_dragging {
                snap.seek_preview_frac as f64 * st.duration_secs
            } else {
                live_pos
            }
        };

        let saved = st.offline_tracks.iter().any(|(t, _)| t.id == tr.id);
        ui.label(cx, ids!(btn_np_offline.label))
            .set_text(cx, if saved { "Скачано" } else { "Скачать" });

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
        ui.label(cx, ids!(mini_current.mini_artist))
            .set_text(cx, &tr.artist_names());
        ui.view(cx, ids!(mini_ico_play))
            .set_visible(cx, !st.is_playing);
        ui.view(cx, ids!(mini_ico_pause))
            .set_visible(cx, st.is_playing);

        let is_liked = st.liked_ids.contains(&tr.id);
        ui.view(cx, ids!(btn_mini_like.liked))
            .set_visible(cx, is_liked);
        ui.view(cx, ids!(btn_mini_like.unliked))
            .set_visible(cx, !is_liked);

        ui.label(cx, ids!(caption_current.np_title))
            .set_text(cx, &tr.display_title());
        ui.label(cx, ids!(caption_current.np_artist))
            .set_text(cx, &tr.artist_names());
        ui.view(cx, ids!(np_heart_off)).set_visible(cx, !is_liked);
        ui.view(cx, ids!(np_heart_on)).set_visible(cx, is_liked);
        ui.view(cx, ids!(np_ico_play))
            .set_visible(cx, !st.is_playing);
        ui.view(cx, ids!(np_ico_pause))
            .set_visible(cx, st.is_playing);
        ui.view(cx, ids!(np_lyrics_off))
            .set_visible(cx, !state.lyrics_open);
        ui.view(cx, ids!(np_lyrics_on))
            .set_visible(cx, state.lyrics_open);

        let shuf_on = st.shuffle || st.smart_shuffle;
        ui.view(cx, ids!(np_shuf_off)).set_visible(cx, !shuf_on);
        ui.view(cx, ids!(np_shuf_on)).set_visible(cx, shuf_on);
        let rep_on = st.repeat != RepeatMode::None;
        ui.view(cx, ids!(np_rep_off)).set_visible(cx, !rep_on);
        ui.view(cx, ids!(np_rep_on)).set_visible(cx, rep_on);

        ui.label(cx, ids!(np_quality_label)).set_text(
            cx,
            if st.quality_badge.is_empty() {
                "Аудио"
            } else {
                &st.quality_badge
            },
        );
        ui.label(cx, ids!(np_pos_label))
            .set_text(cx, &fmt_time(display_pos));
        ui.label(cx, ids!(np_dur_label))
            .set_text(cx, &fmt_time(st.duration_secs));

        let resolved_cover = {
            let snap = render_snapshot().read();
            tr.cover_url(400)
                .and_then(|u| snap.cover_paths.get(&u).cloned())
                .or_else(|| {
                    tr.cover_url(200)
                        .and_then(|u| snap.cover_paths.get(&u).cloned())
                })
                .or_else(|| st.current_cover_path.clone())
        };
        ui.view(cx, ids!(mini_current.cover_wrap.placeholder))
            .set_visible(cx, resolved_cover.is_none());
        ui.widget(cx, ids!(mini_current.cover_wrap.mini_cover))
            .set_visible(cx, resolved_cover.is_some());
        ui.widget(cx, ids!(art_current.np_cover))
            .set_visible(cx, resolved_cover.is_some());
        ui.view(cx, ids!(art_current.np_placeholder))
            .set_visible(cx, resolved_cover.is_none());

        if let Some(ref p) = resolved_cover {
            let _ = ui
                .image(cx, ids!(mini_current.cover_wrap.mini_cover))
                .load_image_file_by_path_async(cx, p);
            let _ = ui
                .image(cx, ids!(art_current.np_cover))
                .load_image_file_by_path_async(cx, p);
            let _ = ui
                .image(cx, ids!(queue_now_cover))
                .load_image_file_by_path_async(cx, p);
        } else if let Some(url) = tr.cover_url(400) {
            let _ = visible_cover(&url);
        }
    }

    let guest = st.jam.role == JamRole::Guest;
    ui.view(cx, ids!(btn_np_more)).set_visible(cx, !guest);
    ui.label(cx, ids!(np_eq.label)).set_text(
        cx,
        if st.settings.eq.enabled {
            "EQ •"
        } else {
            "EQ"
        },
    );
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    tint_with_border(
        cx,
        ui.widget(cx, ids!(mini_player)),
        palette.bg_input,
        palette.border_subtle,
    );
    ui.label(cx, ids!(mini_current.mini_title))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(mini_current.mini_artist))
        .set_text_color(cx, palette.text_muted);

    let mut np = ui.widget(cx, ids!(now_playing_overlay));
    script_apply_eval!(cx, np, {
        draw_bg +: {
            bg_color: #(palette.bg_outer)
            glow_color: #(palette.accent_surface)
        }
    });

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_np_play)),
        palette.accent_primary,
        palette.accent_hover,
    );
    let white_ink = palette.on_accent_hex == 0xffffff;
    ui.view(cx, ids!(np_ico_play.dark))
        .set_visible(cx, !white_ink);
    ui.view(cx, ids!(np_ico_play.light))
        .set_visible(cx, white_ink);
    ui.view(cx, ids!(np_ico_pause.dark))
        .set_visible(cx, !white_ink);
    ui.view(cx, ids!(np_ico_pause.light))
        .set_visible(cx, white_ink);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(np_quality_pill)),
        palette.bg_card,
        palette.border_subtle,
    );
    ui.label(cx, ids!(np_quality_label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(np_eq)),
        palette.bg_card,
        palette.border_subtle,
    );
    ui.label(cx, ids!(np_eq.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_np_queue)),
        palette.accent_surface,
        palette.border_strong,
    );
    ui.label(cx, ids!(btn_np_queue.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(btn_np_offline)),
        palette.bg_elevated,
        palette.border_subtle,
    );
    ui.label(cx, ids!(btn_np_offline.label))
        .set_text_color(cx, palette.text_primary);

    tint_with_border(
        cx,
        ui.widget(cx, ids!(lyrics_return)),
        palette.bg_elevated,
        palette.border_subtle,
    );
    ui.label(cx, ids!(lyrics_return.label))
        .set_text_color(cx, palette.text_primary);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(lyrics_retry)),
        palette.bg_elevated,
        palette.border_subtle,
    );
    ui.label(cx, ids!(lyrics_retry.label))
        .set_text_color(cx, palette.text_primary);

    ui.widget(cx, ids!(mini_progress)).redraw(cx);
    ui.widget(cx, ids!(np_seek)).redraw(cx);
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    let mut out = Vec::new();
    let is_guest =
        runtime::get_core().is_some_and(|core| core.state.read().jam.role == JamRole::Guest);

    if state.now_playing_open && state.lyrics_open {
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
                    if core.state.read().jam.role != JamRole::Guest {
                        runtime::spawn(async move {
                            core.seek_secs(t).await;
                        });
                        out.push(UiAction::FollowLyricsNow);
                    }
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

    if tapped(ui.widget(cx, ids!(np_eq)), actions, cx) {
        state.eq_from_player = state.now_playing_open;
        state.eq_origin = Some(state.route);
        state.now_playing_open = false;
        ui.view(cx, ids!(now_playing_overlay)).set_visible(cx, false);
        ui.view(cx, ids!(shell_view)).set_visible(cx, true);
        return vec![UiAction::Navigate(NavRoute::Equalizer)];
    }

    let motion = if state.now_playing_open {
        contact(ui.widget(cx, ids!(np_cover_stage.press_pad)), actions)
    } else {
        contact(ui.widget(cx, ids!(mini_open_hit.row_pad)), actions)
    };

    if !state.now_playing_open && motion == Contact::Up {
        return vec![UiAction::SlidePlayer(true), UiAction::SyncUi];
    }
    if !state.now_playing_open && motion == Contact::Tap {
        return vec![UiAction::SlidePlayer(true), UiAction::SyncUi];
    }

    let open_queue = tapped(ui.widget(cx, ids!(btn_np_queue)), actions, cx);
    let pull_down = contact(ui.widget(cx, ids!(handle_pad)), actions) == Contact::Down;
    if (state.now_playing_open && (motion == Contact::Down || pull_down))
        || open_queue
        || tapped(ui.widget(cx, ids!(btn_np_close)), actions, cx)
    {
        if open_queue {
            out.push(UiAction::Navigate(NavRoute::Queue));
        }
        out.push(UiAction::SlidePlayer(false));
        return out;
    }

    if (motion == Contact::Tap && state.now_playing_open && !state.lyrics_open)
        || tapped(ui.widget(cx, ids!(btn_np_lyrics)), actions, cx)
    {
        return vec![UiAction::ToggleLyrics];
    }

    if tapped(ui.widget(cx, ids!(btn_np_more)), actions, cx) {
        let sleep = runtime::get_core().and_then(|core| {
            let st = core.state.read();
            if st.sleep_after_current {
                Some("После трека".to_owned())
            } else {
                st.sleep_timer_end_ts.map(|end| {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs() as i64;
                    format!("{} мин", ((end - now).max(0) + 59) / 60)
                })
            }
        });
        return vec![UiAction::OpenChoices {
            title: "Действия с треком".into(),
            hint: String::new(),
            options: vec![
                ChoiceEntry::new(ChoiceValue::TrackWave, "Волна по треку", false),
                ChoiceEntry::new(ChoiceValue::MixNow, "Свести со следующим", false),
                ChoiceEntry::new(
                    ChoiceValue::SleepMenu,
                    sleep
                        .map(|v| format!("Таймер сна · {v}"))
                        .unwrap_or_else(|| "Таймер сна".into()),
                    false,
                ),
            ],
        }];
    }

    if tapped(ui.widget(cx, ids!(btn_mini_play)), actions, cx)
        || tapped(ui.widget(cx, ids!(btn_np_play)), actions, cx)
    {
        if is_guest {
            return vec![UiAction::ShowToast(
                "Воспроизведением управляет ведущий Jam".into(),
            )];
        }
        return vec![UiAction::TogglePlayPause];
    }
    if tapped(ui.widget(cx, ids!(btn_mini_next)), actions, cx)
        || tapped(ui.widget(cx, ids!(btn_np_next)), actions, cx)
    {
        if is_guest {
            return vec![UiAction::ShowToast(
                "Воспроизведением управляет ведущий Jam".into(),
            )];
        }
        return vec![UiAction::NextTrack];
    }
    if tapped(ui.widget(cx, ids!(btn_np_prev)), actions, cx) {
        if is_guest {
            return vec![UiAction::ShowToast(
                "Воспроизведением управляет ведущий Jam".into(),
            )];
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
            return vec![UiAction::ShowToast(
                "Воспроизведением управляет ведущий Jam".into(),
            )];
        }
        return vec![UiAction::CycleShuffle];
    }
    if tapped(ui.widget(cx, ids!(btn_np_repeat)), actions, cx) {
        if is_guest {
            return vec![UiAction::ShowToast(
                "Воспроизведением управляет ведущий Jam".into(),
            )];
        }
        return vec![UiAction::CycleRepeat];
    }
    if tapped(ui.widget(cx, ids!(btn_np_offline)), actions, cx) {
        if let Some(core) = runtime::get_core() {
            if let Some(track) = core.state.read().current_track.clone() {
                if core
                    .state
                    .read()
                    .offline_tracks
                    .iter()
                    .any(|(item, _)| item.id == track.id)
                {
                    return vec![UiAction::ShowToast("Трек уже доступен офлайн".into())];
                }
                return vec![UiAction::DownloadOffline(track)];
            }
        }
        return Vec::new();
    }

    let seek_uid = ui.widget(cx, ids!(np_seek)).widget_uid();
    if let SeekBarAction::Seeked(val) = actions.find_widget_action(seek_uid).cast() {
        if is_guest {
            render_snapshot().write().seek_dragging = false;
            return Vec::new();
        }
        return vec![UiAction::SeekFraction(val)];
    }

    out
}

#[cfg(test)]
mod tests {
    use super::is_compact_layout;

    #[test]
    fn responsive_layout_threshold_detects_portrait_and_landscape() {
        assert!(!is_compact_layout(360.0, 780.0));
        assert!(!is_compact_layout(320.0, 680.0));
        assert!(is_compact_layout(780.0, 360.0));
        assert!(is_compact_layout(480.0, 480.0));
        assert!(is_compact_layout(540.0, 420.0));
    }
}
