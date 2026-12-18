use super::*;
use super::choices::{ChoiceEntry, ChoiceValue};
use noctune_cache::palette::{ACCENT_PRESETS, BG_PRESETS};
use noctune_cache::settings::CatCoat;
use std::sync::atomic::{AtomicUsize, Ordering};

static GROUP: AtomicUsize = AtomicUsize::new(0);
pub(super) static REDUCE_MOTION: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[derive(Script, ScriptHook, Widget)]
pub struct EqSlider {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawSeekBar,
    #[live]
    slot: usize,
    #[rust]
    area: Area,
    #[rust]
    drag: Option<(f64, f64, bool)>,
    #[rust]
    before_drag: Option<EqSettings>,
}

fn gain_at(slot: usize, progress: f32) -> f32 {
    let span = if slot == 8 { 18.0 } else { 24.0 };
    ((progress.clamp(0.0, 1.0) * span - 12.0) * 2.0).round() / 2.0
}

fn band_gain(eq: &EqSettings, slot: usize) -> f32 {
    if slot == 8 {
        eq.preamp_db
    } else {
        eq.gains_db
            .get(GROUP.load(Ordering::Relaxed) * 8 + slot)
            .copied()
            .unwrap_or_default()
    }
}

impl EqSlider {
    fn adjust(&mut self, cx: &mut Cx, x: f64, commit: bool) {
        let Some(core) = runtime::get_core() else {
            return;
        };
        let rect = self.area.rect(cx);
        let fraction = ((x - rect.pos.x - 7.0) / (rect.size.x - 14.0).max(1.0)) as f32;
        let mut eq = core.state.read().settings.eq.clone();
        let db = gain_at(self.slot, fraction);
        if !commit && band_gain(&eq, self.slot) == db {
            return;
        }
        eq.enabled = true;
        eq.preset_name = "custom".into();
        if self.slot == 8 {
            eq.preamp_db = db;
        } else {
            eq.set_gain(GROUP.load(Ordering::Relaxed) * 8 + self.slot, db);
        }
        if commit {
            core.set_eq(eq);
        } else {
            core.preview_mobile_eq(eq);
        }
        self.area.redraw(cx);
        cx.widget_action(self.uid, Contact::Tap);
    }
}

impl Widget for EqSlider {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _: &mut Scope) {
        match event.hits(cx, self.area) {
            Hit::FingerDown(fe) => self.drag = Some((fe.abs.x, fe.abs.y, false)),
            Hit::FingerMove(fe) => {
                if let Some((x, y, locked)) = self.drag {
                    let dx = (fe.abs.x - x).abs();
                    let dy = (fe.abs.y - y).abs();
                    if !locked && dy > dx && dy > 6.0 {
                        self.drag = None;
                    } else if locked || (dx > 6.0 && dx > 1.5 * dy) {
                        if !locked {
                            self.before_drag = runtime::get_core().map(|core| core.state.read().settings.eq.clone());
                        }
                        self.drag = Some((x, y, true));
                        self.adjust(cx, fe.abs.x, false);
                    }
                }
            }
            Hit::FingerUp(fe) => {
                if let Some((_, _, locked)) = self.drag.take() {
                    let original = self.before_drag.take();
                    if fe.cancelled || fe.is_sweep {
                        if let (Some(eq), Some(core)) = (original, runtime::get_core()) {
                            core.preview_mobile_eq(eq);
                            self.area.redraw(cx);
                            cx.widget_action(self.uid, Contact::Tap);
                        }
                    } else if locked || (fe.is_over && fe.was_tap()) {
                        self.adjust(cx, fe.abs.x, true);
                    }
                }
            }
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _: &mut Scope, walk: Walk) -> DrawStep {
        let db = runtime::get_core()
            .map(|core| band_gain(&core.state.read().settings.eq, self.slot))
            .unwrap_or_default();
        self.draw_bg.accent = srgb(ACCENT.load(Ordering::Relaxed));
        self.draw_bg.progress = (db + 12.0) / if self.slot == 8 { 18.0 } else { 24.0 };
        self.draw_bg.dragging = if self.drag.is_some() { 1.0 } else { 0.0 };
        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        self.draw_bg.draw_abs(cx, rect);
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

const COATS: [(CatCoat, &str); 5] = [
    (CatCoat::Ginger, "Рыжий"), (CatCoat::Grey, "Серый"), (CatCoat::White, "Белый"),
    (CatCoat::Black, "Чёрный"), (CatCoat::Random, "Случайный"),
];
const QUALITIES: [(AudioQuality, &str); 3] = [
    (AudioQuality::Lossless, "FLAC"), (AudioQuality::High, "320 кбит/с"),
    (AudioQuality::Standard, "192 кбит/с"),
];

const BANDS: [&[LiveId]; 9] = [
    ids!(band_0),
    ids!(band_1),
    ids!(band_2),
    ids!(band_3),
    ids!(band_4),
    ids!(band_5),
    ids!(band_6),
    ids!(band_7),
    ids!(band_pre),
];
const RANGES: [&[LiveId]; 4] = [
    ids!(range_eq_0),
    ids!(range_eq_1),
    ids!(range_eq_2),
    ids!(range_eq_3),
];

pub(super) struct StorageReport {
    sizes: (u64, u64),
    cleared: bool,
    trimmed: bool,
    failed: bool,
}

impl App {
    pub(super) fn refresh_storage(&mut self, clear: bool) {
        let Some(core) = runtime::get_core() else {
            return;
        };
        self.covers_since_trim = 0;
        let (send, receive) = std::sync::mpsc::channel();
        self.storage = Some(receive);
        runtime::tokio_rt().spawn_blocking(move || {
            let budget = core
                .state
                .read()
                .settings
                .max_cache_mb
                .saturating_mul(1 << 20);
            let result = core.trim_mobile_artwork(if clear { 0 } else { budget });
            let sizes = core.cache().cache_usage_bytes();
            // The UI can replace the result channel after another change to the limit.
            let _ = send.send(StorageReport {
                sizes,
                cleared: clear,
                trimmed: matches!(result, Ok(true)),
                failed: result.is_err() || (clear && sizes.0 != 0),
            });
        });
    }

    pub(super) fn update_storage(&mut self, cx: &mut Cx) {
        if let Some(StorageReport {
            sizes: (covers, offline),
            cleared,
            trimmed,
            failed,
        }) = self.storage.as_ref().and_then(|r| r.try_recv().ok())
        {
            self.storage = None;
            if trimmed {
                {
                    let mut lists = LISTS.write();
                    lists.cover_paths.clear();
                    lists.cover_requests.clear();
                }
                self.last_cover_path = None;
            }
            if failed {
                self.show_toast(cx, "Не все обложки удалось очистить");
            } else if cleared {
                self.show_toast(cx, "Обложки удалены");
            }
            for (id, bytes) in [
                (ids!(pref_clear.value), covers),
                (ids!(pref_offline.value), offline),
            ] {
                self.ui
                    .label(cx, id)
                    .set_text(cx, &format!("{:.1} МБ", bytes as f64 / 1048576.0));
            }
        }
    }

    pub(super) fn show_switch(&self, cx: &mut Cx, id: &[LiveId], enabled: bool) {
        let control = self.ui.widget(cx, id);
        control.view(cx, ids!(switch_off)).set_visible(cx, !enabled);
        control.view(cx, ids!(switch_on)).set_visible(cx, enabled);
    }

    pub(super) fn color_picker(&mut self, cx: &mut Cx, current: &str) {
        self.open_choices(cx, "Цвет акцента", "", ACCENT_PRESETS.iter().map(|p|
            ChoiceEntry::new(ChoiceValue::Accent(p.id), p.label, p.id == current)
        ).collect());
    }

    pub(super) fn quality_picker(&mut self, cx: &mut Cx, current: AudioQuality) {
        self.open_choices(cx, "Качество звука", "Применится при следующей загрузке трека.",
            QUALITIES.into_iter().map(|(q, label)| ChoiceEntry::new(ChoiceValue::Quality(q),
                if q == AudioQuality::Lossless { "FLAC без потерь" } else { label }, q == current)).collect());
    }

    pub(super) fn sync_preferences(&self, cx: &mut Cx, s: &noctune_cache::AppSettings) {
        REDUCE_MOTION.store(s.mobile_reduce_motion, Ordering::Relaxed);
        let accent = ACCENT_PRESETS
            .iter()
            .find(|p| p.id == s.theme_accent)
            .unwrap_or(&ACCENT_PRESETS[0]);
        let bg = BG_PRESETS
            .iter()
            .find(|p| p.id == s.theme_bg)
            .unwrap_or(&BG_PRESETS[0]);
        for (id, enabled) in [
            (ids!(pref_snow), s.snow_effect), (ids!(pref_lights), s.holiday_lights),
            (ids!(pref_cat), s.holiday_cat_repairs), (ids!(pref_motion), s.mobile_reduce_motion),
            (ids!(pref_follow), s.mobile_follow_lyrics), (ids!(pref_eq), s.eq.enabled),
            (ids!(pref_stats), s.modules.listening_stats), (ids!(pref_ynison), s.ynison_enabled),
            (ids!(btn_norm_toggle), s.normalization), (ids!(pref_measure), self.metrics.enabled),
        ] { self.show_switch(cx, id, enabled); }
        self.ui.label(cx, ids!(motion_hint)).set_visible(cx, s.mobile_reduce_motion);
        for (id, value) in [
            (ids!(pref_accent.value), accent.label), (ids!(pref_bg.value), bg.label),
            (ids!(pref_coat.value), COATS.iter().find(|c| c.0 == s.holiday_cat_coat).unwrap().1),
            (ids!(pref_quality.value), QUALITIES.iter().find(|q| q.0 == s.quality).unwrap().1),
            (ids!(pref_preset.value), eq_preset_ru(&s.eq.preset_name)),
            (ids!(open_eq.value), if s.eq.enabled { eq_preset_ru(&s.eq.preset_name) } else { "Выкл" }),
        ] { self.ui.label(cx, id).set_text(cx, value); }
        self.ui
            .label(cx, ids!(pref_accent.value))
            .set_text_color(cx, srgb(accent.primary_hex));
        self.ui
            .label(cx, ids!(pref_offset.value))
            .set_text(cx, &format!("{} мс", s.mobile_lyrics_offset_ms));
        self.ui
            .label(cx, ids!(pref_fade.value))
            .set_text(cx, &format!("{} с", s.crossfade_secs));
        self.ui
            .label(cx, ids!(pref_budget.value))
            .set_text(cx, &format!("{} МБ", s.max_cache_mb));
        self.sync_bands(cx, &s.eq);
    }

    fn sync_bands(&self, cx: &mut Cx, eq: &EqSettings) {
        self.ui.widget(cx, ids!(eq_plot)).redraw(cx);
        let group = GROUP.load(Ordering::Relaxed);
        for (i, id) in RANGES.iter().enumerate() {
            set_seg_active(&self.ui, cx, id, group == i);
        }
        for (slot, id) in BANDS.iter().enumerate() {
            let row = self.ui.widget(cx, id);
            if slot < 8 {
                row.label(cx, ids!(freq))
                    .set_text(cx, &{
                        let label = noctune_audio::dsp::EQ_BAND_LABELS[group * 8 + slot].replace('.', ",");
                        match label.strip_suffix('k') {
                            Some(khz) => format!("{khz} кГц"),
                            None => format!("{label} Гц"),
                        }
                    });
            }
            row.label(cx, ids!(db))
                .set_text(cx, &format!("{:+.1} дБ", band_gain(eq, slot)).replace('.', ","));
            row.redraw(cx);
        }
    }

    pub(super) fn apply_choice(&mut self, cx: &mut Cx, value: ChoiceValue) {
        let Some(core) = runtime::get_core() else { return };
        match value {
            ChoiceValue::SleepMenu => {
                let st = core.state.read();
                let mut options = vec![ChoiceEntry::new(ChoiceValue::SleepAfterTrack, "После этого трека", st.sleep_after_current)];
                options.extend([15, 30, 45, 60].map(|m| ChoiceEntry::new(
                    ChoiceValue::SleepMinutes(Some(m)), format!("Через {m} мин"), false)));
                if st.sleep_after_current || st.sleep_timer_end_ts.is_some() {
                    options.push(ChoiceEntry::new(ChoiceValue::SleepMinutes(None), "Выключить таймер", false));
                }
                drop(st);
                self.open_choices(cx, "Таймер сна", "Когда поставить музыку на паузу?", options);
                return;
            }
            ChoiceValue::SleepAfterTrack => {
                core.mutate_settings(|s| s.modules.sleep_timer = true);
                core.set_sleep_after_current(true);
                self.show_toast(cx, "Пауза после трека");
            }
            ChoiceValue::SleepMinutes(minutes) => {
                if minutes.is_some() { core.mutate_settings(|s| s.modules.sleep_timer = true); }
                core.set_sleep_timer_mins(minutes);
                if let Some(m) = minutes { self.show_toast(cx, &format!("Пауза через {m} мин")); }
                else { self.show_toast(cx, "Таймер выключен"); }
            }
            ChoiceValue::Quality(q) => core.set_quality(q),
            ChoiceValue::Preset(name) => core.set_eq(eq_preset(name)),
            ChoiceValue::Coat(coat) => core.mutate_settings(|s| s.holiday_cat_coat = coat),
            ChoiceValue::ResetEq => core.set_eq(EqSettings::flat()),
            ChoiceValue::ResetColors => {
                let defaults = noctune_cache::AppSettings::default();
                core.set_theme(defaults.theme_accent, defaults.theme_bg);
            }
            ChoiceValue::Logout => {
                self.clear_search(cx);
                *LISTS.write() = MobileListsState::default();
                self.karaoke = karaoke::Karaoke::default();
                self.last_cover_path = None;
                self.lib_positions = Default::default();
                core.logout();
                self.ui.view(cx, ids!(auth_overlay)).set_visible(cx, true);
            }
            ChoiceValue::Room(url) => {
                let found = core.state.read().multivibe_rooms.iter().position(|r| r.invite_url() == url);
                if let Some(i) = found { self.studio.room = i; } else { self.show_toast(cx, "Комната больше недоступна"); }
                self.sync_studio(cx);
            }
            ChoiceValue::Wave(id) => {
                let found = {
                    let st = core.state.read();
                    st.settings.wave_presets.iter().chain(st.settings.recent_waves.iter()).position(|p| p.id == id)
                };
                if let Some(i) = found { self.studio.preset = i; } else { self.show_toast(cx, "Волна больше недоступна"); }
                self.sync_studio(cx);
            }
            ChoiceValue::Library(mode) => return self.play_library(cx, mode),
            ChoiceValue::MixNow => return self.mix_next_track(cx),
            ChoiceValue::TrackWave => {
                if core.state.read().jam.role == JamRole::Guest { return; }
                self.show_toast(cx, "Запускаем волну по треку…");
                runtime::spawn(async move { core.continue_wave_from_current_track().await; });
                self.slide_player(cx, false);
                return;
            }
            ChoiceValue::Accent(id) => {
                let bg = core.state.read().settings.theme_bg.clone();
                core.set_theme(id.into(), bg);
            }
            ChoiceValue::Background(id) => {
                let accent = core.state.read().settings.theme_accent.clone();
                core.set_theme(accent, id.into());
            }
            ChoiceValue::Fade(seconds) => core.set_crossfade(f32::from(seconds)),
            ChoiceValue::LyricsOffset(ms) => core.mutate_settings(|s| s.mobile_lyrics_offset_ms = ms),
            ChoiceValue::CoverLimit(mb) => {
                core.mutate_settings(|s| s.max_cache_mb = mb);
                self.refresh_storage(false);
            }
            ChoiceValue::ClearCovers => self.refresh_storage(true),
            ChoiceValue::Queue(choice) => {
                self.apply_queue_choice(cx, choice);
                return;
            }
            ChoiceValue::DjTransition(style) => self.apply_dj_update(|c| c.style = style),
            ChoiceValue::DjMode(mode) => self.apply_dj_update(|c| c.set_mode = mode),
            ChoiceValue::DjDuration(seconds) => {
                self.apply_dj_update(|c| c.transition_secs = f32::from(seconds));
            }
            ChoiceValue::MovePlaylist(key, destination) => {
                let mut moved = false;
                core.mutate_settings(|s| match destination.as_deref() {
                    Some(id) if s.folders.iter().any(|folder| folder.id == id) => {
                        s.move_item_to_folder(&key, id);
                        moved = true;
                    }
                    None => {
                        s.remove_item_from_folders(&key);
                        moved = true;
                    }
                    Some(_) => {}
                });
                if !moved {
                    self.show_toast(cx, "Этой папки уже нет");
                    return;
                }
                self.rebuild_lists();
                self.show_toast(cx, "Плейлист перемещён");
            }
            ChoiceValue::NewPlaylistFolder(key) => {
                self.moving_playlist = Some(key);
                self.ui.text_input(cx, ids!(folder_name)).set_text(cx, "");
                self.sync_ui(cx);
            }
        }
        self.sync_ui(cx);
    }

    pub(super) fn preference_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let Some(core) = runtime::get_core() else {
            return false;
        };
        macro_rules! tap {
            ($id:ident) => {
                tapped(self.ui.widget(cx, ids!($id)), actions, cx)
            };
        }
        if tap!(np_eq) || tap!(open_eq) {
            self.eq_from_player = self.now_playing_open;
            self.eq_origin = self.tab;
            self.now_playing_open = false;
            self.ui
                .view(cx, ids!(now_playing_overlay))
                .set_visible(cx, false);
            self.ui.view(cx, ids!(shell_view)).set_visible(cx, true);
            self.set_tab(cx, MobileTab::Equalizer);
            return true;
        }
        if self.tab == Some(MobileTab::Equalizer) {
            if tap!(btn_eq_back) {
                self.go_back(cx);
                return true;
            }
            for (i, id) in RANGES.iter().enumerate() {
                if tapped(self.ui.widget(cx, id), actions, cx) {
                    GROUP.store(i, Ordering::Relaxed);
                    self.sync_bands(cx, &core.state.read().settings.eq);
                    return true;
                }
            }
            for (slot, id) in BANDS.into_iter().enumerate() {
                let row = self.ui.widget(cx, id);
                let less = tapped(row.widget(cx, ids!(less)), actions, cx);
                if less || tapped(row.widget(cx, ids!(more)), actions, cx) {
                    let mut eq = core.state.read().settings.eq.clone();
                    let db = band_gain(&eq, slot) + if less { -0.5 } else { 0.5 };
                    if slot == 8 {
                        eq.preamp_db = db.clamp(-12.0, 6.0);
                    } else {
                        eq.set_gain(GROUP.load(Ordering::Relaxed) * 8 + slot, db);
                    }
                    eq.enabled = true;
                    eq.preset_name = "custom".into();
                    core.set_eq(eq);
                    self.sync_ui(cx);
                    return true;
                }
                if contact(self.ui.widget(cx, id).widget(cx, ids!(slider)), actions) == Contact::Tap
                {
                    let st = core.state.read();
                    self.sync_bands(cx, &st.settings.eq);
                    self.show_switch(cx, ids!(pref_eq), st.settings.eq.enabled);
                    self.ui.label(cx, ids!(pref_preset.value)).set_text(cx, eq_preset_ru(&st.settings.eq.preset_name));
                    return true;
                }
            }
            if tap!(pref_eq) {
                let mut eq = core.state.read().settings.eq.clone();
                eq.enabled = !eq.enabled;
                core.set_eq(eq);
            } else if tap!(btn_eq_reset) {
                self.open_choices(cx, "Сбросить эквалайзер?", "Настройки всех 32 полос будут заменены.",
                    vec![ChoiceEntry::new(ChoiceValue::ResetEq, "Сбросить", false)]);
                return true;
            } else if tap!(pref_preset) {
                let name = core.state.read().settings.eq.preset_name.clone();
                self.open_choices(cx, "Пресет эквалайзера", "", ["flat","bass","club","vocal","rock","night"]
                    .into_iter().map(|id| ChoiceEntry::new(ChoiceValue::Preset(id), eq_preset_ru(id), name == id || (id == "flat" && name == "Плоский"))).collect());
                return true;
            } else {
                return false;
            }
        } else if self.tab == Some(MobileTab::Settings) {
            if tap!(pref_quality) {
                self.quality_picker(cx, core.state.read().settings.quality);
                return true;
            } else if tap!(pref_accent) {
                self.color_picker(cx, &core.state.read().settings.theme_accent);
                return true;
            } else if tap!(pref_bg) {
                let current = core.state.read().settings.theme_bg.clone();
                self.open_choices(cx, "Фон приложения", "", BG_PRESETS.iter().map(|p|
                    ChoiceEntry::new(ChoiceValue::Background(p.id), p.label, p.id == current)
                ).collect());
                return true;
            } else if tap!(pref_reset_colors) {
                self.open_choices(cx, "Вернуть цвета?", "Фон и акцент вернутся к исходным значениям.",
                    vec![ChoiceEntry::new(ChoiceValue::ResetColors, "Сбросить цвета", false)]);
                return true;
            } else if tap!(pref_notifications) {
                #[cfg(target_os = "android")]
                {
                    use crate::android_auto::{Destination, open_activity};
                    if open_activity(Destination::Notifications).is_err() {
                        self.show_toast(cx, "Откройте настройки Android → Noctune → Уведомления");
                    }
                }
                #[cfg(not(target_os = "android"))]
                self.show_toast(cx, "Доступно на Android");
            } else if tap!(pref_snow) {
                core.mutate_settings(|s| s.snow_effect = !s.snow_effect);
            } else if tap!(pref_cat) {
                core.mutate_settings(|s| s.holiday_cat_repairs = !s.holiday_cat_repairs);
            } else if tap!(pref_coat) {
                let current = core.state.read().settings.holiday_cat_coat;
                self.open_choices(cx, "Окрас кота", "", COATS.into_iter().map(|(coat, label)|
                    ChoiceEntry::new(ChoiceValue::Coat(coat), label, coat == current)).collect());
                return true;
            } else if tap!(pref_lights) {
                core.mutate_settings(|s| s.holiday_lights = !s.holiday_lights);
            } else if tap!(pref_motion) {
                core.mutate_settings(|s| s.mobile_reduce_motion = !s.mobile_reduce_motion);
            } else if tap!(pref_follow) {
                core.mutate_settings(|s| s.mobile_follow_lyrics = !s.mobile_follow_lyrics);
            } else if tap!(pref_offset) {
                let current = core.state.read().settings.mobile_lyrics_offset_ms;
                self.open_choices(cx, "Сдвиг текста", "Минус — текст раньше, плюс — позже.",
                    [-250, -100, 0, 100, 180, 250, 350].into_iter().map(|ms|
                        ChoiceEntry::new(ChoiceValue::LyricsOffset(ms),
                            if ms == 0 { "Без сдвига".into() } else { format!("{ms:+} мс") },
                            ms == current)
                    ).collect());
                return true;
            } else if tap!(pref_fade) {
                let current = core.state.read().settings.crossfade_secs;
                self.open_choices(cx, "Плавный переход", "Сколько секунд накладывать треки друг на друга.",
                    (0..=10).map(|seconds| ChoiceEntry::new(ChoiceValue::Fade(seconds),
                        if seconds == 0 { "Выключен".into() } else { format!("{seconds} с") },
                        f32::from(seconds) == current
                    )).collect());
                return true;
            } else if tap!(pref_ynison) {
                let old = core.state.read().settings.ynison_enabled;
                core.set_ynison_enabled(!old);
                if old {
                    core.state.write().ynison = None;
                } else {
                    runtime::spawn(async move {
                        core.refresh_ynison(false).await;
                    });
                }
            } else if tap!(pref_stats) {
                core.mutate_modules(|m| m.listening_stats = !m.listening_stats);
            } else if tap!(pref_budget) {
                let current = core.state.read().settings.max_cache_mb;
                self.open_choices(cx, "Лимит обложек", "Скачанные треки не входят в этот лимит.",
                    [128, 256, 512, 1024, 2048].into_iter().map(|mb| ChoiceEntry::new(
                        ChoiceValue::CoverLimit(mb), format!("{mb} МБ"), mb == current
                    )).collect());
                return true;
            } else if tap!(pref_clear) {
                self.open_choices(cx, "Очистить обложки?", "Скачанные треки останутся на устройстве.",
                    vec![ChoiceEntry::new(ChoiceValue::ClearCovers, "Очистить обложки", false)]);
                return true;
            } else if tap!(pref_offline) {
                LISTS.write().opened_playlist = None;
                self.lib_sub = Some(LibrarySubTab::Offline);
                self.set_tab(cx, MobileTab::Library);
            } else {
                return false;
            }
        } else {
            return false;
        }
        self.sync_ui(cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fader_endpoints_and_steps() {
        assert_eq!(gain_at(0, -0.5), -12.0);
        assert_eq!(gain_at(7, 0.5), 0.0);
        assert_eq!(gain_at(3, 1.5), 12.0);
        assert_eq!(gain_at(8, 1.0), 6.0);
        assert_eq!(gain_at(8, 0.0), -12.0);
    }
}
