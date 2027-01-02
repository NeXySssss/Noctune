//! Home screen (M1 Главная): Noctune Monolith header, matte WaveHero, frameless Collection rows, and vinyl shelves.

#[path = "classic/home.rs"]
pub(crate) mod classic;

use crate::gestures::Contact;
use crate::runtime;
use crate::state::{LibrarySubTab, MobileState, NavRoute, UiAction, plural_ru, render_snapshot};
use crate::theme::ThemePalette;
use crate::widgets::{contact, tapped, tint, tint_with_border};
use makepad_widgets::*;
use noctune_api::{AudioQuality, Track};
use noctune_core::{JamRole, PlayerCore};
use std::sync::atomic::{AtomicBool, Ordering};

static LAST_HEADER_MINT: AtomicBool = AtomicBool::new(true);
static WAVE_LAUNCHING: AtomicBool = AtomicBool::new(false);

struct WaveLaunchGuard;

impl Drop for WaveLaunchGuard {
    fn drop(&mut self) {
        WAVE_LAUNCHING.store(false, Ordering::Release);
    }
}

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.HomeBodyBase = #(HomeBody::register_widget(vm))
    mod.widgets.HomeBody = set_type_default() do mod.widgets.HomeBodyBase{
        width: Fill height: Fit
        flow: Down spacing: 0
        padding: Inset{bottom: 28}

        home_header := View{
            width: Fill height: 56
            padding: Inset{left: 24 right: 24}
            flow: Right spacing: 6 align: Align{y: 0.5}
            brand := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: "Noctune"
                draw_text.color: #xf3efe8
                draw_text.text_style: theme.font_bold{font_size: 17.25}
            }
            home_quality := View{
                width: Fit height: Fit
                flow: Right spacing: 5 align: Align{y: 0.5}
                home_quality_dot := RoundedView{
                    width: 5 height: 5
                    draw_bg.color: #x38d9a9
                    draw_bg.border_radius: 1.25
                }
                home_quality_lbl := Label{
                    padding: 0 text: "FLAC"
                    draw_text.color: #x9c9891
                    draw_text.text_style: theme.font_code{font_size: 8.25}
                }
            }
            shortcut_tree := TabItem{
                visible: false width: 48 height: 48
                Vector{
                    width: 24 height: 24 viewbox: vec4(0 0 32 32)
                    Path{d: "M16 4L24 15H21L28 25Q16 30 4 25L11 15H8Z" fill: #x51d4a0 stroke: false}
                    Path{d: "M16 5L24 15Q16 18 8 15Z" fill: #x99edbb stroke: false}
                    Path{d: "M16 0L17.6 3.8L22 4.2L18.6 7L19.6 11L16 8.8L12.4 11L13.4 7L10 4.2L14.4 3.8Z" fill: #xffd44a stroke: false}
                    Path{d: "M14 26V30H18V26Z" fill: #xf7c37a stroke: false}
                    Path{d: "M12 19a2 2 0 1 0 0 4a2 2 0 1 0 0-4M20 16a2 2 0 1 0 0 4a2 2 0 1 0 0-4" fill: #xff666b stroke: false}
                }
                press_pad := TouchPad{ a11y_name: "Музыкальная ёлка" }
            }
            shortcut_stats := TabItem{
                width: Fit height: 48
                View{
                    width: Fit height: Fit flow: Right spacing: 6 align: Center
                    padding: Inset{left: 6 right: 0}
                    IconStats{ width: 16 height: 16 }
                    shortcut_stats_lbl := Label{
                        padding: 0 text: "Итоги"
                        draw_text.color: #xf3efe8
                        draw_text.text_style: theme.font_bold{font_size: 9.75}
                    }
                }
                press_pad := TouchPad{ a11y_name: "Статистика прослушиваний" }
            }
            shortcut_search := TabItem{
                width: 48 height: 48
                IconSearchOn{ width: 22 height: 22 }
                press_pad := TouchPad{ a11y_name: "Поиск" }
            }
        }

        light_strip := View{
            visible: false
            width: Fill height: 36
            margin: Inset{top: 2 bottom: 2}
            clip_x: true clip_y: true
            WinterLayer{bulbs: true}
        }

        wave_hero_card := RoundedView{
            width: Fill height: Fit
            margin: Inset{left: 20 right: 20 top: 8}
            flow: Down spacing: 0
            clip_x: true clip_y: true
            draw_bg.color: #x111114
            draw_bg.border_radius: 9.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #xffffff12

            wave_stage := View{
                width: Fill height: 132
                flow: Overlay

                wave_orb := WaveOrb{ width: Fill height: Fill }

                View{
                    width: Fill height: Fill
                    flow: Right spacing: 14
                    align: Align{y: 0.5}
                    padding: Inset{left: 18 right: 20 top: 14 bottom: 14}

                    View{
                        width: Fill height: Fit
                        flow: Down spacing: 4

                        wave_kicker_lbl := Label{
                            width: Fill padding: 0
                            max_lines: 1 text_overflow: Ellipsis
                            text: "ПЕРСОНАЛЬНЫЙ ПОТОК"
                            draw_text.color: #xff6b2c
                            draw_text.text_style: theme.font_code{font_size: 8.25}
                        }

                        wave_title_lbl := Label{
                            width: Fill padding: 0
                            max_lines: 1 text_overflow: Ellipsis
                            text: "Моя волна"
                            draw_text.color: #xf3efe8
                            draw_text.text_style: theme.font_bold{font_size: 17.5}
                        }

                        wave_sub_lbl := Label{
                            width: Fill padding: Inset{top: 1}
                            max_lines: 2 text_overflow: Ellipsis
                            text: "Бесконечный поток под ваш вкус"
                            draw_text.color: #x9c9891
                            draw_text.text_style: theme.font_regular{font_size: 9.25}
                        }
                    }

                    wave_play_disc := RoundedView{
                        width: 58 height: 58 align: Center flow: Overlay
                        draw_bg.color: #xf3efe8
                        draw_bg.border_radius: 14.5
                        draw_bg.border_size: 0.0
                        draw_bg.border_color: #x00000000
                        wave_pad := TouchPad{
                            width: Fill height: Fill radius: 14.5
                            a11y_name: "Моя волна, воспроизведение или пауза"
                        }
                        wave_play_ico := View{
                            visible: true width: Fit height: Fit
                            dark := View{ visible: true width: Fit height: Fit IconPlayDark{ width: 22 height: 22 } }
                            light := View{ visible: false width: Fit height: Fit IconPlayWhite{ width: 22 height: 22 } }
                        }
                        wave_pause_ico := View{
                            visible: false width: Fit height: Fit
                            dark := View{ visible: true width: Fit height: Fit IconPauseDark{ width: 22 height: 22 } }
                            light := View{ visible: false width: Fit height: Fit IconPauseWhite{ width: 22 height: 22 } }
                        }
                    }
                }
            }

            wave_resume := View{
                visible: false width: Fill height: Fit
                flow: Down spacing: 0
                View{
                    width: Fill height: 1 padding: Inset{left: 18 right: 18}
                    wave_resume_div := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }
                }
                View{
                    width: Fill height: 50
                    flow: Right align: Align{y: 0.5}
                    padding: Inset{left: 18 right: 6}
                    btn_wave_resume := TabItem{
                        height: 48
                        View{
                            width: Fill height: Fit flow: Right spacing: 10 align: Align{y: 0.5}
                            IconPlayWhite{ width: 14 height: 14 }
                            View{
                                width: Fill height: Fit flow: Down spacing: 1
                                resume_title := Label{
                                    width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                    draw_text.color: #xf3efe8
                                    draw_text.text_style: theme.font_bold{font_size: 9.75}
                                }
                                resume_artist := Note{ max_lines: 1 text_overflow: Ellipsis }
                            }
                        }
                        press_pad := TouchPad{ a11y_name: "Продолжить трек волны" }
                    }
                    btn_wave_like := TabItem{
                        width: 44 height: 48
                        liked := View{ visible: false width: Fit height: Fit IconHeartFilled{} }
                        unliked := View{ width: Fit height: Fit IconHeartOutline{} }
                        press_pad := TouchPad{ a11y_name: "Нравится трек волны" }
                    }
                }
            }

            View{
                width: Fill height: 1 padding: Inset{left: 18 right: 18}
                wave_tune_div := SolidView{ width: Fill height: 1 draw_bg.color: #xffffff0f }
            }

            btn_wave_tune := TabItem{
                width: Fill height: 48
                content := View{
                    width: Fill height: Fill
                    padding: Inset{left: 18 right: 18}
                    flow: Right spacing: 8 align: Align{y: 0.5}
                    IconWave{ width: 16 height: 16 }
                    label := Label{
                        width: Fill padding: 0
                        max_lines: 1 text_overflow: Ellipsis
                        text: "Настроить волну · На двоих"
                        draw_text.color: #xf3efe8
                        draw_text.text_style: theme.font_bold{font_size: 9.75}
                    }
                    IconChevronRightAmber{ width: 14 height: 14 }
                }
                press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Настроить волну" }
            }
        }

        // Section: КОЛЛЕКЦИЯ (4 frameless 50dp rows on #08080A)
        home_coll_header := View{
            width: Fill height: Fit
            padding: Inset{left: 24 right: 24 top: 20 bottom: 4}
            home_title_collection := Label{
                padding: 0
                text: "КОЛЛЕКЦИЯ"
                draw_text.color: #x8a8680
                draw_text.text_style: theme.font_code{font_size: 8.25}
            }
        }
        home_coll_list := View{
            width: Fill height: Fit
            padding: Inset{left: 24 right: 24}
            flow: Down spacing: 0

            home_coll_card := RoundedView{
                width: Fill height: Fit
                flow: Down spacing: 0
                padding: 0
                draw_bg.color: #x00000000
                draw_bg.border_radius: 0.0
                draw_bg.border_size: 0.0
                draw_bg.border_color: #x00000000

                row_home_likes := CollectionRow{
                    content.row_top.icon_box +: { IconHeartFilled{ width: 16 height: 16 } }
                    content.row_top.body.title.text: "Мне нравится"
                    content.row_top.body.sub.text: ""
                }
                go_ai := CollectionRow{
                    content.row_top.icon_box +: { IconSpark{ width: 16 height: 16 } }
                    content.row_top.body.title.text: "Плейлист с ИИ"
                    content.row_top.body.sub.text: "по описанию"
                    press_pad.a11y_name: "Создать плейлист с ИИ"
                }
                row_home_dj := CollectionRow{
                    content.row_top.icon_box +: { IconSlidersOn{ width: 16 height: 16 } }
                    content.row_top.body.title.text: "DJ-сет"
                    content.row_top.body.sub.text: "плавные переходы"
                }
                row_home_smart := CollectionRow{
                    content.row_top.icon_box +: { IconShuffleOff{ width: 16 height: 16 } }
                    content.row_top.body.title.text: "Умный микс"
                    content.row_top.body.sub.text: "любимое и новое"
                    content.div_wrap.visible: false
                }
            }
        }

        // Section: НОВЫЕ РЕЛИЗЫ
        releases_section := View{
            visible: false
            width: Fill height: Fit
            flow: Down spacing: 0
            releases_header := View{
                width: Fill height: Fit
                padding: Inset{left: 24 right: 24 top: 18 bottom: 4}
                flow: Right spacing: 8 align: Align{y: 0.5}
                home_title_releases := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: "НОВЫЕ РЕЛИЗЫ"
                    draw_text.color: #x8a8680
                    draw_text.text_style: theme.font_code{font_size: 8.25}
                }
                btn_home_releases_filter := TabItem{
                    width: Fit height: 48
                    lbl := Label{
                        padding: Inset{left: 8 right: 0}
                        text: "Все"
                        draw_text.color: #xff6b2c
                        draw_text.text_style: theme.font_bold{font_size: 9.0}
                    }
                    press_pad := TouchPad{ width: Fill height: Fill a11y_name: "Фильтр новых релизов" }
                }
            }
            releases_carousel_wrap := View{
                width: Fill height: Fit
                releases_carousel := NewReleasesCarousel{}
            }
        }

        // Section: БЫСТРЫЙ ВЫБОР / ТРЕКИ С ГЛАВНОЙ (YT Quick Picks / Trending / Chart)
        chart_tracks_section := View{
            visible: false
            width: Fill height: Fit
            flow: Down spacing: 0
            chart_tracks_header := View{
                width: Fill height: Fit
                padding: Inset{left: 24 right: 24 top: 18 bottom: 10}
                home_title_chart_tracks := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: "БЫСТРЫЙ ВЫБОР"
                    draw_text.color: #x8a8680
                    draw_text.text_style: theme.font_code{font_size: 8.25}
                }
            }
            chart_tracks_carousel := ChartTracksCarousel{}
        }

        // Section: ДЛЯ ВАС · ПРЕСЕТЫ ВОЛНЫ
        editorial_section := View{
            visible: false
            width: Fill height: Fit
            flow: Down spacing: 0
            editorial_header := View{
                width: Fill height: Fit
                padding: Inset{left: 24 right: 24 top: 18 bottom: 10}
                home_title_editorial := Label{
                    padding: 0
                    text: "ДЛЯ ВАС · ПРЕСЕТЫ ВОЛНЫ"
                    draw_text.color: #x8a8680
                    draw_text.text_style: theme.font_code{font_size: 8.25}
                }
            }
            editorial_carousel := EditorialCarousel{}
        }

        // Section: ВАШИ ПЛЕЙЛИСТЫ
        playlists_section := View{
            visible: true
            width: Fill height: Fit
            flow: Down spacing: 0
            playlists_header := View{
                width: Fill height: Fit
                padding: Inset{left: 24 right: 24 top: 18 bottom: 10}
                home_title_playlists := Label{
                    padding: 0
                    text: "ВАШИ ПЛЕЙЛИСТЫ"
                    draw_text.color: #x8a8680
                    draw_text.text_style: theme.font_code{font_size: 8.25}
                }
            }
            playlists_carousel := PlaylistsCarousel{}
        }
    }

    // The entire masthead belongs to the feed, including the seasonal strip.
    mod.widgets.HomePage = ScrollYView{
        scroll_bars.scroll_bar_y.bounce_at_start: false
        scroll_bars.scroll_bar_y.bounce_at_end: false
        visible: true
        width: Fill height: Fill
        flow: Down spacing: 0
        clip_x: true clip_y: true
        home_scroll_body := mod.widgets.HomeBody{}
    }
}

#[derive(Script, Widget)]
pub struct HomeBody {
    #[deref]
    view: View,
    #[rust]
    viewport_tier: Option<u8>,
}

impl ScriptHook for HomeBody {
    fn on_after_apply(
        &mut self,
        _vm: &mut ScriptVm,
        apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        if apply.is_reload() {
            self.viewport_tier = None;
        }
    }
}

impl HomeBody {
    fn apply_responsive(&mut self, cx: &mut Cx, width: f64) {
        let narrow = width < 380.0;
        let ultra_narrow = width < 350.0;
        let gutter = if narrow { 16.0 } else { 24.0 };
        self.view.view(cx, ids!(home_quality)).set_visible(cx, !narrow);
        for id in [
            ids!(home_header) as &[LiveId],
            ids!(home_coll_header),
            ids!(home_coll_list),
            ids!(releases_header),
            ids!(chart_tracks_header),
            ids!(editorial_header),
            ids!(playlists_header),
        ] {
            if let Some(mut v) = self.view.view(cx, id).borrow_mut() {
                v.layout.padding.left = gutter;
                v.layout.padding.right = gutter;
            }
        }
        if let Some(mut hero) = self.view.view(cx, ids!(wave_hero_card)).borrow_mut() {
            hero.walk.margin.left = gutter;
            hero.walk.margin.right = gutter;
        }
        if let Some(mut brand) = self.view.label(cx, ids!(brand)).borrow_mut() {
            brand.draw_text.text_style.font_size = if ultra_narrow { 12.0 } else if narrow { 15.0 } else { 17.25 };
        }
        if let Some(mut tune_wrap) = self
            .view
            .view(cx, ids!(btn_wave_tune.content))
            .borrow_mut()
        {
            tune_wrap.layout.padding.left = if ultra_narrow { 12.0 } else { 16.0 };
            tune_wrap.layout.padding.right = if ultra_narrow { 12.0 } else { 16.0 };
            tune_wrap.layout.spacing = if ultra_narrow { 6.0 } else { 8.0 };
        }
        if let Some(mut tune) = self
            .view
            .label(cx, ids!(btn_wave_tune.content.label))
            .borrow_mut()
        {
            tune.draw_text.text_style.font_size = if ultra_narrow { 8.75 } else { 9.75 };
        }
        for row_id in [
            ids!(row_home_likes) as &[LiveId],
            ids!(go_ai),
            ids!(row_home_dj),
            ids!(row_home_smart),
        ] {
            let row = self.view.view(cx, row_id);
            if let Some(mut top) = row.view(cx, ids!(content.row_top)).borrow_mut() {
                top.layout.spacing = if ultra_narrow { 6.0 } else { 12.0 };
            }
            if let Some(mut body) = row.view(cx, ids!(content.row_top.body)).borrow_mut() {
                body.layout.spacing = if ultra_narrow { 4.0 } else { 8.0 };
            }
            if let Some(mut title) = row.label(cx, ids!(content.row_top.body.title)).borrow_mut() {
                title.draw_text.text_style.font_size = if ultra_narrow { 9.5 } else { 11.0 };
            }
        }
    }
}

impl Widget for HomeBody {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let rect = cx.peek_walk_turtle(walk);
        if rect.size.x.is_finite() && rect.size.x > 0.0 {
            let tier = if rect.size.x < 350.0 {
                0
            } else if rect.size.x < 380.0 {
                1
            } else {
                2
            };
            if self.viewport_tier != Some(tier) {
                self.viewport_tier = Some(tier);
                self.apply_responsive(cx, rect.size.x);
            }
        }
        self.view.draw_walk(cx, scope, walk)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

pub(crate) fn set_body_bottom_pad(ui: &WidgetRef, cx: &mut Cx, bottom: f64) {
    if let Some(mut body) = ui.widget(cx, ids!(home_scroll_body)).borrow_mut::<HomeBody>() {
        if (body.view.layout.padding.bottom - bottom).abs() > 0.5 {
            body.view.layout.padding.bottom = bottom;
        }
    }
}

pub fn format_home_quality(badge: &str, quality: AudioQuality) -> (&'static str, bool) {
    let upper = badge.to_ascii_uppercase();
    if upper.contains("FLAC") {
        ("FLAC", true)
    } else if upper.contains("320") {
        ("320", false)
    } else if upper.contains("256") {
        ("256", false)
    } else if upper.contains("192") {
        ("192", false)
    } else if upper.contains("OPUS") {
        ("OPUS", false)
    } else if upper.contains("AAC") || upper.contains("M4A") {
        ("AAC", false)
    } else if upper.contains("MP3") {
        ("MP3", false)
    } else if upper.contains("128") {
        ("128", false)
    } else if upper.contains("NEURO") {
        ("LIVE", false)
    } else if !upper.trim().is_empty() {
        ("Аудио", false)
    } else {
        match quality {
            AudioQuality::Lossless => ("FLAC", true),
            AudioQuality::High => ("320", false),
            AudioQuality::Standard => ("192", false),
        }
    }
}

pub(crate) fn format_home_header_quality(
    badge: &str,
    quality: AudioQuality,
    origin: noctune_core::PlaybackOrigin,
    cur_is_yt: bool,
    mode: noctune_cache::MusicProviderMode,
) -> (&'static str, bool) {
    if matches!(
        origin,
        noctune_core::PlaybackOrigin::YtUncut | noctune_core::PlaybackOrigin::YtFallback
    ) {
        return (origin.badge(), false);
    }
    if mode.is_youtube_only() || cur_is_yt || origin.is_youtube() {
        let upper = badge.to_ascii_uppercase();
        if upper.contains("OPUS") {
            return ("OPUS", false);
        }
        if upper.contains("AAC") || upper.contains("M4A") {
            return ("AAC", false);
        }
        return ("YT", false);
    }
    format_home_quality(badge, quality)
}

fn show_wave_preview(ui: &WidgetRef, cx: &mut Cx, track: Option<&Track>, liked: bool) {
    ui.view(cx, ids!(wave_resume))
        .set_visible(cx, track.is_some());
    if let Some(track) = track {
        ui.label(cx, ids!(resume_title))
            .set_text(cx, &track.display_title());
        let artist_txt = if track.is_youtube() {
            format!("YT · {}", track.artist_names())
        } else {
            track.artist_names()
        };
        ui.label(cx, ids!(resume_artist))
            .set_text(cx, &artist_txt);
        ui.view(cx, ids!(btn_wave_like.liked))
            .set_visible(cx, liked);
        ui.view(cx, ids!(btn_wave_like.unliked))
            .set_visible(cx, !liked);
    }
}

pub(crate) fn sync(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, core: Option<&PlayerCore>) {
    if state.interface == crate::state::MobileInterface::Classic {
        classic::sync(ui, cx, state, core);
        return;
    }
    let show_tree = core.is_some_and(|c| {
        c.state
            .read()
            .settings
            .show_holiday_tree(chrono::Local::now().date_naive())
    });
    ui.view(cx, ids!(shortcut_tree)).set_visible(cx, show_tree);
    let (
        wave_active,
        is_playing,
        wave_title,
        current_track,
        liked_count,
        liked_preview,
        q_badge,
        q_setting,
        playback_origin,
        cur_is_yt,
        yt_mix_pct,
        provider_mode,
    ) = if let Some(core) = core {
        let st = core.state.read();
        let mode = st.settings.effective_provider_mode();
        let preview = state.wave_preview.as_ref().filter(|t| {
            !st.wave_active && st.current_track.as_ref().is_none_or(|cur| cur.id != t.id)
        });
        let preview_liked = preview.is_some_and(|t| st.liked_ids.contains(&t.id));
        let yt_pct = if mode.is_hybrid() && st.settings.yt_music.enabled {
            st.settings.yt_music.super_wave_yt_percent
        } else {
            0
        };
        (
            st.wave_active,
            st.is_playing,
            st.wave_title.clone(),
            preview.cloned(),
            st.liked_tracks.len(),
            preview_liked,
            st.quality_badge.clone(),
            st.settings.quality,
            st.current_playback_origin,
            st.current_track.as_ref().is_some_and(|t| t.is_youtube()),
            yt_pct,
            mode,
        )
    } else {
        (
            false,
            false,
            String::new(),
            None,
            0,
            false,
            String::new(),
            AudioQuality::Lossless,
            noctune_core::PlaybackOrigin::default(),
            false,
            0,
            state.provider_mode,
        )
    };

    let (header_qual, header_mint) =
        format_home_header_quality(&q_badge, q_setting, playback_origin, cur_is_yt, provider_mode);
    ui.label(cx, ids!(home_quality_lbl))
        .set_text(cx, header_qual);
    let palette = render_snapshot().read().palette;
    LAST_HEADER_MINT.store(header_mint, Ordering::Relaxed);
    tint(
        cx,
        ui.widget(cx, ids!(home_quality_dot)),
        if header_mint {
            palette.mint
        } else {
            palette.accent_primary
        },
    );

    show_wave_preview(ui, cx, current_track.as_ref(), liked_preview);

    let wave_playing = wave_active && is_playing;
    ui.view(cx, ids!(wave_play_ico))
        .set_visible(cx, !wave_playing);
    ui.view(cx, ids!(wave_pause_ico))
        .set_visible(cx, wave_playing);

    let default_wave_title = if provider_mode.is_youtube_only() {
        "Волна YouTube Music"
    } else {
        "Моя волна"
    };
    let custom_wave = wave_active
        && !wave_title.is_empty()
        && wave_title != "Моя волна"
        && wave_title != "Волна YouTube Music";
    ui.label(cx, ids!(wave_title_lbl)).set_text(
        cx,
        if custom_wave {
            wave_title.as_str()
        } else {
            default_wave_title
        },
    );
    let wave_sub = if provider_mode.is_youtube_only() {
        if custom_wave {
            "Волна YouTube Music · Бесконечный поток".to_owned()
        } else {
            "Бесконечный микс YouTube Music".to_owned()
        }
    } else if provider_mode.is_yandex_only() {
        if custom_wave {
            "Моя волна · Бесконечный поток".to_owned()
        } else {
            "Бесконечный поток под ваш вкус".to_owned()
        }
    } else if custom_wave && yt_mix_pct > 0 {
        format!("Моя волна · YT микс {yt_mix_pct}%")
    } else if custom_wave {
        "Моя волна · Бесконечный поток".to_owned()
    } else if yt_mix_pct > 0 {
        format!("Супер-Волна · YT микс {yt_mix_pct}%")
    } else {
        "Бесконечный поток под ваш вкус".to_owned()
    };
    ui.label(cx, ids!(wave_sub_lbl)).set_text(cx, &wave_sub);
    ui.label(cx, ids!(btn_wave_tune.content.label)).set_text(
        cx,
        if provider_mode.uses_yandex() {
            "Настроить волну · На двоих"
        } else {
            "Настроить волну"
        },
    );

    let likes_sub = if core.is_some() {
        plural_ru(liked_count, "трек", "трека", "треков")
    } else {
        "Любимые треки".to_owned()
    };
    ui.label(cx, ids!(row_home_likes.content.row_top.body.sub))
        .set_text(cx, &likes_sub);

    let (has_nr, nr_shown, has_chart, chart_title, has_ed, has_pl) = {
        let snap = render_snapshot().read();
        (
            snap.new_releases_total > 0,
            snap.new_release_cards.len(),
            !snap.chart_track_cards.is_empty(),
            snap.chart_tracks_title.clone(),
            !snap.editorial_cards.is_empty(),
            !snap.playlist_cards.is_empty(),
        )
    };
    ui.view(cx, ids!(releases_section)).set_visible(cx, has_nr);
    ui.view(cx, ids!(releases_carousel_wrap))
        .set_visible(cx, nr_shown > 0);
    ui.label(cx, ids!(btn_home_releases_filter.lbl)).set_text(
        cx,
        if state.new_releases_albums_only {
            "Альбомы"
        } else {
            "Все"
        },
    );
    ui.view(cx, ids!(chart_tracks_section))
        .set_visible(cx, has_chart);
    if has_chart {
        let heading = if chart_title.trim().is_empty() {
            "БЫСТРЫЙ ВЫБОР".to_owned()
        } else {
            chart_title.to_uppercase()
        };
        ui.label(cx, ids!(home_title_chart_tracks))
            .set_text(cx, &heading);
    }
    ui.label(cx, ids!(home_title_editorial)).set_text(
        cx,
        if provider_mode.is_youtube_only() {
            "ДЛЯ ВАС · YOUTUBE MUSIC"
        } else {
            "ДЛЯ ВАС · ПРЕСЕТЫ ВОЛНЫ"
        },
    );
    ui.view(cx, ids!(editorial_section)).set_visible(cx, has_ed);
    ui.view(cx, ids!(playlists_section)).set_visible(cx, has_pl);
}

pub(crate) fn apply_palette(ui: &WidgetRef, cx: &mut Cx, palette: &ThemePalette) {
    if crate::screens::is_classic(ui, cx) {
        classic::apply_palette(ui, cx, palette);
        return;
    }
    ui.label(cx, ids!(brand)).set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(home_quality_lbl))
        .set_text_color(cx, palette.text_secondary);
    let quality_dot_color = if LAST_HEADER_MINT.load(Ordering::Relaxed) {
        palette.mint
    } else {
        palette.accent_primary
    };
    tint(cx, ui.widget(cx, ids!(home_quality_dot)), quality_dot_color);
    ui.label(cx, ids!(shortcut_stats_lbl))
        .set_text_color(cx, palette.ivory);

    crate::widgets::primitives::tint_card_surface(
        cx,
        ui.widget(cx, ids!(wave_hero_card)),
        palette,
        palette.bg_card,
        palette.hairline_hi,
        1.0,
        14.0,
    );
    let mut coll_card = ui.widget(cx, ids!(home_coll_card));
    if palette.is_liquid_glass {
        let border = crate::theme::srgba(0xffffff, 0.10);
        script_apply_eval!(cx, coll_card, {
            draw_bg +: {
                color: #(palette.bg_card)
                border_radius: 12.0
                border_size: 1.0
                border_color: #(border)
            }
        });
        if let Some(mut v) = coll_card.as_view().borrow_mut() {
            v.layout.padding = Inset {
                top: 2.0,
                right: 12.0,
                bottom: 2.0,
                left: 12.0,
            };
        }
    } else {
        script_apply_eval!(cx, coll_card, {
            draw_bg +: {
                color: #(Vec4f::default())
                border_radius: 0.0
                border_size: 0.0
                border_color: #(Vec4f::default())
            }
        });
        if let Some(mut v) = coll_card.as_view().borrow_mut() {
            v.layout.padding = Inset::default();
        }
    }
    ui.label(cx, ids!(wave_kicker_lbl))
        .set_text_color(cx, palette.accent_primary);
    tint(cx, ui.widget(cx, ids!(wave_resume_div)), palette.hairline);
    tint_with_border(
        cx,
        ui.widget(cx, ids!(wave_play_disc)),
        palette.cta_bg,
        Vec4f::default(),
    );
    ui.view(cx, ids!(wave_play_ico.dark)).set_visible(cx, true);
    ui.view(cx, ids!(wave_play_ico.light)).set_visible(cx, false);
    ui.view(cx, ids!(wave_pause_ico.dark)).set_visible(cx, true);
    ui.view(cx, ids!(wave_pause_ico.light)).set_visible(cx, false);

    ui.label(cx, ids!(wave_title_lbl))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(wave_sub_lbl))
        .set_text_color(cx, palette.text_secondary);

    ui.label(cx, ids!(resume_title))
        .set_text_color(cx, palette.ivory);
    ui.label(cx, ids!(resume_artist))
        .set_text_color(cx, palette.text_secondary);

    tint(cx, ui.widget(cx, ids!(wave_tune_div)), palette.hairline);
    ui.label(cx, ids!(btn_wave_tune.content.label))
        .set_text_color(cx, palette.ivory);

    for title_id in [
        ids!(home_title_releases),
        ids!(home_title_chart_tracks),
        ids!(home_title_editorial),
        ids!(home_title_collection),
        ids!(home_title_playlists),
    ] {
        ui.label(cx, title_id)
            .set_text_color(cx, palette.text_muted);
    }
    ui.label(cx, ids!(btn_home_releases_filter.lbl))
        .set_text_color(cx, palette.accent_primary);
    for row_id in [
        ids!(row_home_likes),
        ids!(go_ai),
        ids!(row_home_dj),
        ids!(row_home_smart),
    ] {
        let row = ui.view(cx, row_id);
        row.label(cx, ids!(content.row_top.body.title))
            .set_text_color(cx, palette.ivory);
        row.label(cx, ids!(content.row_top.body.sub))
            .set_text_color(cx, palette.text_secondary);
    }
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &mut MobileState,
) -> Vec<UiAction> {
    if state.route != NavRoute::Home {
        return Vec::new();
    }
    let mut out = Vec::new();
    let core = runtime::get_core();
    let is_guest = || {
        core.as_ref()
            .is_some_and(|c| c.state.read().jam.role == JamRole::Guest)
    };

    if tapped(ui.widget(cx, ids!(shortcut_search)), actions, cx) {
        return vec![UiAction::Navigate(NavRoute::Search)];
    }
    if tapped(ui.widget(cx, ids!(shortcut_tree)), actions, cx) {
        return vec![UiAction::Navigate(NavRoute::Tree)];
    }
    if tapped(ui.widget(cx, ids!(shortcut_stats)), actions, cx) {
        out.push(UiAction::Navigate(NavRoute::Stats));
        return out;
    }
    if tapped(ui.widget(cx, ids!(go_ai)), actions, cx) {
        out.push(UiAction::OpenStudio { ai: true });
        return out;
    }
    if tapped(ui.widget(cx, ids!(btn_wave_tune)), actions, cx) {
        out.push(UiAction::OpenStudio { ai: false });
        return out;
    }
    if tapped(ui.widget(cx, ids!(row_home_likes)), actions, cx) {
        state.moving_playlist = None;
        state.folder = None;
        state.opened_playlist = None;
        state.opened_artist = None;
        state.artist_show_all_releases = false;
        state.artist_albums_loading = false;
        state.return_route = Some(NavRoute::Home);
        state.lib_sub = LibrarySubTab::Likes;
        out.push(UiAction::Navigate(NavRoute::Library));
        return out;
    }

    if tapped(ui.widget(cx, ids!(btn_home_releases_filter)), actions, cx) {
        state.new_releases_albums_only = !state.new_releases_albums_only;
        let list = ui
            .widget(cx, ids!(releases_carousel))
            .portal_list(cx, ids!(list));
        list.stop_scrolling();
        list.set_first_id_and_scroll(0, 0.0);
        out.push(UiAction::RebuildLists);
        out.push(UiAction::SyncUi);
        return out;
    }

    if tapped(ui.widget(cx, ids!(btn_wave_like)), actions, cx) {
        if let (Some(core), Some(track)) = (core.as_ref(), state.wave_preview.clone()) {
            let can_like = core.is_youtube_only()
                || track.is_youtube()
                || state.wave_owner.is_none()
                || core.state.read().account.as_ref().map(|a| a.account.uid) == state.wave_owner;
            if can_like {
                let c = core.clone();
                runtime::spawn(async move {
                    c.toggle_like_track(track).await;
                });
            } else {
                out.push(UiAction::ShowToast(
                    "Трек из другого аккаунта — переключитесь, чтобы оценить".into(),
                ));
            }
        }
        return out;
    }

    let wave_tapped = tapped(ui.widget(cx, ids!(btn_wave_resume)), actions, cx)
        || contact(ui.widget(cx, ids!(wave_pad)), actions) == Contact::Tap;
    if wave_tapped {
        if is_guest() {
            out.push(UiAction::ShowToast(
                "Воспроизведением управляет ведущий Jam".into(),
            ));
            return out;
        }
        if let Some(core) = core {
            let is_wave_active = core.state.read().wave_active;
            if is_wave_active {
                core.toggle_play_pause();
                out.push(UiAction::SyncUi);
            } else if WAVE_LAUNCHING
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok()
            {
                runtime::spawn(async move {
                    let _guard = WaveLaunchGuard;
                    core.resume_mobile_wave().await;
                });
            }
        }
        return out;
    }

    if tapped(ui.widget(cx, ids!(row_home_dj)), actions, cx) {
        if is_guest() {
            out.push(UiAction::ShowToast(
                "Воспроизведением управляет ведущий Jam".into(),
            ));
            return out;
        }
        if let Some(core) = core {
            let tracks = core.state.read().liked_tracks.clone();
            if !tracks.is_empty() {
                out.push(UiAction::ShowToast("AI DJ Mix по любимым".into()));
                runtime::spawn(async move {
                    core.play_queue_dj_mix(tracks, 0).await;
                });
            } else {
                out.push(UiAction::ShowToast(
                    "Добавьте треки в «Мне нравится», чтобы запустить DJ-сет".into(),
                ));
            }
        }
        return out;
    }

    if tapped(ui.widget(cx, ids!(row_home_smart)), actions, cx) {
        if is_guest() {
            out.push(UiAction::ShowToast(
                "Воспроизведением управляет ведущий Jam".into(),
            ));
            return out;
        }
        if let Some(core) = core {
            let tracks = core.state.read().liked_tracks.clone();
            if !tracks.is_empty() {
                out.push(UiAction::ShowToast("Умный микс запущен".into()));
                runtime::spawn(async move {
                    core.play_queue_smart_shuffle(tracks, Some("Мне нравится".into()))
                        .await;
                });
            } else {
                out.push(UiAction::ShowToast(
                    "Добавьте треки в «Мне нравится», чтобы запустить Умный микс".into(),
                ));
            }
        }
        return out;
    }

    for (carousel_id, kind) in [
        (ids!(releases_carousel), 0u8),
        (ids!(chart_tracks_carousel), 1),
        (ids!(editorial_carousel), 2),
        (ids!(playlists_carousel), 3),
    ] {
        let carousel = ui.widget(cx, carousel_id).portal_list(cx, ids!(list));
        for (item_id, item) in carousel.items_with_actions(actions) {
            if tapped(item, actions, cx) {
                let snap = render_snapshot().read();
                let cards = match kind {
                    0 => &snap.new_release_cards,
                    1 => &snap.chart_track_cards,
                    2 => &snap.editorial_cards,
                    _ => &snap.playlist_cards,
                };
                if let Some(card) = cards.get(item_id) {
                    out.push(UiAction::ExecuteEntry(card.action.clone()));
                }
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::format_home_quality;
    use noctune_api::AudioQuality;

    #[test]
    fn home_quality_simplifies_badges_without_jargon() {
        assert_eq!(format_home_quality("LOCAL · FLAC 24/96k", AudioQuality::Lossless), ("FLAC", true));
        assert_eq!(format_home_quality("MANIFEST · MP3 320", AudioQuality::High), ("320", false));
        assert_eq!(format_home_quality("MP3 192", AudioQuality::Standard), ("192", false));
        assert_eq!(format_home_quality("", AudioQuality::Lossless), ("FLAC", true));
        assert_eq!(format_home_quality("", AudioQuality::High), ("320", false));
        assert_eq!(format_home_quality("", AudioQuality::Standard), ("192", false));
    }
}
