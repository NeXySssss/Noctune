use super::liquid_glass_views::lg_tabular_nums;
use super::types::*;
use super::NoctuneApp;
use crate::icons::{icon, Icon};
use crate::theme;
use crate::widgets::compact_toggle;
use gpui::{
    div, prelude::*, px, rgba, ClickEvent, ClipboardItem, Context, FontWeight, Hsla, MouseButton,
    SharedString, Window,
};
use std::path::PathBuf;
use noctune_cache::{LayoutMode, ModulesConfig};
use noctune_core::{CombineMode, JamRole, JamTransport};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ModuleKey {
    SpeedPitch,
    AbLoop,
    SleepTimer,
    Uncensor,
    PowerBar,
    DebugHud,
    Visualizer,
    PipLyrics,
    LyricsPlus,
    CatJam,
    ListeningStats,
    Tagify,
    QueueTime,
    DjInfoCredits,
    PlaylistTools,
    Bookmarks,
    Trashbin,
    Jam,
    DynamicLights,
    Backup,
}

impl ModuleKey {
    const fn as_str(self) -> &'static str {
        match self {
            Self::SpeedPitch => "speed_pitch",
            Self::AbLoop => "ab_loop",
            Self::SleepTimer => "sleep_timer",
            Self::Uncensor => "uncensor",
            Self::PowerBar => "power_bar",
            Self::DebugHud => "debug_hud",
            Self::Visualizer => "visualizer",
            Self::PipLyrics => "pip_lyrics",
            Self::LyricsPlus => "lyrics_plus",
            Self::CatJam => "cat_jam",
            Self::ListeningStats => "listening_stats",
            Self::Tagify => "tagify",
            Self::QueueTime => "queue_time",
            Self::DjInfoCredits => "dj_info_credits",
            Self::PlaylistTools => "playlist_tools",
            Self::Bookmarks => "bookmarks",
            Self::Trashbin => "trashbin",
            Self::Jam => "jam",
            Self::DynamicLights => "dynamic_lights",
            Self::Backup => "backup",
        }
    }
}

type ModRow = (ModulesTab, ModuleKey, &'static str, Icon, &'static str, &'static str, bool);
type ClickFn = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App)>;

const MODULES: &[ModRow] = &[
    (ModulesTab::Audio, ModuleKey::SpeedPitch, "mod_sw_speed_pitch", Icon::Sliders,
     "Скорость и тон (Speed & Pitch)", "Ресемплинг в реальном времени для Slowed / Nightcore и сдвига тональности", true),
    (ModulesTab::Audio, ModuleKey::AbLoop, "mod_sw_ab_loop", Icon::Repeat,
     "A–B петля", "Зацикливание выбранного фрагмента трека между точками A и B", true),
    (ModulesTab::Audio, ModuleKey::SleepTimer, "mod_sw_sleep_timer", Icon::History,
     "Таймер сна", "Плавное затухание громкости и автоматическая пауза по таймеру", true),
    (ModulesTab::Audio, ModuleKey::Uncensor, "mod_sw_uncensor", Icon::Note,
     "Оригинальные и Explicit версии", "Оригинальные версии без цензуры, удалённые треки/альбомы, тексты (F_ckCensor) и локальные файлы", true),
    (ModulesTab::Visual, ModuleKey::PowerBar, "mod_sw_power_bar", Icon::Search,
     "Power Bar (Ctrl+K)", "Мгновенный поиск треков, плейлистов, страниц и команд с клавиатуры", true),
    (ModulesTab::Visual, ModuleKey::DebugHud, "mod_sw_debug_hud", Icon::ChartBar,
     "Режим отладки (Debug · F8)", "Показывает FPS, время кадра и нагрузку. F8 скрывает и возвращает панель", false),
    (ModulesTab::Visual, ModuleKey::Visualizer, "mod_sw_visualizer", Icon::Visualizer,
     "Аудио-визуализатор", "32-полосный спектр в реальном времени", true),
    (ModulesTab::Visual, ModuleKey::PipLyrics, "mod_sw_pip_lyrics", Icon::Lyrics,
     "PiP мини-окно текста", "Отдельное компактное окно поверх других окон с караоке-текстом", true),
    (ModulesTab::Visual, ModuleKey::LyricsPlus, "mod_sw_lyrics_plus", Icon::Lyrics,
     "Текст+ и перевод", "Построчный перевод текста песни рядом с оригиналом", true),
    (ModulesTab::Visual, ModuleKey::CatJam, "mod_sw_cat_jam", Icon::Note,
     "Cat Jam (Бит-индикатор)", "Синхронизированный с BPM трека анимированный бит-индикатор", false),
    (ModulesTab::Library, ModuleKey::ListeningStats, "mod_sw_listening_stats", Icon::ChartBar,
     "Статистика прослушиваний", "Локальная история на устройстве: топ треков, артистов и активность по часам", true),
    (ModulesTab::Library, ModuleKey::Tagify, "mod_sw_tagify", Icon::Star,
     "Теги и рейтинг ★ (Tagify)", "Пользовательские теги и оценка 1–5 ★ с фильтрацией в коллекции", false),
    (ModulesTab::Library, ModuleKey::QueueTime, "mod_sw_queue_time", Icon::Queue,
     "Оставшееся время очереди", "Оставшаяся длительность и расчётное время окончания во вкладке «Очередь»", false),
    (ModulesTab::Library, ModuleKey::DjInfoCredits, "mod_sw_dj_info_credits", Icon::Artist,
     "DJ-инфо и авторы трека", "Авторы и продюсеры трека, тональность и BPM", false),
    (ModulesTab::Library, ModuleKey::PlaylistTools, "mod_sw_playlist_tools", Icon::Playlist,
     "Инструменты плейлистов и комбинатор", "Удаление дубликатов на странице плейлиста и объединение любых двух плейлистов", true),
    (ModulesTab::Library, ModuleKey::Bookmarks, "mod_sw_bookmarks", Icon::Bookmark,
     "Закладки таймкодов", "Сохранение точных моментов внутри треков с переходом в один клик", true),
    (ModulesTab::Library, ModuleKey::Trashbin, "mod_sw_trashbin", Icon::Dislike,
     "Чёрный список (Trashbin)", "Автоматический пропуск заблокированных артистов и треков", true),
    (ModulesTab::Sync, ModuleKey::Jam, "mod_sw_jam", Icon::Link,
     "Noctune Jam (Совместная комната)", "Комната по коду (через интернет) или в локальной сети", true),
    (ModulesTab::Sync, ModuleKey::DynamicLights, "mod_sw_dynamic_lights", Icon::StarFilled,
     "Динамическая подсветка (WLED / Home Assistant)", "Цвет обложки текущего трека на LED-ленты и светильники", true),
    (ModulesTab::Sync, ModuleKey::Backup, "", Icon::Offline,
     "Резервная копия (Backup)", "Сохранение и перенос настроек, модулей, папок, тегов и оценок", true),
];

fn mod_flag(m: &mut ModulesConfig, k: ModuleKey) -> Option<&mut bool> {
    Some(match k {
        ModuleKey::DebugHud => &mut m.debug_hud,
        ModuleKey::SpeedPitch => &mut m.speed_pitch,
        ModuleKey::AbLoop => &mut m.ab_loop,
        ModuleKey::SleepTimer => &mut m.sleep_timer,
        ModuleKey::Uncensor => &mut m.prefer_original_tracks,
        ModuleKey::PowerBar => &mut m.power_bar,
        ModuleKey::Visualizer => &mut m.visualizer,
        ModuleKey::PipLyrics => &mut m.pip_lyrics,
        ModuleKey::LyricsPlus => &mut m.lyrics_plus,
        ModuleKey::CatJam => &mut m.cat_jam,
        ModuleKey::ListeningStats => &mut m.listening_stats,
        ModuleKey::Tagify => &mut m.tagify,
        ModuleKey::QueueTime => &mut m.queue_time,
        ModuleKey::DjInfoCredits => &mut m.dj_info_credits,
        ModuleKey::PlaylistTools => &mut m.playlist_tools,
        ModuleKey::Bookmarks => &mut m.bookmarks_enabled,
        ModuleKey::Trashbin => &mut m.trashbin,
        ModuleKey::Jam => &mut m.jam_enabled,
        ModuleKey::DynamicLights => &mut m.dynamic_lights,
        ModuleKey::Backup => return None,
    })
}

pub(super) fn should_reload_uncensor_on_backup(m: &ModulesConfig) -> bool {
    m.prefer_original_tracks && !m.effective_uncensor_manifest_urls().is_empty()
}

fn format_uncensor_summary(man_n: usize, tracks: usize, albums: usize, lyrics: usize) -> String {
    let mut parts = vec![format!("Листов: {man_n}")];
    if tracks > 0 {
        parts.push(format!("{tracks} тр."));
    }
    if albums > 0 {
        parts.push(format!("{albums} альб."));
    }
    if lyrics > 0 {
        parts.push(format!("{lyrics} текст."));
    }
    parts.join(" · ")
}

fn format_uncensor_catalog_stats(tracks: usize, albums: usize, lyrics: usize) -> Option<String> {
    let mut parts = Vec::new();
    if tracks > 0 {
        parts.push(format!(
            "{tracks} {}",
            theme::plural_ru(tracks as i64, "трек", "трека", "треков")
        ));
    }
    if albums > 0 {
        parts.push(format!(
            "{albums} {}",
            theme::plural_ru(albums as i64, "альбом", "альбома", "альбомов")
        ));
    }
    if lyrics > 0 {
        parts.push(format!(
            "{lyrics} {}",
            theme::plural_ru(lyrics as i64, "текст", "текста", "текстов")
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

pub(super) fn active_modules_count(m: &ModulesConfig) -> (usize, usize) {
    let toggleable = MODULES.iter().filter(|s| !s.2.is_empty());
    let active = toggleable.clone().filter(|s| is_mod_on(m, s.1)).count();
    let total = toggleable.count();
    (active, total)
}

fn is_mod_on(m: &ModulesConfig, k: ModuleKey) -> bool {
    match k {
        ModuleKey::DebugHud => m.debug_hud,
        ModuleKey::SpeedPitch => m.speed_pitch,
        ModuleKey::AbLoop => m.ab_loop,
        ModuleKey::SleepTimer => m.sleep_timer,
        ModuleKey::Uncensor => m.prefer_original_tracks,
        ModuleKey::PowerBar => m.power_bar,
        ModuleKey::Visualizer => m.visualizer,
        ModuleKey::PipLyrics => m.pip_lyrics,
        ModuleKey::LyricsPlus => m.lyrics_plus,
        ModuleKey::CatJam => m.cat_jam,
        ModuleKey::ListeningStats => m.listening_stats,
        ModuleKey::Tagify => m.tagify,
        ModuleKey::QueueTime => m.queue_time,
        ModuleKey::DjInfoCredits => m.dj_info_credits,
        ModuleKey::PlaylistTools => m.playlist_tools,
        ModuleKey::Bookmarks => m.bookmarks_enabled,
        ModuleKey::Trashbin => m.trashbin,
        ModuleKey::Jam => m.jam_enabled,
        ModuleKey::DynamicLights => m.dynamic_lights,
        ModuleKey::Backup => true,
    }
}

fn row(gap: f32) -> gpui::Div { div().flex().items_center().gap(px(gap)) }
fn col(gap: f32) -> gpui::Div { div().flex().flex_col().gap(px(gap)) }
fn btw() -> gpui::Div { div().w_full().flex().items_center().justify_between().flex_wrap().gap_2() }
fn mut_t(s: impl Into<SharedString>) -> gpui::Div { div().text_xs().text_color(theme::text_muted()).child(s.into()) }
fn sec_t(s: impl Into<SharedString>) -> gpui::Div { div().text_xs().text_color(theme::text_secondary()).child(s.into()) }
fn lbl(s: impl Into<SharedString>, c: Hsla, w: FontWeight) -> gpui::Div { div().text_xs().font_weight(w).text_color(c).whitespace_nowrap().child(s.into()) }
fn trunc_w(s: impl Into<SharedString>) -> gpui::Div { div().flex_1().min_w_0().truncate().text_xs().text_color(theme::white()).child(s.into()) }
fn drawer() -> gpui::Div { col(10.).w_full().bg(theme::bg_recessed()).px_4().py_3().border_t_1().border_color(theme::hairline()) }
fn box_lbl(s: String, min_h: gpui::Pixels) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .min_h(min_h)
        .py_1()
        .px_2p5()
        .rounded(px(7.))
        .bg(theme::bg_input())
        .flex()
        .items_center()
        .child(trunc_w(s))
}
fn card_row(id: SharedString, l: impl IntoElement, r: impl IntoElement) -> gpui::Stateful<gpui::Div> {
    div().id(id).w_full().px_3().py_1p5().rounded(px(7.)).bg(rgba(0xffffff08)).flex().items_center().justify_between().gap_3().child(l).child(r)
}
fn pair(wide: bool, a: gpui::Div, b: gpui::Div) -> gpui::Div {
    if wide { row(12.).w_full().items_start().child(div().flex_1().min_w_0().child(a)).child(div().flex_1().min_w_0().child(b)) } else { col(10.).w_full().child(a).child(b) }
}
fn fmt_cd(secs: i64) -> String {
    let s = secs.max(0) as u64;
    let (h, m, r) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{r:02}") } else { format!("{m}:{r:02}") }
}
pub(super) fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        if let Some(h) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            return PathBuf::from(h);
        }
    } else if let Some(r) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
        && let Some(h) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return PathBuf::from(h).join(r);
    }
    PathBuf::from(trimmed)
}
type CombinePair = (Option<(u64, u64)>, Option<(u64, u64)>);

struct BtnColors {
    bg: Hsla,
    hv: Hsla,
    fg: Hsla,
    bc: Option<Hsla>,
    h: f32,
}

struct ModInputSpec<'a> {
    id: &'static str,
    label: &'static str,
    field: ActiveField,
    val: &'a str,
    ph: &'static str,
    secret: bool,
}

impl NoctuneApp {
    fn btn_b(
        &self,
        id: SharedString,
        l: SharedString,
        ic: Option<Icon>,
        st: BtnColors,
        cb: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let mut b = div()
            .id(id)
            .min_h(self.spx(st.h))
            .py_1()
            .px_2p5()
            .rounded(px(7.))
            .bg(st.bg)
            .hover(move |s| s.bg(st.hv))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_1p5()
            .flex_shrink_0()
            .on_click(cb);
        if let Some(c) = st.bc {
            b = b.border_1().border_color(c);
        }
        if let Some(i) = ic {
            b = b.child(icon(i, self.s(12.5), st.fg));
        }
        b.child(lbl(l, st.fg, FontWeight::SEMIBOLD))
    }

    fn seg(
        &self,
        id: &'static str,
        l: &'static str,
        on: bool,
        cb: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let (a, ah) = (theme::accent_gold(), theme::accent_gold_hover());
        let (bg, hv, fg) = if on {
            (a, ah, theme::text_on_accent())
        } else {
            (theme::bg_chip(), theme::bg_chip_hover(), theme::text_secondary())
        };
        self.btn_b(id.into(), l.into(), None, BtnColors { bg, hv, fg, bc: None, h: 26. }, cb)
    }

    fn chip(
        &self,
        id: impl Into<SharedString>,
        l: impl Into<SharedString>,
        ic: Option<Icon>,
        cb: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        self.btn_b(
            id.into(),
            l.into(),
            ic,
            BtnColors { bg: theme::bg_chip(), hv: theme::bg_chip_hover(), fg: theme::white(), bc: None, h: 28. },
            cb,
        )
    }

    fn pri(
        &self,
        id: &'static str,
        l: &'static str,
        ic: Option<Icon>,
        cb: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let a = theme::accent_gold();
        self.btn_b(
            id.into(),
            l.into(),
            ic,
            BtnColors { bg: a, hv: theme::accent_gold_hover(), fg: theme::text_on_accent(), bc: None, h: 28. },
            cb,
        )
    }

    fn opt_btn(
        &self,
        primary: bool,
        id: &'static str,
        l: &'static str,
        ic: Icon,
        cb: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        if primary {
            self.pri(id, l, Some(ic), cb)
        } else {
            self.chip(id, l, Some(ic), cb)
        }
    }

    fn dng(
        &self,
        id: impl Into<SharedString>,
        l: &'static str,
        ic: Icon,
        cb: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let r = theme::danger_red();
        self.btn_b(
            id.into(),
            l.into(),
            Some(ic),
            BtnColors {
                bg: theme::with_alpha(r, 0.16),
                hv: theme::with_alpha(r, 0.28),
                fg: theme::white(),
                bc: Some(theme::with_alpha(r, 0.35)),
                h: 28.,
            },
            cb,
        )
    }

    fn open_power_bar_from_modules(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ui.settings.modules.power_bar {
            self.ui.settings.modules.power_bar = true;
            self.core.mutate_modules(|c| c.power_bar = true);
            self.show_toast("Модуль «Поиск команд» включён — теперь работает Ctrl+K");
        }
        self.power_bar_open = true;
        self.power_bar_query.clear();
        self.power_bar_selected = 0;
        self.power_bar_scroll.scroll_to_item(0);
        self.close_all_popovers();
        self.input_modal = None;
        self.playlist_picker_track = None;
        self.active_field = ActiveField::PowerBar;
        self.input_select_all = false;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }
    fn track_lbl(&self, tid: &str) -> String {
        if let Some(saved) = self.ui.settings.modules.blocked_track_labels.get(tid)
            && !saved.trim().is_empty()
        {
            return saved.clone();
        }
        if let Some(c) = self.ui.current_track.as_ref().filter(|t| t.id == tid) {
            return format!("{} — {}", c.artist_names(), c.display_title());
        }
        for list in [&self.ui.queue, &self.ui.liked_tracks, &self.ui.history_tracks] {
            if let Some(t) = list.iter().find(|t| t.id == tid) {
                return format!("{} — {}", t.artist_names(), t.display_title());
            }
        }
        if let Some((t, _)) = self.ui.offline_tracks.iter().find(|(t, _)| t.id == tid) {
            return format!("{} — {}", t.artist_names(), t.display_title());
        }
        format!("ID {tid}")
    }

    fn combine_pair(&self) -> CombinePair {
        let pls = &self.ui.playlists;
        let has = |k: (u64, u64)| pls.iter().any(|p| p.owner_uid() == k.0 && p.kind == k.1);
        let a = self
            .combine_pl_a
            .filter(|&k| has(k))
            .or_else(|| pls.first().map(|p| (p.owner_uid(), p.kind)));
        let b = self
            .combine_pl_b
            .filter(|&k| has(k))
            .or_else(|| pls.iter().map(|p| (p.owner_uid(), p.kind)).find(|&k| Some(k) != a));
        (a, b)
    }

    fn step_combine(&mut self, is_a: bool, d: isize, cx: &mut Context<Self>) {
        let len = self.ui.playlists.len();
        if len == 0 { return; }
        let (a, b) = self.combine_pair();
        let idx = if is_a { a } else { b }
            .and_then(|(o, k)| self.ui.playlists.iter().position(|p| p.owner_uid() == o && p.kind == k))
            .unwrap_or(0);
        let p = &self.ui.playlists[((idx as isize + d).rem_euclid(len as isize)) as usize];
        if is_a { self.combine_pl_a = Some((p.owner_uid(), p.kind)); } else { self.combine_pl_b = Some((p.owner_uid(), p.kind)); }
        cx.notify();
    }

    fn toggle_module_switch(&mut self, key: ModuleKey, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_mod(key, cx);
        if key == ModuleKey::DebugHud && self.ui.settings.modules.debug_hud != self.debug_hud.is_some() {
            self.toggle_debug_hud_synced(window, cx);
        }
    }

    fn toggle_mod(&mut self, k: ModuleKey, cx: &mut Context<Self>) {
        let Some(f) = mod_flag(&mut self.ui.settings.modules, k) else { return; };
        let next = !*f;
        *f = next;
        // "uncensor" maps to `ModulesConfig::prefer_original_tracks`: use `set_uncensor_enabled`
        // for full parity with mobile (manifest reload on enable, immediate revert on disable).
        if k == ModuleKey::Uncensor {
            self.core.set_uncensor_enabled(next);
        } else {
            self.core.mutate_modules(move |c| {
                if let Some(s) = mod_flag(c, k) { *s = next; }
            });
        }
        if next {
            let configurable = MODULES.iter().find(|s| s.1 == k).is_some_and(|s| s.6);
            if configurable {
                self.expanded_module = Some(k.as_str());
            } else {
                match k {
                    ModuleKey::Tagify => {
                        self.show_toast("Теги и ★ появились в меню ⋯ треков и в Лайках");
                    }
                    ModuleKey::DjInfoCredits => {
                        self.show_toast("Кредиты и темп появились в Правой панели → Трек");
                    }
                    ModuleKey::QueueTime => {
                        self.show_toast("Таймер длительности очереди появился в Правой панели → Очередь");
                    }
                    ModuleKey::CatJam => {
                        self.show_toast("Кот-диджей появился в плеере");
                    }
                    _ => {}
                }
            }
            if k == ModuleKey::Visualizer {
                self.visualizer_dock_open = true;
            }
        } else {
            match k {
                ModuleKey::SpeedPitch => self.set_sp(1.0, 0.0, cx),
                ModuleKey::Visualizer => self.visualizer_dock_open = false,
                ModuleKey::DjInfoCredits => {
                    self.track_credits_id = None;
                    self.track_credits.clear();
                    self.track_credits_loading = false;
                }
                ModuleKey::LyricsPlus => {
                    self.lyrics_translate_enabled = false;
                    self.lyrics_translations_track_id = None;
                    self.lyrics_translations.clear();
                    self.lyrics_translating = false;
                }
                ModuleKey::ListeningStats => {
                    self.stats_report = None;
                    self.stats_resolved_tracks.clear();
                    self.stats_loading = false;
                }
                ModuleKey::Tagify => {
                    self.track_tag_filter = None;
                }
                ModuleKey::SleepTimer => {
                    self.core.set_sleep_timer_mins(None);
                    self.ui.sleep_timer_end_ts = None;
                    self.ui.sleep_after_current = false;
                }
                ModuleKey::AbLoop => {
                    self.core.clear_ab_loop();
                    self.ui.ab_loop_a = None;
                    self.ui.ab_loop_b = None;
                }
                ModuleKey::PipLyrics => {
                    if let Some(handle) = self.pip_window.take() {
                        if let Ok(mut guard) = self.pip_snapshot.write() {
                            guard.closed = true;
                        }
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    }
                }
                ModuleKey::Jam => {
                    self.core.stop_jam();
                }
                _ => {}
            }
        }
        cx.notify();
    }

    fn set_sp(&mut self, sp: f32, pt: f32, cx: &mut Context<Self>) {
        if ((sp - 1.0).abs() > 0.01 || pt.abs() > 0.05) && !self.ui.settings.modules.speed_pitch {
            self.ui.settings.modules.speed_pitch = true;
            self.core.mutate_modules(|c| c.speed_pitch = true);
        }
        self.core.set_speed_pitch(sp, pt);
        (self.ui.playback_speed, self.ui.pitch_semitones) = (sp, pt);
        cx.notify();
    }

    fn set_sleep(&mut self, mins: Option<u64>, cx: &mut Context<Self>) {
        if mins.is_some() && !self.ui.settings.modules.sleep_timer {
            self.ui.settings.modules.sleep_timer = true;
            self.core.mutate_modules(|c| c.sleep_timer = true);
        }
        self.core.set_sleep_timer_mins(mins);
        self.ui.sleep_timer_end_ts = self.core.state.read().sleep_timer_end_ts;
        self.ui.sleep_after_current = false;
        if let Some(m) = mins { self.show_toast(format!("Таймер сна: {m} мин")); }
        cx.notify();
    }

    fn export_backup(&mut self, cx: &mut Context<Self>) {
        let core = self.core.clone();
        let task = cx
            .background_executor()
            .spawn(async move { core.export_backup_to_downloads() });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(p) => {
                        this.module_backup_path_input = p.display().to_string();
                        this.confirm_import_backup = false;
                        this.show_toast(format!("Бэкап сохранён: {}", p.display()));
                    }
                    Err(e) => this.show_toast(format!("Ошибка экспорта: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn import_backup(&mut self, cx: &mut Context<Self>) {
        let raw = self.module_backup_path_input.trim().to_string();
        if raw.is_empty() {
            self.confirm_import_backup = false;
            self.show_toast("Укажи путь к JSON-файлу бэкапа");
            return cx.notify();
        }
        if !self.confirm_import_backup {
            self.confirm_import_backup = true;
            self.show_toast("Нажми «Точно импортировать?» ещё раз — текущие настройки будут заменены");
            return cx.notify();
        }
        self.confirm_import_backup = false;
        let path = expand_tilde(&raw);
        let core = self.core.clone();
        let task = cx
            .background_executor()
            .spawn(async move { core.import_backup_from_path(path) });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(()) => {
                        let (settings, track_tags, track_ratings) = {
                            let st = this.core.state.read();
                            (
                                st.settings.clone(),
                                st.track_tags.clone(),
                                st.track_ratings.clone(),
                            )
                        };
                        let m = &settings.modules;
                        this.module_wled_input = m.wled_url.clone();
                        this.module_ha_url_input = m.ha_url.clone();
                        this.module_ha_token_input = m.ha_token.clone();
                        this.module_ha_entity_input = m.ha_entity.clone();
                        this.module_jam_url_input = m.jam_last_url.clone();
                        this.module_uncensor_manifest_input.clear();
                        let reload_uncensor = should_reload_uncensor_on_backup(m);
                        let stream_enabled = settings.stream_widget_enabled;
                        let viz_enabled = m.visualizer;

                        theme::apply_theme(&settings.theme_accent, &settings.theme_bg);
                        this.ui_scale = settings.ui_scale.clamp(0.75, 1.50);
                        this.sidebar_width = settings.sidebar_width.clamp(190.0, 440.0);
                        let min_rp = match settings.layout_mode {
                            LayoutMode::Classic => 240.0,
                            LayoutMode::LiquidGlass => 280.0,
                            LayoutMode::RightPlayer | LayoutMode::MobileHub => 290.0,
                        };
                        this.right_panel_width = settings.right_panel_width.clamp(min_rp, 540.0);
                        if matches!(
                            settings.layout_mode,
                            LayoutMode::RightPlayer | LayoutMode::MobileHub
                        ) {
                            this.right_open = true;
                        }
                        if settings.layout_mode != LayoutMode::MobileHub
                            && matches!(this.right_tab, RightTab::Library | RightTab::Menu)
                        {
                            this.right_tab = RightTab::NowPlaying;
                        }
                        this.visualizer_dock_open = viz_enabled;
                        this.sidebar_collapsed = settings.desktop_sidebar_collapsed;
                        this.pending_debug_hud_sync = Some(m.debug_hud);

                        let sync_cfg = this.core.cloud_sync_config();
                        this.sync_backend = sync_cfg.backend;
                        this.sync_auto = sync_cfg.auto_sync;
                        this.sync_profile = sync_cfg.sync_profile;
                        this.sync_yt_auth = sync_cfg.sync_yt_auth;
                        this.sync_webdav_url = sync_cfg.webdav_url;
                        this.sync_webdav_user = sync_cfg.webdav_username;
                        this.sync_webdav_pass = sync_cfg.webdav_password;
                        this.sync_webdav_dir = sync_cfg.webdav_remote_dir;
                        this.sync_nostr_key = sync_cfg.nostr_sync_key;

                        this.ui.settings = settings;
                        this.ui.track_tags = track_tags;
                        this.ui.track_ratings = track_ratings;

                        this.refresh_holiday_event();
                        this.show_toast("Бэкап импортирован — настройки применены");
                        this.set_stream_widget_enabled(stream_enabled, cx);

                        if reload_uncensor {
                            let c = this.core.clone();
                            this.rt.spawn(async move { c.reload_uncensor_manifests(false).await });
                        }
                    }
                    Err(e) => this.show_toast(format!("Ошибка импорта: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn pick_backup_file(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Выбери файл бэкапа Noctune (.json)".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |this, cx| {
                    match res {
                        Ok(Some(paths)) => {
                            if let Some(p) = paths.into_iter().next() {
                                this.module_backup_path_input = p.display().to_string();
                                this.confirm_import_backup = false;
                                this.show_toast("Файл бэкапа выбран — нажми «Импортировать»");
                            }
                        }
                        Ok(None) => {}
                        Err(e) => {
                            this.show_toast(format!("Не удалось открыть выбор файла: {e}"));
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn save_lights(&mut self) {
        let (w, u, t, e) = (
            self.module_wled_input.trim().to_string(),
            self.module_ha_url_input.trim().to_string(),
            self.module_ha_token_input.trim().to_string(),
            self.module_ha_entity_input.trim().to_string(),
        );
        let m = &mut self.ui.settings.modules;
        m.dynamic_lights = true;
        (m.wled_url, m.ha_url, m.ha_token, m.ha_entity) = (w.clone(), u.clone(), t.clone(), e.clone());
        self.core.mutate_modules(move |c| {
            c.dynamic_lights = true;
            (c.wled_url, c.ha_url, c.ha_token, c.ha_entity) = (w, u, t, e);
        });
    }

    fn inp(
        &self,
        spec: ModInputSpec<'_>,
        clr: fn(&mut Self),
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let ModInputSpec { id, label, field, val, ph, secret } = spec;
        let foc = self.active_field == field;
        let selected_all = foc && self.input_select_all && !val.is_empty();
        let shown = if secret && !val.is_empty() {
            super::mask_secret_value(val, !foc)
        } else {
            val.to_string()
        };
        let disp = if val.is_empty() {
            if foc { format!("| {ph}") } else { ph.into() }
        } else if foc {
            format!("{shown}|")
        } else {
            shown
        };
        let bc = if foc { theme::with_alpha(theme::accent_gold(), 0.55) } else { theme::hairline() };
        let tc = if val.is_empty() { theme::text_muted() } else { theme::white() };
        let on_foc = cx.listener(move |t, _, w, cx| {
            cx.stop_propagation();
            t.active_field = field;
            t.input_select_all = false;
            if field == ActiveField::ModuleBackupPath {
                t.confirm_import_backup = false;
            }
            t.focus_handle.focus(w, cx);
            cx.notify();
        });
        let on_clr = cx.listener(move |t, _, _, cx| {
            cx.stop_propagation();
            t.input_select_all = false;
            clr(t);
            cx.notify();
        });
        let clr_btn = div().id(SharedString::from(format!("{id}_clr"))).p_1().rounded(px(5.))
            .hover(|s| s.bg(rgba(0xffffff1a))).cursor_pointer().flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(on_clr)
            .child(icon(Icon::Close, self.s(11.0), theme::text_muted()));

        let mut wrap = col(4.).flex_1().min_w(self.spx(180.)).max_w_full();
        if !label.is_empty() {
            wrap = wrap.child(lbl(label, theme::text_secondary(), FontWeight::MEDIUM));
        }
        let text_el = div()
            .when(!foc, |d| d.w_full().truncate())
            .when(foc, |d| d.flex_shrink_0().mr_auto())
            .whitespace_nowrap()
            .text_xs()
            .when(selected_all, |d| {
                d.px_1()
                    .rounded(px(3.))
                    .bg(theme::with_alpha(theme::accent_gold(), 0.28))
            })
            .text_color(tc)
            .child(disp);
        let box_el = row(8.).id(id).w_full().min_h(self.spx(32.)).py_1().px_3().rounded(px(7.))
            .bg(theme::bg_input()).border_1().border_color(bc).cursor_text()
            .on_mouse_down(MouseButton::Left, on_foc)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .when(foc && !val.is_empty(), |d| d.justify_end())
                    .child(text_el),
            )
            .when(!val.is_empty(), |d| d.child(clr_btn));
        wrap.child(box_el)
    }

    fn summary(&self, key: ModuleKey) -> String {
        let m = &self.ui.settings.modules;
        let sp = if self.ui.playback_speed > 0.1 { self.ui.playback_speed } else { 1.0 };
        let pt = self.ui.pitch_semitones;
        match key {
            ModuleKey::SpeedPitch if m.speed_pitch || (sp - 1.0).abs() > 0.01 || pt.abs() > 0.05 => {
                let p = if pt.abs() < 0.05 { "0 пт".into() } else { format!("{pt:+.0} пт") };
                format!("{sp:.2}× · {p}")
            }
            ModuleKey::AbLoop => match (self.ui.ab_loop_a, self.ui.ab_loop_b) {
                (Some(_), Some(_)) => "A–B активна".into(),
                (Some(a), None) => format!("A: {}", theme::format_mmss(a)),
                _ => String::new(),
            },
            ModuleKey::SleepTimer if self.ui.sleep_after_current => "После трека".into(),
            ModuleKey::SleepTimer => self.ui.sleep_timer_end_ts.map(|e| fmt_cd((e - chrono::Utc::now().timestamp()).max(0))).unwrap_or_default(),
            ModuleKey::Uncensor => {
                let man_n = m.effective_uncensor_manifest_urls().len();
                self.ui.current_track_uncensor_badge.clone()
                    .or_else(|| {
                        (man_n > 0).then(|| {
                            format_uncensor_summary(
                                man_n,
                                self.ui.uncensor_manifest_count,
                                self.ui.uncensor_manifest_albums_count,
                                self.ui.uncensor_manifest_lyrics_count,
                            )
                        })
                    })
                    .or_else(|| (!m.local_audio_overrides.is_empty()).then(|| format!("{} подмен", m.local_audio_overrides.len())))
                    .unwrap_or_default()
            }
            ModuleKey::PowerBar if m.power_bar => "Ctrl+K".into(),
            ModuleKey::Visualizer if m.visualizer => match m.visualizer_style.as_str() {
                "wave" => "Волна", "radial" => "Кольцо", _ => "Спектр",
            }.into(),
            ModuleKey::PipLyrics if self.pip_window.is_some() => "Открыто".into(),
            ModuleKey::LyricsPlus if m.lyrics_plus => m.lyrics_translate_lang.to_uppercase(),
            ModuleKey::Tagify if !self.ui.track_tags.is_empty() || !self.ui.track_ratings.is_empty() => {
                format!("{} тег. · {} ★", self.ui.track_tags.len(), self.ui.track_ratings.len())
            }
            ModuleKey::PlaylistTools if !self.ui.playlists.is_empty() => format!("{} плейл.", self.ui.playlists.len()),
            ModuleKey::Bookmarks if !m.bookmarks.is_empty() => format!("{} закл.", m.bookmarks.len()),
            ModuleKey::Trashbin if !m.blocked_artists.is_empty() || !m.blocked_tracks.is_empty() => {
                format!("{} скрыто", m.blocked_artists.len() + m.blocked_tracks.len())
            }
            ModuleKey::Jam => match self.ui.jam.role {
                JamRole::Host => match self.ui.jam.transport {
                    JamTransport::HybridP2p | JamTransport::HybridNostr => {
                        format!("{} · {}", self.ui.jam.room_code, self.ui.jam.peer_count)
                    }
                    JamTransport::LanWs => format!("Сеть :{} · {}", m.jam_port, self.ui.jam.peer_count),
                    JamTransport::Off => String::new(),
                },
                JamRole::Guest => match self.ui.jam.transport {
                    JamTransport::HybridP2p | JamTransport::HybridNostr => self.ui.jam.room_code.clone(),
                    JamTransport::LanWs => format!("Сеть · {}", self.ui.jam.peer_count),
                    JamTransport::Off => String::new(),
                },
                JamRole::Off => String::new(),
            },
            ModuleKey::DynamicLights if m.dynamic_lights && (!m.wled_url.trim().is_empty() || !m.ha_url.trim().is_empty()) => {
                "Подключено".into()
            }
            _ => String::new(),
        }
    }

    fn module_row(&self, spec: &ModRow, first: bool, last: bool, wide: bool, cx: &mut Context<Self>) -> gpui::Div {
        let &(_, key, sw_id, ic, title, sub, cfg) = spec;
        let key_str = key.as_str();
        let on = is_mod_on(&self.ui.settings.modules, key);
        let open = cfg && self.expanded_module == Some(key_str);
        let sum = self.summary(key);
        let ic_col = if on { theme::accent_gold() } else { theme::text_muted() };

        let display_sub = if key == ModuleKey::Uncensor && self.is_youtube_only() {
            "Локальные аудиофайлы для подмены отдельных треков"
        } else {
            sub
        };

        let text = col(2.).flex_1().min_w_0()
            .child(div().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(theme::white()).child(title))
            .child(div().truncate().text_xs().text_color(theme::text_secondary()).child(display_sub));
        let mut left = row(12.).id(SharedString::from(format!("mod_row_{key_str}"))).flex_1().min_w_0()
            .child(icon(ic, self.s(16.0), ic_col)).child(text);
        if cfg {
            let clk = cx.listener(move |t, _, _, cx| {
                t.expanded_module = (t.expanded_module != Some(key_str)).then_some(key_str);
                t.confirm_import_backup = false;
                cx.notify();
            });
            left = left.cursor_pointer().on_click(clk);
        } else if key == ModuleKey::DebugHud {
            left = left.cursor_pointer().on_click(cx.listener(move |t, _, window, cx| {
                t.toggle_module_switch(key, window, cx);
            }));
        }

        let mut right = row(12.).flex_shrink_0();
        if !sum.is_empty() {
            right = right.child(
                div()
                    .max_w(self.spx(160.))
                    .truncate()
                    .text_xs()
                    .font_weight(FontWeight::NORMAL)
                    .text_color(theme::text_muted())
                    .child(sum),
            );
        }
        if cfg {
            let (cl, cc) = if open { ("Свернуть", theme::accent_gold()) } else { ("Настроить", theme::text_muted()) };
            let clk = cx.listener(move |t, _, _, cx| {
                t.expanded_module = (t.expanded_module != Some(key_str)).then_some(key_str);
                t.confirm_import_backup = false;
                cx.notify();
            });
            let c_el = lbl(cl, cc, FontWeight::MEDIUM).hover(|s| s.text_color(theme::white()));
            right = right.child(
                div().id(SharedString::from(format!("mod_cfg_{key_str}"))).min_h(self.spx(26.)).py_1().px_2p5().rounded(px(6.))
                    .hover(|s| s.bg(theme::bg_chip())).cursor_pointer().flex().items_center().on_click(clk).child(c_el),
            );
        }
        if !sw_id.is_empty() {
            let clk = cx.listener(move |t, _, window, cx| t.toggle_module_switch(key, window, cx));
            right = right.child(
                div().id(SharedString::from(format!("mod_tog_{key_str}"))).cursor_pointer().on_click(clk)
                    .child(compact_toggle(sw_id, on)),
            );
        } else if key == ModuleKey::Backup {
            let clk = cx.listener(|t, _, _, cx| t.export_backup(cx));
            right = right.child(self.chip("mod_bak_quick_export", "Экспорт", None, clk));
        }

        let drawer_el = if open {
            self.render_drawer(key, wide, cx)
        } else {
            None
        };
        let mut r = col(0.).w_full();
        if !first { r = r.border_t_1().border_color(theme::hairline()); }
        let mut hdr_row = div().w_full().min_h(self.spx(56.)).px_4().py_3().hover(|s| s.bg(rgba(0xffffff05)))
            .flex().items_center().justify_between().gap_3().child(left).child(right);
        let card_r = self.lg_card_radius(10.0);
        if first {
            hdr_row = hdr_row.rounded_t(px(card_r));
        }
        if last && drawer_el.is_none() {
            hdr_row = hdr_row.rounded_b(px(card_r));
        }
        r = r.child(hdr_row);
        if let Some(mut d) = drawer_el {
            if last {
                d = d.rounded_b(px(card_r));
            }
            r = r.child(d);
        }
        r
    }

    fn render_drawer(&self, key: ModuleKey, wide: bool, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let simp = |d: &'static str, id: &'static str, bl: &'static str, ic: Icon, cb: ClickFn| {
            drawer().child(btw().child(sec_t(d)).child(self.chip(id, bl, Some(ic), cb)))
        };
        match key {
            ModuleKey::SpeedPitch => Some(self.drawer_speed_pitch(cx)),
            ModuleKey::AbLoop => Some(self.drawer_ab_loop(cx)),
            ModuleKey::SleepTimer => Some(self.drawer_sleep_timer(cx)),
            ModuleKey::Uncensor => Some(self.drawer_uncensor(cx)),
            ModuleKey::PowerBar => Some(simp("Быстрый поиск треков, плейлистов и команд по Ctrl+K", "mod_open_powerbar", "Открыть Ctrl+K", Icon::Search, Box::new(cx.listener(|t, _, w, cx| {
                t.open_power_bar_from_modules(w, cx);
            })))),
            ModuleKey::Visualizer => Some(self.drawer_visualizer(cx)),
            ModuleKey::PipLyrics => Some(simp(
                if self.pip_window.is_some() { "Мини-окно текста сейчас открыто" } else { "Мини-окно скрыто" },
                "mod_pip_toggle",
                "Открыть / скрыть окно",
                Icon::Fullscreen,
                Box::new(cx.listener(|t, _, _, cx| {
                    if t.pip_window.is_none() && !t.ui.settings.modules.pip_lyrics {
                        t.ui.settings.modules.pip_lyrics = true;
                        t.core.mutate_modules(|c| c.pip_lyrics = true);
                    }
                    t.toggle_pip_lyrics(cx);
                })),
            )),
            ModuleKey::LyricsPlus => Some(self.drawer_seg("Язык перевода", &[("mod_lyr_ru", "ru", "RU"), ("mod_lyr_en", "en", "EN"), ("mod_lyr_uk", "uk", "UK"), ("mod_lyr_de", "de", "DE"), ("mod_lyr_es", "es", "ES")], &self.ui.settings.modules.lyrics_translate_lang, |c, v| c.lyrics_translate_lang = v.into(), cx)),
            ModuleKey::ListeningStats => Some(simp("Топ треков, артистов и активность по часам из локальной истории", "mod_open_stats", "Открыть статистику", Icon::ChartBar, Box::new(cx.listener(|t, _, _, cx| t.navigate(Page::Stats, cx))))),
            ModuleKey::PlaylistTools => Some(self.drawer_playlist_tools(wide, cx)),
            ModuleKey::Bookmarks => Some(self.drawer_bookmarks(cx)),
            ModuleKey::Trashbin => Some(self.drawer_trashbin(cx)),
            ModuleKey::Jam => Some(self.drawer_jam(cx)),
            ModuleKey::DynamicLights => Some(self.drawer_dynamic_lights(wide, cx)),
            ModuleKey::Backup => Some(self.drawer_backup(cx)),
            ModuleKey::DebugHud | ModuleKey::CatJam | ModuleKey::Tagify | ModuleKey::QueueTime | ModuleKey::DjInfoCredits => None,
        }
    }

    fn drawer_seg(&self, title: &'static str, opts: &[(&'static str, &'static str, &'static str)], cur: &str, set: fn(&mut ModulesConfig, &str), cx: &mut Context<Self>) -> gpui::Div {
        let mut r = row(6.).flex_wrap();
        for &(id, val, l) in opts {
            let cb = cx.listener(move |t, _, _, cx| { set(&mut t.ui.settings.modules, val); t.core.mutate_modules(move |c| set(c, val)); cx.notify(); });
            r = r.child(self.seg(id, l, cur.eq_ignore_ascii_case(val), cb));
        }
        drawer().child(btw().child(sec_t(title)).child(r))
    }

    fn drawer_visualizer(&self, cx: &mut Context<Self>) -> gpui::Div {
        let style = self.ui.settings.modules.visualizer_style.clone();
        let dock_on = self.visualizer_dock_open;
        let mut r = row(6.).flex_wrap();
        for &(id, val, l) in &[
            ("mod_vis_bars", "bars", "Спектр"),
            ("mod_vis_wave", "wave", "Волна"),
            ("mod_vis_radial", "radial", "Кольцо"),
        ] {
            let cb = cx.listener(move |t, _, _, cx| {
                t.ui.settings.modules.visualizer_style = val.into();
                t.core.mutate_modules(move |c| c.visualizer_style = val.into());
                cx.notify();
            });
            r = r.child(self.seg(id, l, style.eq_ignore_ascii_case(val), cb));
        }
        let dock_btn = self.opt_btn(
            dock_on,
            "mod_vis_dock_btn",
            if dock_on { "Панель в плеере: ВКЛ" } else { "Показать в плеере" },
            Icon::Visualizer,
            cx.listener(|t, _, _, cx| {
                if !t.ui.settings.modules.visualizer {
                    t.toggle_mod(ModuleKey::Visualizer, cx);
                } else {
                    t.visualizer_dock_open = !t.visualizer_dock_open;
                    cx.notify();
                }
            }),
        );
        drawer()
            .child(
                div()
                    .w_full()
                    .h(self.spx(80.))
                    .px_3()
                    .py_1p5()
                    .rounded(px(8.))
                    .bg(theme::bg_recessed())
                    .border_1()
                    .border_color(theme::hairline())
                    .child(crate::visualizer::render_visualizer(
                        &self.visualizer_state,
                        &style,
                        theme::accent_gold(),
                        theme::accent_secondary(),
                        self.s(64.0),
                        true,
                    )),
            )
            .child(btw().child(r).child(dock_btn))
    }

    fn drawer_speed_pitch(&self, cx: &mut Context<Self>) -> gpui::Div {
        let sp = if self.ui.playback_speed > 0.1 { self.ui.playback_speed } else { 1.0 };
        let pt = self.ui.pitch_semitones;
        let modf = (sp - 1.0).abs() > 0.01 || pt.abs() > 0.05;

        let mut presets = row(6.).flex_wrap().child(div().w(self.spx(72.)).flex_shrink_0().child(mut_t("Пресеты")));
        for (id, l, p_sp, p_pt) in [
            ("mod_sp_pre_slowed", "Slowed 0.85×", 0.85f32, 0.0f32),
            ("mod_sp_pre_norm", "Норма 1.0×", 1.0f32, 0.0f32),
            ("mod_sp_pre_nc", "Nightcore 1.2× +2 пт", 1.2f32, 2.0f32),
        ] {
            let active = (sp - p_sp).abs() < 0.015 && (pt - p_pt).abs() < 0.15;
            presets = presets.child(self.seg(
                id,
                l,
                active,
                cx.listener(move |t, _, _, cx| t.set_sp(p_sp, p_pt, cx)),
            ));
        }

        let mut sr = row(6.).flex_wrap().child(div().w(self.spx(72.)).flex_shrink_0().child(mut_t("Скорость")));
        for (id, l, v) in [("mod_sp_080", "0.8×", 0.80), ("mod_sp_085", "0.85×", 0.85), ("mod_sp_100", "1.0×", 1.00), ("mod_sp_115", "1.15×", 1.15), ("mod_sp_120", "1.2×", 1.20)] {
            sr = sr.child(self.seg(id, l, (sp - v).abs() < 0.015, cx.listener(move |t, _, _, cx| t.set_sp(v, t.ui.pitch_semitones, cx))));
        }
        for (id, l, d) in [("mod_sp_dec", "−", -0.05f32), ("mod_sp_inc", "+", 0.05f32)] {
            sr = sr.child(self.seg(id, l, false, cx.listener(move |t, _, _, cx| {
                let b = if t.ui.playback_speed > 0.1 { t.ui.playback_speed } else { 1.0 };
                t.set_sp((((b + d) * 100.0).round() / 100.0).clamp(0.5, 2.0), t.ui.pitch_semitones, cx);
            })));
        }

        let mut pr = row(6.).flex_wrap().child(div().w(self.spx(72.)).flex_shrink_0().child(mut_t("Тон")));
        for (id, l, st) in [("mod_pt_m2", "−2 пт", -2.0), ("mod_pt_m1", "−1 пт", -1.0), ("mod_pt_0", "0", 0.0), ("mod_pt_p1", "+1 пт", 1.0), ("mod_pt_p2", "+2 пт", 2.0)] {
            pr = pr.child(self.seg(id, l, (pt - st).abs() < 0.25, cx.listener(move |t, _, _, cx| {
                t.set_sp(if t.ui.playback_speed > 0.1 { t.ui.playback_speed } else { 1.0 }, st, cx);
            })));
        }
        for (id, l, d) in [("mod_pt_dec", "−", -1.0f32), ("mod_pt_inc", "+", 1.0f32)] {
            pr = pr.child(self.seg(id, l, false, cx.listener(move |t, _, _, cx| {
                let cur = if t.ui.playback_speed > 0.1 { t.ui.playback_speed } else { 1.0 };
                t.set_sp(cur, (t.ui.pitch_semitones + d).clamp(-6.0, 6.0), cx);
            })));
        }
        if modf { pr = pr.child(self.chip("mod_sp_reset", "Сброс", None, cx.listener(|t, _, _, cx| t.set_sp(1.0, 0.0, cx)))); }
        drawer().child(presets).child(sr).child(pr)
    }

    fn drawer_ab_loop(&self, cx: &mut Context<Self>) -> gpui::Div {
        let status = match (self.ui.ab_loop_a, self.ui.ab_loop_b) {
            (Some(a), Some(b)) => format!("A {} — B {}", theme::format_mmss(a), theme::format_mmss(b)),
            (Some(a), None) => format!("Точка A: {} (ждёт B)", theme::format_mmss(a)),
            (None, _) => "Петля не задана".into(),
        };
        let on = self.ui.ab_loop_a.is_some();
        let cyc = cx.listener(|t, _, _, cx| {
            t.core.cycle_ab_loop();
            let (a, b) = {
                let st = t.core.state.read();
                (st.ab_loop_a, st.ab_loop_b)
            };
            (t.ui.ab_loop_a, t.ui.ab_loop_b) = (a, b);
            if a.is_some() && !t.ui.settings.modules.ab_loop {
                t.ui.settings.modules.ab_loop = true;
                t.core.mutate_modules(|c| c.ab_loop = true);
            }
            cx.notify();
        });
        let clr = cx.listener(|t, _, _, cx| {
            t.core.clear_ab_loop();
            (t.ui.ab_loop_a, t.ui.ab_loop_b) = (None, None);
            cx.notify();
        });
        let btn = self.opt_btn(on, "mod_ab_cycle", "Поставить A / B / Сброс", Icon::Repeat, cyc);
        let right = row(8.).child(btn).when(on, |d| d.child(self.chip("mod_ab_clear", "Очистить", None, clr)));
        drawer().child(btw().child(sec_t(status)).child(right))
    }

    fn drawer_sleep_timer(&self, cx: &mut Context<Self>) -> gpui::Div {
        let status = if self.ui.sleep_after_current {
            "Пауза после текущего трека".into()
        } else if let Some(e) = self.ui.sleep_timer_end_ts {
            format!("Осталось {}", fmt_cd((e - chrono::Utc::now().timestamp()).max(0)))
        } else {
            "Выключен".into()
        };
        let off = !self.ui.sleep_after_current && self.ui.sleep_timer_end_ts.is_none();
        let mut btns = row(6.).flex_wrap().child(self.seg("mod_slp_off", "Выкл", off, cx.listener(|t, _, _, cx| t.set_sleep(None, cx))));
        for (id, l, m) in [("mod_slp_15", "15 мин", 15), ("mod_slp_30", "30 мин", 30), ("mod_slp_45", "45 мин", 45), ("mod_slp_60", "60 мин", 60)] {
            btns = btns.child(self.seg(id, l, false, cx.listener(move |t, _, _, cx| t.set_sleep(Some(m), cx))));
        }
        let aft = cx.listener(|t, _, _, cx| {
            let next = !t.ui.sleep_after_current;
            if next && !t.ui.settings.modules.sleep_timer {
                t.ui.settings.modules.sleep_timer = true;
                t.core.mutate_modules(|c| c.sleep_timer = true);
            }
            t.core.set_sleep_after_current(next);
            t.ui.sleep_after_current = next;
            if next {
                t.ui.sleep_timer_end_ts = None;
                t.show_toast("Пауза после текущего трека");
            }
            cx.notify();
        });
        btns = btns.child(self.seg("mod_slp_after", "После трека", self.ui.sleep_after_current, aft));
        drawer().child(sec_t(status)).child(btns)
    }

    fn drawer_uncensor(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        let active_urls = m.effective_uncensor_manifest_urls();
        let warn_acked = m.uncensor_external_warn_acked;
        let mut ov: Vec<_> = m.local_audio_overrides.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        ov.sort_by(|a, b| a.0.cmp(&b.0));
        let cur = self.ui.current_track.clone();
        let cur_val = cur.as_ref().and_then(|t| m.local_audio_overrides.get(&t.id).cloned()).unwrap_or_default();

        let add_cb = cx.listener(move |t, _, w, cx| {
            if let Some(ref tr) = cur {
                t.open_input_modal(
                    InputModal::SetLocalAudioOverride { track_id: tr.id.clone(), track_title: tr.display_title() },
                    cur_val.clone(),
                    w,
                    cx,
                );
            } else {
                t.show_toast("Нет активного трека для подмены");
                cx.notify();
            }
        });
        let btn = self.opt_btn(self.ui.current_track.is_some(), "mod_ov_add_cur", "Подменить текущий трек…", Icon::Folder, add_cb);
        let badge_txt = self.ui.current_track_uncensor_badge.as_deref()
            .map(|b| format!(" · Сейчас: {b}"))
            .unwrap_or_default();
        let is_yt_only = self.is_youtube_only();
        let desc = if is_yt_only {
            format!("Подмена отдельных треков локальными аудиофайлами с диска.{badge_txt}")
        } else {
            format!(
                "Автоматически ищет оригинальные версии без цензуры в каталоге Яндекса и локальных файлах. Подключённые базы list_v2.json (например, FkCensorData) восстанавливают оригинальное аудио, удалённые альбомы и треки в каталоге и поиске, а также тексты без цензуры.{badge_txt}"
            )
        };

        let warn_banner = div()
            .w_full()
            .px_3()
            .py_2()
            .rounded(px(7.))
            .bg(rgba(0xf59e0b18))
            .border_1()
            .border_color(rgba(0xf59e0b44))
            .text_xs()
            .text_color(rgba(0xfde68aff))
            .child(
                "Внимание: внешние базы поддерживаются сторонними людьми, а не Noctune. \
                 Аудиофайлы по этим ссылкам не проверяются — внутри могут быть версии с матом, \
                 перезаливы, шум или постороннее аудио, а зеркала могут отвалиться в любой момент. Подключай на свой риск.",
            );

        let mut presets_row = row(6.).w_full().flex_wrap();
        for preset in noctune_core::uncensor::KNOWN_UNCENSOR_MANIFESTS {
            let p_url = preset.url.to_string();
            let p_name = preset.name.to_string();
            let is_on = active_urls.iter().any(|u| u == preset.url);
            let st_suffix = self
                .ui
                .uncensor_manifest_statuses
                .iter()
                .find(|(u, _, _)| u == preset.url)
                .map(|(_, cnt, err)| {
                    if err.is_some() {
                        " · ошибка".to_string()
                    } else {
                        format!(" · {cnt}")
                    }
                })
                .unwrap_or_default();
            let chip_label = if is_on {
                format!("✓ {}{}", preset.name, st_suffix)
            } else {
                format!("+ {}", preset.name)
            };
            let bg = if is_on {
                theme::with_alpha(theme::accent_gold(), 0.22)
            } else {
                theme::bg_chip()
            };
            let hv = if is_on {
                theme::with_alpha(theme::accent_gold(), 0.32)
            } else {
                theme::bg_chip_hover()
            };
            let bc = is_on.then(|| theme::with_alpha(theme::accent_gold(), 0.55));
            let cb = cx.listener(move |t, _, _, cx| {
                let urls = t.ui.settings.modules.effective_uncensor_manifest_urls();
                if urls.iter().any(|u| u == &p_url) {
                    let mut next = urls;
                    next.retain(|u| u != &p_url);
                    t.ui.settings.modules.uncensor_manifest_urls = next;
                    t.ui.settings.modules.uncensor_manifest_url.clear();
                    t.core.remove_uncensor_manifest_url(&p_url);
                    if t.pending_uncensor_manifest.as_ref().is_some_and(|(_, u)| u == &p_url) {
                        t.pending_uncensor_manifest = None;
                    }
                } else if !t.ui.settings.modules.uncensor_external_warn_acked {
                    t.pending_uncensor_manifest = Some((p_name.clone(), p_url.clone()));
                } else {
                    if !t.ui.settings.modules.prefer_original_tracks {
                        t.ui.settings.modules.prefer_original_tracks = true;
                        t.core.mutate_modules(|c| c.prefer_original_tracks = true);
                    }
                    let mut next = urls;
                    if !next.iter().any(|u| u == &p_url) {
                        next.push(p_url.clone());
                    }
                    t.ui.settings.modules.uncensor_manifest_urls = next;
                    t.ui.settings.modules.uncensor_manifest_url.clear();
                    t.core.add_uncensor_manifest_url(p_url.clone());
                    t.show_toast(format!("Подключаю «{p_name}» (сторонний источник)…"));
                }
                cx.notify();
            });
            presets_row = presets_row.child(self.btn_b(
                SharedString::from(format!("mod_unc_pre_{}", preset.id)),
                SharedString::from(chip_label),
                None,
                BtnColors { bg, hv, fg: theme::white(), bc, h: 28. },
                cb,
            ));
        }

        let preset_hints = mut_t(
            noctune_core::uncensor::KNOWN_UNCENSOR_MANIFESTS
                .iter()
                .map(|p| format!("{} ({})", p.name, p.hint))
                .collect::<Vec<_>>()
                .join("  ·  "),
        );

        let confirm_box = self.pending_uncensor_manifest.as_ref().map(|(name, url)| {
            let u_ok = url.clone();
            let n_ok = name.clone();
            let ok_cb = cx.listener(move |t, _, _, cx| {
                t.ui.settings.modules.uncensor_external_warn_acked = true;
                t.core.set_uncensor_external_warn_acked(true);
                if !t.ui.settings.modules.prefer_original_tracks {
                    t.ui.settings.modules.prefer_original_tracks = true;
                    t.core.mutate_modules(|c| c.prefer_original_tracks = true);
                }
                let mut next = t.ui.settings.modules.effective_uncensor_manifest_urls();
                if !next.iter().any(|u| u == &u_ok) {
                    next.push(u_ok.clone());
                }
                t.ui.settings.modules.uncensor_manifest_urls = next;
                t.ui.settings.modules.uncensor_manifest_url.clear();
                t.core.add_uncensor_manifest_url(u_ok.clone());
                t.pending_uncensor_manifest = None;
                t.show_toast(format!("Подключаю сторонний лист «{n_ok}»…"));
                cx.notify();
            });
            let cancel_cb = cx.listener(|t, _, _, cx| {
                t.pending_uncensor_manifest = None;
                cx.notify();
            });
            div()
                .w_full()
                .px_3()
                .py_2()
                .rounded(px(7.))
                .bg(rgba(0xf59e0b24))
                .border_1()
                .border_color(rgba(0xf59e0b77))
                .child(btw()
                    .child(div().flex_1().min_w(px(220.)).text_xs().text_color(theme::white()).child(format!(
                        "Подключить сторонний лист «{name}»? Аудиофайл берётся не с серверов Яндекса и может содержать что угодно.",
                    )))
                    .child(row(6.)
                        .child(self.pri("mod_unc_confirm_ok", "Понял, подключить", Some(Icon::Check), ok_cb))
                        .child(self.chip("mod_unc_confirm_cancel", "Отмена", None, cancel_cb))))
        });

        let mut active_list = col(6.).w_full();
        if active_urls.is_empty() {
            active_list = active_list.child(mut_t("Листы подмен не подключены — выбери базу выше или добавь свою ссылку."));
        } else {
            for (i, url) in active_urls.iter().enumerate() {
                let u_del = url.clone();
                let friendly = noctune_core::uncensor::KNOWN_UNCENSOR_MANIFESTS
                    .iter()
                    .find(|p| p.url == url)
                    .map(|p| p.name.to_string())
                    .unwrap_or_else(|| truncate(url, 48));
                let (status_str, is_err) = match self
                    .ui
                    .uncensor_manifest_statuses
                    .iter()
                    .find(|(u, _, _)| u == url)
                {
                    Some((_, _, Some(err))) => (format!("ошибка: {}", truncate(err, 42)), true),
                    Some((_, cnt, None)) => (format!("{cnt} тр."), false),
                    None => ("загрузка…".to_string(), false),
                };
                let del_cb = cx.listener(move |t, _, _, cx| {
                    let mut next = t.ui.settings.modules.effective_uncensor_manifest_urls();
                    next.retain(|u| u != &u_del);
                    t.ui.settings.modules.uncensor_manifest_urls = next;
                    t.ui.settings.modules.uncensor_manifest_url.clear();
                    t.core.remove_uncensor_manifest_url(&u_del);
                    cx.notify();
                });
                let left = row(8.)
                    .flex_1()
                    .min_w_0()
                    .child(trunc_w(friendly))
                    .child(lbl(
                        status_str,
                        if is_err { theme::danger_red() } else { theme::text_muted() },
                        FontWeight::MEDIUM,
                    ));
                let del = self.dng(SharedString::from(format!("mod_unc_del_{i}")), "Убрать", Icon::Close, del_cb);
                active_list = active_list.child(card_row(SharedString::from(format!("mod_unc_act_{i}")), left, del));
            }
        }

        let catalog_stats = format_uncensor_catalog_stats(
            self.ui.uncensor_manifest_count,
            self.ui.uncensor_manifest_albums_count,
            self.ui.uncensor_manifest_lyrics_count,
        );
        let reload_cb = cx.listener(|t, _, _, cx| {
            if !t.ui.settings.modules.prefer_original_tracks {
                t.ui.settings.modules.prefer_original_tracks = true;
                t.core.mutate_modules(|c| c.prefer_original_tracks = true);
                t.show_toast("Модуль «Оригиналы» включён — обновляю листы подмен…");
            } else {
                t.show_toast("Обновляю листы подмен…");
            }
            let c = t.core.clone();
            t.rt.spawn(async move { c.reload_uncensor_manifests(true).await });
            cx.notify();
        });
        let man_hdr_txt = match catalog_stats {
            Some(stats) => format!(
                "Подключённые листы ({}) · восстановлено: {stats}",
                active_urls.len()
            ),
            None => format!("Подключённые листы ({})", active_urls.len()),
        };
        let man_hdr = btw()
            .child(sec_t(man_hdr_txt))
            .when(!active_urls.is_empty(), |d| {
                d.child(self.chip("mod_unc_reload_all", "Обновить все", Some(Icon::Repeat), reload_cb))
            });

        let man_in = self.inp(
            ModInputSpec {
                id: "mod_unc_man_in",
                label: "",
                field: ActiveField::ModuleUncensorManifest,
                val: &self.module_uncensor_manifest_input,
                ph: "Ссылка или путь к своему файлу подмен (.json)",
                secret: false,
            },
            |t| t.module_uncensor_manifest_input.clear(),
            cx,
        );
        let man_add = cx.listener(move |t, _, _, cx| {
            let u = t.module_uncensor_manifest_input.trim().to_string();
            if u.is_empty() {
                t.show_toast("Вставь URL или путь к JSON-файлу");
                return cx.notify();
            }
            let is_remote = u.starts_with("http://") || u.starts_with("https://");
            if is_remote && !warn_acked && !t.ui.settings.modules.uncensor_external_warn_acked {
                t.pending_uncensor_manifest = Some((truncate(&u, 32), u));
                return cx.notify();
            }
            if !t.ui.settings.modules.prefer_original_tracks {
                t.ui.settings.modules.prefer_original_tracks = true;
                t.core.mutate_modules(|c| c.prefer_original_tracks = true);
            }
            let mut next = t.ui.settings.modules.effective_uncensor_manifest_urls();
            if !next.iter().any(|x| x == &u) {
                next.push(u.clone());
            }
            t.ui.settings.modules.uncensor_manifest_urls = next;
            t.ui.settings.modules.uncensor_manifest_url.clear();
            t.core.add_uncensor_manifest_url(u);
            t.module_uncensor_manifest_input.clear();
            cx.notify();
        });

        let mut list = col(6.).w_full();
        if ov.is_empty() {
            list = list.child(mut_t("Локальные подмены не настроены."));
        }
        for (i, (tid, path)) in ov.into_iter().enumerate() {
            let s = format!("{}  ·  #{tid} ({path})", self.track_lbl(&tid));
            let del_cb = cx.listener(move |t, _, _, cx| {
                t.core.clear_local_audio_override(&tid);
                t.ui.settings.modules.local_audio_overrides.remove(&tid);
                cx.notify();
            });
            let del = self.dng(SharedString::from(format!("mod_ov_del_{i}")), "Удалить", Icon::Close, del_cb);
            list = list.child(card_row(SharedString::from(format!("mod_ov_r_{i}")), trunc_w(s), del));
        }

        if is_yt_only {
            return drawer()
                .child(btw().child(div().flex_1().min_w(px(220.)).child(sec_t(desc))).child(btn))
                .child(list);
        }

        drawer()
            .child(btw().child(div().flex_1().min_w(px(220.)).child(sec_t(desc))).child(btn))
            .child(warn_banner)
            .when_some(confirm_box, |d, box_el| d.child(box_el))
            .child(col(6.).w_full()
                .child(sec_t("Быстрое подключение баз комьюнити"))
                .child(presets_row)
                .child(preset_hints))
            .child(col(6.).w_full()
                .child(man_hdr)
                .child(active_list)
                .child(row(8.).w_full().flex_wrap().child(man_in).child(self.pri("mod_unc_man_add", "Добавить", None, man_add))))
            .child(list)
    }

    fn combine_picker(&self, is_a: bool, sel: Option<(u64, u64)>, cx: &mut Context<Self>) -> gpui::Div {
        let label = sel
            .and_then(|(o, k)| self.ui.playlists.iter().find(|p| p.owner_uid() == o && p.kind == k))
            .map(|p| format!("{} ({})", truncate(&p.title, 26), p.track_count))
            .unwrap_or_else(|| "Не выбран".into());
        let (p_id, n_id) = if is_a { ("mod_comb_a_prev", "mod_comb_a_next") } else { ("mod_comb_b_prev", "mod_comb_b_next") };
        let prev = cx.listener(move |t, _, _, cx| t.step_combine(is_a, -1, cx));
        let next = cx.listener(move |t, _, _, cx| t.step_combine(is_a, 1, cx));
        col(4.)
            .child(mut_t(if is_a { "Плейлист A" } else { "Плейлист B" }))
            .child(row(6.).w_full().child(self.chip(p_id, "<", None, prev)).child(box_lbl(label, self.spx(28.))).child(self.chip(n_id, ">", None, next)))
    }

    fn drawer_playlist_tools(&self, wide: bool, cx: &mut Context<Self>) -> gpui::Div {
        let (sel_a, sel_b) = self.combine_pair();
        let mut ms = row(6.).flex_wrap();
        for (id, mode, l) in [
            ("mod_comb_union", CombineMode::Union, "Объединить"),
            ("mod_comb_inter", CombineMode::Intersect, "Пересечение"),
            ("mod_comb_diff", CombineMode::Difference, "Разность"),
        ] {
            let cb = cx.listener(move |t, _, _, cx| { t.combine_mode = mode; cx.notify(); });
            ms = ms.child(self.seg(id, l, self.combine_mode == mode, cb));
        }
        let distinct_pair = matches!((sel_a, sel_b), (Some(a), Some(b)) if a != b);
        let pick = if self.ui.playlists.is_empty() {
            mut_t("Плейлисты ещё не загружены.")
        } else if self.ui.playlists.len() < 2 {
            col(6.)
                .w_full()
                .child(pair(wide, self.combine_picker(true, sel_a, cx), self.combine_picker(false, sel_b, cx)))
                .child(mut_t("Для комбинатора нужно минимум два разных плейлиста."))
        } else {
            let base = pair(wide, self.combine_picker(true, sel_a, cx), self.combine_picker(false, sel_b, cx));
            if distinct_pair {
                base
            } else {
                col(6.)
                    .w_full()
                    .child(base)
                    .child(mut_t("Выбери два разных плейлиста — сейчас A и B совпадают."))
            }
        };
        let tin = self.inp(
            ModInputSpec {
                id: "mod_comb_title_in",
                label: "",
                field: ActiveField::ModuleCombineTitle,
                val: &self.combine_title_input,
                ph: "Название нового плейлиста (иначе «Микс: A + B»)",
                secret: false,
            },
            |t| t.combine_title_input.clear(),
            cx,
        );
        let play_cb = cx.listener(|t, _, _, cx| {
            let (Some((oa, ka)), Some((ob, kb))) = t.combine_pair() else {
                t.show_toast("Для комбинатора нужно минимум два разных плейлиста");
                return cx.notify();
            };
            if (oa, ka) == (ob, kb) {
                t.show_toast("Выбери два разных плейлиста — A и B совпадают");
                return cx.notify();
            }
            let (mode, c) = (t.combine_mode, t.core.clone());
            t.show_toast("Собираю плейлисты в очередь…");
            t.rt.spawn(async move { c.combine_playlists(oa, ka, ob, kb, mode, None).await });
            cx.notify();
        });
        let save_cb = cx.listener(|t, _, _, cx| {
            let (Some((oa, ka)), Some((ob, kb))) = t.combine_pair() else {
                t.show_toast("Для комбинатора нужно минимум два разных плейлиста");
                return cx.notify();
            };
            if (oa, ka) == (ob, kb) {
                t.show_toast("Выбери два разных плейлиста — A и B совпадают");
                return cx.notify();
            }
            let custom = t.combine_title_input.trim().to_string();
            let save_title = if !custom.is_empty() {
                custom
            } else {
                let name_a = t
                    .ui
                    .playlists
                    .iter()
                    .find(|p| p.owner_uid() == oa && p.kind == ka)
                    .map(|p| truncate(&p.title, 24))
                    .unwrap_or_else(|| "A".into());
                let name_b = t
                    .ui
                    .playlists
                    .iter()
                    .find(|p| p.owner_uid() == ob && p.kind == kb)
                    .map(|p| truncate(&p.title, 24))
                    .unwrap_or_else(|| "B".into());
                format!("Микс: {name_a} + {name_b}")
            };
            t.combine_title_input.clear();
            let (mode, c) = (t.combine_mode, t.core.clone());
            t.show_toast(format!("Сохраняю плейлист «{save_title}»…"));
            t.rt.spawn(async move {
                c.combine_playlists(oa, ka, ob, kb, mode, Some(save_title))
                    .await
            });
            cx.notify();
        });
        drawer()
            .child(pick)
            .child(btw().child(mut_t("Операция")).child(ms))
            .child(
                row(8.)
                    .w_full()
                    .flex_wrap()
                    .child(tin)
                    .child(self.pri("mod_comb_play", "Слушать результат", Some(Icon::Play), play_cb))
                    .child(self.chip(
                        "mod_comb_save",
                        "Сохранить как плейлист",
                        Some(Icon::Playlist),
                        save_cb,
                    )),
            )
    }

    fn drawer_bookmarks(&self, cx: &mut Context<Self>) -> gpui::Div {
        let bms = &self.ui.settings.modules.bookmarks;
        let mut list = col(6.).w_full();
        if bms.is_empty() {
            list = list.child(mut_t("Пока нет сохранённых закладок."));
        }
        for (i, bm) in bms.iter().enumerate() {
            let (bm_j, bm_id) = (bm.clone(), bm.id.clone());
            let title = if bm.note.is_empty() {
                format!("{} — {}", bm.track.display_title(), bm.track.artist_names())
            } else {
                format!("{} — {} · {}", bm.track.display_title(), bm.track.artist_names(), bm.note)
            };
            let del_cb = cx.listener(move |t, _, _, cx| {
                cx.stop_propagation();
                t.core.remove_bookmark(&bm_id);
                t.ui.settings.modules.bookmarks.retain(|b| b.id != bm_id);
                cx.notify();
            });
            let jmp_cb = cx.listener(move |t, _, _, _| {
                let (c, tg) = (t.core.clone(), bm_j.clone());
                t.rt.spawn(async move { c.jump_to_bookmark(tg).await });
            });
            let del = self.dng(SharedString::from(format!("mod_bm_del_{i}")), "Удалить", Icon::Trash, del_cb);
            let ts = lbl(theme::format_mmss(bm.position_secs), theme::accent_gold(), FontWeight::SEMIBOLD);
            let left = row(8.).flex_1().min_w_0().child(icon(Icon::Play, self.s(11.5), theme::accent_gold())).child(ts).child(trunc_w(title));
            list = list.child(
                card_row(SharedString::from(format!("mod_bm_go_{i}")), left, del)
                    .hover(|s| s.bg(theme::bg_row_hover())).cursor_pointer().on_click(jmp_cb),
            );
        }
        let add_cb = cx.listener(|t, _, w, cx| {
            if t.ui.current_track.is_some() {
                t.open_input_modal(InputModal::AddBookmark, String::new(), w, cx);
            } else {
                t.show_toast("Нет активного трека для закладки");
                cx.notify();
            }
        });
        let btn = self.opt_btn(self.ui.current_track.is_some(), "mod_bm_add", "Сохранить текущий момент", Icon::Plus, add_cb);
        drawer()
            .child(btw().child(sec_t(format!("Сохранённые закладки ({})", bms.len()))).child(btn))
            .child(list)
    }

    fn drawer_trashbin(&self, cx: &mut Context<Self>) -> gpui::Div {
        let m = &self.ui.settings.modules;
        let arts: Vec<_> = m.blocked_artists.iter().map(|a| (a.clone(), a.clone())).collect();
        let trks: Vec<_> = m.blocked_tracks.iter().map(|id| (id.clone(), truncate(&self.track_lbl(id), 36))).collect();
        let mut sh = drawer();
        for (title, empty, items, pfx, is_a) in [
            ("Артисты", "Нет заблокированных артистов", arts, "mod_tb_art", true),
            ("Треки", "Нет заблокированных треков", trks, "mod_tb_trk", false),
        ] {
            let len = items.len();
            let mut ch = row(6.).w_full().flex_wrap();
            if items.is_empty() { ch = ch.child(mut_t(empty)); }
            for (i, (raw, label)) in items.into_iter().enumerate() {
                let cb = cx.listener(move |t, _, _, cx| {
                    if is_a {
                        let lo = raw.trim().to_lowercase();
                        t.core.unblock_artist(&raw);
                        t.ui.settings.modules.blocked_artists.retain(|a| a.trim().to_lowercase() != lo);
                    } else {
                        t.core.unblock_track(&raw);
                        t.ui.settings.modules.blocked_tracks.retain(|id| id != &raw);
                    }
                    cx.notify();
                });
                ch = ch.child(self.chip(SharedString::from(format!("{pfx}_{i}")), label, Some(Icon::Close), cb));
            }
            sh = sh.child(col(6.).child(sec_t(format!("{title} ({len})"))).child(ch));
        }
        sh
    }

    fn drawer_jam(&self, cx: &mut Context<Self>) -> gpui::Div {
        let jam = &self.ui.jam;
        let role = match jam.role {
            JamRole::Off => "Отключён".into(),
            JamRole::Host => format!("Хост · участников: {}", jam.peer_count),
            JamRole::Guest => format!("Гость · участников: {}", jam.peer_count),
        };
        let badge: Option<(&'static str, Hsla)> = match jam.transport {
            JamTransport::HybridP2p => Some(("Прямая связь", theme::badge_green())),
            JamTransport::HybridNostr => Some(("По коду", theme::accent_gold())),
            JamTransport::LanWs => Some(("Локальная сеть", theme::text_secondary())),
            JamTransport::Off => None,
        };

        let mut hdr = btw().child(
            row(8.)
                .child(lbl(role, theme::white(), FontWeight::SEMIBOLD))
                .when_some(badge, |r, (b_lbl, b_col)| {
                    r.child(
                        div()
                            .h(px(20.))
                            .px_2()
                            .rounded(px(6.))
                            .bg(theme::with_alpha(b_col, 0.16))
                            .border_1()
                            .border_color(theme::with_alpha(b_col, 0.36))
                            .flex()
                            .items_center()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(b_col)
                            .whitespace_nowrap()
                            .child(b_lbl),
                    )
                }),
        );
        if let Some(detail) = super::wave::jam_banner_status_detail(jam) {
            hdr = hdr.child(mut_t(detail));
        }

        let mut sh = drawer().child(hdr);

        if jam.role != JamRole::Off && !jam.room_url.is_empty() {
            let share_val = jam.room_url.clone();
            let is_code = !jam.room_code.is_empty();
            let copy_val = share_val.clone();
            let copy_toast = if is_code {
                "Код комнаты скопирован"
            } else {
                "Ссылка Jam-комнаты скопирована"
            };
            sh = sh.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("mod_jam_code_box")
                            .flex_1()
                            .min_w_0()
                            .px_3()
                            .py_2()
                            .rounded(px(8.))
                            .bg(theme::bg_input())
                            .border_1()
                            .border_color(theme::hairline())
                            .hover(|s| s.border_color(theme::with_alpha(theme::accent_gold(), 0.45)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .on_click(cx.listener(move |t, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_val.clone()));
                                t.show_toast(copy_toast);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .when(is_code, |d| {
                                        d.text_sm()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::accent_gold())
                                    })
                                    .when(!is_code, |d| {
                                        d.text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::white())
                                    })
                                    .child(share_val),
                            )
                            .child(mut_t("Скопировать")),
                    )
                    .child(self.chip(
                        "mod_jam_qr_toggle",
                        if self.jam_show_qr { "Скрыть QR" } else { "QR" },
                        None,
                        cx.listener(|t, _, _, cx| {
                            t.jam_show_qr = !t.jam_show_qr;
                            cx.notify();
                        }),
                    )),
            );
            if self.jam_show_qr
                && let Some(qr_uri) =
                    noctune_cache::format_jam_pairing_uri(&jam.room_code, &jam.room_url)
                && let Some((side, modules)) = noctune_api::auth::encode_qr_matrix(&qr_uri)
            {
                sh = sh.child(
                    div()
                        .w_full()
                        .p_3()
                        .rounded(px(10.))
                        .bg(theme::bg_recessed())
                        .border_1()
                        .border_color(theme::hairline())
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .w(px(156.))
                                .h(px(156.))
                                .p(px(8.))
                                .rounded(px(8.))
                                .bg(gpui::rgb(0xffffff))
                                .flex_shrink_0()
                                .child(super::auth::render_qr_canvas(
                                    side,
                                    std::sync::Arc::new(modules),
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::white())
                                        .child("Зайти в Jam с телефона"),
                                )
                                .child(mut_t(
                                    "Открой в Noctune на телефоне вкладку Jam → «Сканировать QR» и наведи камеру.",
                                )),
                        ),
                );
            }
        }

        let ctrl = match jam.role {
            JamRole::Off => {
                let h_cb = cx.listener(|t, _, _, cx| {
                    t.ui.settings.modules.jam_enabled = true;
                    if let Some(code) = t.core.start_jam_host() {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(code.clone()));
                        t.show_toast(format!(
                            "Комната {code} создана и скопирована — отправь другу"
                        ));
                    }
                    cx.notify();
                });
                let lan_cb = cx.listener(|t, _, _, cx| {
                    t.ui.settings.modules.jam_enabled = true;
                    t.core.start_jam_lan_host();
                    cx.notify();
                });
                let j_cb = cx.listener(|t, _, _, cx| {
                    let raw = t.module_jam_url_input.trim().to_string();
                    if raw.is_empty() {
                        t.show_toast("Вставь код комнаты (NOCT-XXXX-XXXX) или адрес локальной сети");
                        return cx.notify();
                    }
                    t.ui.settings.modules.jam_enabled = true;
                    t.core.join_jam_room(raw);
                    cx.notify();
                });
                let u_in = self.inp(
                    ModInputSpec {
                        id: "mod_jam_url_in",
                        label: "",
                        field: ActiveField::ModuleJamUrl,
                        val: &self.module_jam_url_input,
                        ph: "NOCT-7K4M-9P2X — код комнаты или адрес в сети",
                        secret: false,
                    },
                    |t| t.module_jam_url_input.clear(),
                    cx,
                );
                col(8.)
                    .w_full()
                    .child(
                        row(8.)
                            .w_full()
                            .flex_wrap()
                            .child(self.pri("mod_jam_host", "Создать комнату", Some(Icon::Wave), h_cb))
                            .child(u_in)
                            .child(self.chip("mod_jam_join", "Войти", Some(Icon::Link), j_cb)),
                    )
                    .child(
                        btw()
                            .child(mut_t(
                                "Комната по коду (через интернет) — бесплатно и без VPN",
                            ))
                            .child(self.chip(
                                "mod_jam_lan_host",
                                "Локальная сеть",
                                Some(Icon::Link),
                                lan_cb,
                            )),
                    )
            }
            JamRole::Host => {
                let url = jam.room_url.clone();
                let is_code = !jam.room_code.is_empty();
                let btn_lbl = if is_code { "Копировать код" } else { "Копировать ссылку" };
                let toast = if is_code {
                    "Код комнаты скопирован"
                } else {
                    "Ссылка Jam-комнаты скопирована"
                };
                let c_cb = cx.listener(move |t, _, _, cx| {
                    if !url.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                        t.show_toast(toast);
                        cx.notify();
                    }
                });
                let s_cb = cx.listener(|t, _, _, cx| {
                    t.core.stop_jam();
                    cx.notify();
                });
                row(8.)
                    .child(self.pri("mod_jam_copy", btn_lbl, Some(Icon::Link), c_cb))
                    .child(self.dng("mod_jam_stop", "Остановить", Icon::Close, s_cb))
            }
            JamRole::Guest => {
                let url = jam.room_url.clone();
                let is_code = !jam.room_code.is_empty();
                let c_cb = cx.listener(move |t, _, _, cx| {
                    if !url.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                        t.show_toast(if is_code {
                            "Код комнаты скопирован"
                        } else {
                            "Ссылка Jam-комнаты скопирована"
                        });
                        cx.notify();
                    }
                });
                row(8.)
                    .when(!jam.room_url.is_empty(), |r| {
                        r.child(self.chip("mod_jam_guest_copy", "Копировать код", Some(Icon::Link), c_cb))
                    })
                    .child(self.dng(
                        "mod_jam_stop",
                        "Отключиться",
                        Icon::Close,
                        cx.listener(|t, _, _, cx| {
                            t.core.stop_jam();
                            cx.notify();
                        }),
                    ))
            }
        };
        sh.child(ctrl)
    }

    fn drawer_dynamic_lights(&self, wide: bool, cx: &mut Context<Self>) -> gpui::Div {
        let wled = self.inp(ModInputSpec { id: "mod_wled_in", label: "Адрес WLED", field: ActiveField::ModuleWledUrl, val: &self.module_wled_input, ph: "http://192.168.1.50", secret: false }, |t| t.module_wled_input.clear(), cx);
        let ha_u = self.inp(ModInputSpec { id: "mod_ha_url_in", label: "Адрес Home Assistant", field: ActiveField::ModuleHaUrl, val: &self.module_ha_url_input, ph: "http://homeassistant.local:8123", secret: false }, |t| t.module_ha_url_input.clear(), cx);
        let ha_t = self.inp(ModInputSpec { id: "mod_ha_tok_in", label: "Токен доступа HA", field: ActiveField::ModuleHaToken, val: &self.module_ha_token_input, ph: "Долгоживущий токен доступа", secret: true }, |t| t.module_ha_token_input.clear(), cx);
        let ha_e = self.inp(ModInputSpec { id: "mod_ha_ent_in", label: "Лампа (entity_id)", field: ActiveField::ModuleHaEntity, val: &self.module_ha_entity_input, ph: "light.desk_strip", secret: false }, |t| t.module_ha_entity_input.clear(), cx);
        let s_cb = cx.listener(|t, _, _, cx| { t.save_lights(); t.show_toast("Настройки подсветки сохранены"); cx.notify(); });
        let t_cb = cx.listener(|t, _, _, cx| {
            t.save_lights();
            let c = t.core.clone();
            t.rt.spawn(async move { c.test_dynamic_lights().await });
            cx.notify();
        });
        drawer()
            .child(pair(wide, wled, ha_u))
            .child(pair(wide, ha_t, ha_e))
            .child(row(8.).flex_wrap().child(self.pri("mod_lights_save", "Сохранить", Some(Icon::Check), s_cb)).child(self.chip("mod_lights_test", "Тест цвета", Some(Icon::StarFilled), t_cb)))
    }

    fn drawer_backup(&self, cx: &mut Context<Self>) -> gpui::Div {
        let p_in = self.inp(
            ModInputSpec {
                id: "mod_bak_path_in",
                label: "",
                field: ActiveField::ModuleBackupPath,
                val: &self.module_backup_path_input,
                ph: "Путь к файлу резервной копии (.json)",
                secret: false,
            },
            |t| {
                t.module_backup_path_input.clear();
                t.confirm_import_backup = false;
            },
            cx,
        );
        let pick_cb = cx.listener(|t, _, _, cx| t.pick_backup_file(cx));
        let imp_cb = cx.listener(|t, _, _, cx| t.import_backup(cx));
        let imp_btn = if self.confirm_import_backup {
            let r = theme::danger_red();
            self.btn_b(
                "mod_bak_import".into(),
                "Точно импортировать?".into(),
                Some(Icon::Folder),
                BtnColors { bg: r, hv: r, fg: theme::white(), bc: None, h: 28. },
                imp_cb,
            )
        } else {
            self.chip("mod_bak_import", "Импортировать", Some(Icon::Folder), imp_cb)
        };
        drawer()
            .child(
                row(10.)
                    .flex_wrap()
                    .child(self.pri("mod_bak_export", "Экспортировать в Загрузки", Some(Icon::Offline), cx.listener(|t, _, _, cx| t.export_backup(cx))))
                    .child(mut_t("Токены умного дома в бэкап не выгружаются")),
            )
            .child(
                row(8.)
                    .w_full()
                    .flex_wrap()
                    .child(p_in)
                    .child(self.chip("mod_bak_pick", "Выбрать файл…", Some(Icon::Folder), pick_cb))
                    .child(imp_btn),
            )
    }

    fn render_group(&self, tab: ModulesTab, title: &'static str, show_title: bool, wide: bool, cx: &mut Context<Self>) -> gpui::Div {
        let items: Vec<&ModRow> = MODULES.iter().filter(|s| s.0 == tab).collect();
        let len = items.len();
        let mut card = col(0.).w_full().rounded(px(self.lg_card_radius(10.0))).bg(theme::bg_card()).overflow_hidden();
        for (i, spec) in items.into_iter().enumerate() {
            card = card.child(self.module_row(spec, i == 0, i + 1 == len, wide, cx));
        }
        let mut wrap = col(8.).w_full();
        if show_title { wrap = wrap.child(lbl(title, theme::text_muted(), FontWeight::SEMIBOLD)); }
        wrap.child(card)
    }

    pub(super) fn render_modules_page(&self, cx: &mut Context<Self>) -> gpui::Div {
        let accent = theme::accent_gold();
        let (active_total, total_modules) = active_modules_count(&self.ui.settings.modules);
        let wide = self.center_w() >= self.s(680.0);
        let pb_cb = cx.listener(|t, _, w, cx| {
            t.open_power_bar_from_modules(w, cx);
        });

        let is_lg = self.is_liquid_glass();
        let hdr_l = col(2.)
            .child(div().text_2xl().font_weight(FontWeight::BOLD).text_color(theme::white()).child("Модули"))
            .child(
                mut_t(format!("{active_total} из {total_modules} активно"))
                    .when(is_lg, |d| d.font_features(lg_tabular_nums())),
            );
        let hdr_r = row(8.).id("mod_open_powerbar_hdr").min_h(self.spx(32.)).py_1().px_3().rounded(px(self.lg_card_cover_radius(8.0)))
            .bg(theme::bg_chip()).hover(|s| s.bg(theme::bg_chip_hover())).cursor_pointer().on_click(pb_cb)
            .child(icon(Icon::Search, self.s(13.0), theme::text_secondary()))
            .child(lbl("Поиск команд (Ctrl+K)", theme::white(), FontWeight::MEDIUM));
        let hdr = btw().child(hdr_l).child(hdr_r);

        let mut tabs = div().w_full().flex().flex_wrap().items_center().gap_4().border_b_1().border_color(theme::hairline());
        for (id, tab, l) in [
            ("mod_tab_all", ModulesTab::All, "Все"),
            ("mod_tab_audio", ModulesTab::Audio, "Звук"),
            ("mod_tab_visual", ModulesTab::Visual, "Интерфейс"),
            ("mod_tab_library", ModulesTab::Library, "Коллекция"),
            ("mod_tab_sync", ModulesTab::Sync, "Сеть и данные"),
        ] {
            let act = self.modules_tab == tab;
            let (tc, fw, bc) = if act {
                (theme::white(), FontWeight::SEMIBOLD, accent)
            } else {
                (theme::text_secondary(), FontWeight::MEDIUM, rgba(0x00000000).into())
            };
            let cb = cx.listener(move |t, _, _, cx| {
                t.modules_tab = tab;
                t.confirm_import_backup = false;
                cx.notify();
            });
            let t_lbl = div().text_sm().font_weight(fw).text_color(tc).hover(|s| s.text_color(theme::white())).whitespace_nowrap().child(l);
            tabs = tabs.child(div().id(id).pb_2p5().mb(px(-1.)).border_b_2().border_color(bc).cursor_pointer().on_click(cb).child(t_lbl));
        }

        let show_titles = self.modules_tab == ModulesTab::All;
        let mut body = col(20.).w_full();
        for (tab, title) in [
            (ModulesTab::Audio, "Звук"),
            (ModulesTab::Visual, "Интерфейс"),
            (ModulesTab::Library, "Коллекция"),
            (ModulesTab::Sync, "Сеть и данные"),
        ] {
            if self.modules_tab == ModulesTab::All || self.modules_tab == tab {
                body = body.child(self.render_group(tab, title, show_titles, wide, cx));
            }
        }
        col(20.)
            .w_full()
            .px_7()
            .when(is_lg, |d| d.pt_2())
            .when(!is_lg, |d| d.pt_6())
            .pb_10()
            .child(hdr)
            .child(tabs)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        expand_tilde, format_uncensor_catalog_stats, format_uncensor_summary, is_mod_on,
        mod_flag, should_reload_uncensor_on_backup, ModuleKey,
    };
    use noctune_cache::ModulesConfig;

    #[test]
    fn uncensor_summary_and_stats_format_restored_counts_cleanly() {
        assert_eq!(format_uncensor_summary(1, 0, 0, 0), "Листов: 1");
        assert_eq!(format_uncensor_summary(1, 3400, 0, 0), "Листов: 1 · 3400 тр.");
        assert_eq!(
            format_uncensor_summary(1, 3400, 84, 1600),
            "Листов: 1 · 3400 тр. · 84 альб. · 1600 текст."
        );

        assert_eq!(format_uncensor_catalog_stats(0, 0, 0), None);
        assert_eq!(
            format_uncensor_catalog_stats(3400, 0, 0),
            Some("3400 треков".to_owned())
        );
        assert_eq!(
            format_uncensor_catalog_stats(3400, 84, 1600),
            Some("3400 треков · 84 альбома · 1600 текстов".to_owned())
        );
    }

    #[test]
    fn debug_overlay_is_opt_in() {
        let mut cfg = ModulesConfig::default();
        assert!(!is_mod_on(&cfg, ModuleKey::DebugHud));
        *mod_flag(&mut cfg, ModuleKey::DebugHud).unwrap() = true;
        assert!(is_mod_on(&cfg, ModuleKey::DebugHud));
    }

    #[test]
    fn uncensor_key_maps_to_prefer_original_tracks() {
        let mut cfg = ModulesConfig::default();
        assert!(!is_mod_on(&cfg, ModuleKey::Uncensor));
        let flag = mod_flag(&mut cfg, ModuleKey::Uncensor).expect("uncensor key must map to flag");
        *flag = true;
        assert!(cfg.prefer_original_tracks);
        assert!(is_mod_on(&cfg, ModuleKey::Uncensor));
    }

    #[test]
    fn expand_tilde_handles_bare_posix_and_windows_separators() {
        let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) else {
            return;
        };
        let home_path = std::path::PathBuf::from(home);
        assert_eq!(expand_tilde("~"), home_path);
        assert_eq!(expand_tilde("  ~  "), home_path);
        assert_eq!(expand_tilde("~/backup.json"), home_path.join("backup.json"));
        assert_eq!(expand_tilde("~\\backup.json"), home_path.join("backup.json"));
        assert_eq!(
            expand_tilde("/abs/path/backup.json"),
            std::path::PathBuf::from("/abs/path/backup.json")
        );
    }

    #[test]
    fn secret_masking_never_exposes_plaintext_when_focused() {
        let token = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.secret-tail";
        let focused_masked = super::super::mask_secret_value(token, false);
        assert!(!focused_masked.contains("eyJ"));
        assert!(!focused_masked.contains("tail"));
        assert!(focused_masked.chars().all(|c| c == '•'));

        let unfocused_masked = super::super::mask_secret_value(token, true);
        assert!(!unfocused_masked.contains("eyJ"));
        assert!(unfocused_masked.ends_with("tail"));

        let short_secret = "1234567890";
        assert_eq!(
            super::super::mask_secret_value(short_secret, true),
            "••••••••••"
        );
    }

    #[test]
    fn backup_import_reloads_uncensor_only_when_enabled_with_manifests() {
        let mut cfg = ModulesConfig {
            uncensor_manifest_urls: vec!["https://example.com/manifest.json".into()],
            prefer_original_tracks: false,
            ..Default::default()
        };
        assert!(
            !should_reload_uncensor_on_backup(&cfg),
            "disabled uncensor in backup must not fetch remote manifests"
        );

        cfg.prefer_original_tracks = true;
        assert!(should_reload_uncensor_on_backup(&cfg));

        cfg.uncensor_manifest_urls.clear();
        cfg.uncensor_manifest_url.clear();
        assert!(!should_reload_uncensor_on_backup(&cfg));
    }
}
