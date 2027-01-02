use super::liquid_glass_views::lg_secondary_ink;
use super::types::*;
use super::NoctuneApp;
use crate::icons::{icon, Icon};
use crate::theme::{self};
use crate::widgets::compact_toggle;
use gpui::{
    canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px, rgba, size,
    Bounds, Context, FontWeight, Hsla, MouseButton, PathBuilder, SharedString,
};
use noctune_api::RotorStationItem;

fn parse_hex_color(hex: &str) -> Option<Hsla> {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() != 6 {
        return None;
    }
    u32::from_str_radix(clean, 16).ok().map(|v| gpui::rgb(v).into())
}

/// Compute `(cols, card_outer_w_scaled, cover_unscaled_for_cover_img)` so `cover_img` (which
/// scales its size by `ui_scale`) fits INSIDE `card_outer_w` with zero overflow at every scale.
/// Note: GPUI scales rem-based Tailwind utilities (`px_7`, `p_2p5`, `gap_3p5`) by `ui_scale`,
/// while `border_1()` stays fixed at `1px` per side.
fn yt_wave_card_layout(center_w: f32, ui_scale: f32) -> (usize, f32, f32) {
    let scale = if ui_scale.is_finite() {
        ui_scale.clamp(0.75, 1.50)
    } else {
        1.0
    };
    let cw = if center_w.is_finite() {
        center_w.max(0.0)
    } else {
        960.0
    };
    let avail_w = (cw - 56.0 * scale).max(0.0); // px_7 = 28 * scale per side
    let gap = 14.0 * scale; // gap_3p5 = 14 * scale
    let card_chrome = 20.0 * scale + 2.0; // p_2p5 (10 * scale × 2) + border_1 (1px × 2)
    let min_card_w = 148.0 * scale + card_chrome;
    let cols = (((avail_w + gap) / (min_card_w + gap)).floor() as usize).clamp(1, 6);
    let slot_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32)
        .floor()
        .max(0.0);
    let max_card_w = (212.0 * scale + card_chrome).floor();
    let card_outer_w = slot_w
        .min(max_card_w)
        .max((card_chrome + 80.0 * scale).min(avail_w));
    // Keep 1px subpixel safety margin so rem-rounded padding never clips the square cover.
    let cover_scaled = (card_outer_w - card_chrome - 1.0).max(0.0);
    let cover_unscaled = (cover_scaled / scale).floor().max(0.0);
    (cols, card_outer_w, cover_unscaled)
}

/// Compute `(cols, tile_outer_w_scaled)` for YouTube Music Moods & Genres tiles so rows fit
/// cleanly without overflow at any `ui_scale`.
fn yt_wave_tile_layout(center_w: f32, ui_scale: f32) -> (usize, f32) {
    let scale = if ui_scale.is_finite() {
        ui_scale.clamp(0.75, 1.50)
    } else {
        1.0
    };
    let cw = if center_w.is_finite() {
        center_w.max(0.0)
    } else {
        960.0
    };
    let avail_w = (cw - 56.0 * scale).max(0.0);
    let gap = 10.0 * scale; // gap_2p5 = 10 * scale
    let min_tile_w = 185.0 * scale;
    let cols = (((avail_w + gap) / (min_tile_w + gap)).floor() as usize).clamp(1, 5);
    let tile_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32)
        .floor()
        .max(0.0);
    (cols, tile_w)
}

/// Reconstruct a 4×4 Mood × Energy cell from all `settingMoodEnergy:*` / `moodEnergy:*` seeds
/// together so 2D corner presets (e.g. `active` + `fun` -> `(4, 4)`) don't collapse to one axis.
fn mood_energy_seeds_to_grid<'a>(seeds: impl IntoIterator<Item = &'a str>) -> (u8, u8) {
    let mut has_active = false;
    let mut has_calm = false;
    let mut has_fun = false;
    let mut has_sad = false;
    for raw in seeds {
        let Some(val) = raw
            .strip_prefix("settingMoodEnergy:")
            .or_else(|| raw.strip_prefix("moodEnergy:"))
        else {
            continue;
        };
        match val {
            "active" => {
                has_active = true;
                has_calm = false;
            }
            "calm" => {
                has_calm = true;
                has_active = false;
            }
            "fun" => {
                has_fun = true;
                has_sad = false;
            }
            "sad" => {
                has_sad = true;
                has_fun = false;
            }
            _ => {}
        }
    }
    let count = usize::from(has_active)
        + usize::from(has_calm)
        + usize::from(has_fun)
        + usize::from(has_sad);
    if count == 0 {
        (2, 2)
    } else if count == 1 {
        if has_active {
            noctune_core::mood_energy_to_grid("active")
        } else if has_calm {
            noctune_core::mood_energy_to_grid("calm")
        } else if has_fun {
            noctune_core::mood_energy_to_grid("fun")
        } else {
            noctune_core::mood_energy_to_grid("sad")
        }
    } else {
        let m = if has_fun {
            4
        } else if has_sad {
            1
        } else {
            2
        };
        let e = if has_active {
            4
        } else if has_calm {
            1
        } else {
            2
        };
        (m, e)
    }
}

/// Validate a user-supplied Jam room code (mirrors `noctune_core::jam::crypto::normalize_room_code`).
fn is_valid_jam_code(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let stripped = trimmed
        .strip_prefix("noctune://")
        .or_else(|| trimmed.strip_prefix("NOCTUNE://"))
        .unwrap_or(trimmed);
    let mut clean = String::with_capacity(stripped.len());
    for ch in stripped.chars() {
        if ch.is_ascii_alphanumeric() {
            clean.push(ch.to_ascii_uppercase());
        }
    }
    let body = clean.strip_prefix("NOCT").unwrap_or(&clean);
    body.len() >= 6
}

type CachedJamQr = (String, String, Option<(usize, std::sync::Arc<Vec<bool>>)>);

thread_local! {
    static JAM_QR_CACHE: std::cell::RefCell<Option<CachedJamQr>> =
        const { std::cell::RefCell::new(None) };
}

fn cached_jam_qr_matrix(
    room_code: &str,
    room_url: &str,
) -> Option<(usize, std::sync::Arc<Vec<bool>>)> {
    JAM_QR_CACHE.with(|cell| {
        {
            let borrowed = cell.borrow();
            if let Some((ref c_code, ref c_url, ref val)) = *borrowed
                && c_code == room_code
                && c_url == room_url
            {
                return val.clone();
            }
        }
        let encoded = noctune_cache::format_jam_pairing_uri(room_code, room_url)
            .and_then(|uri| noctune_api::auth::encode_qr_matrix(&uri))
            .map(|(side, modules)| (side, std::sync::Arc::new(modules)));
        *cell.borrow_mut() = Some((room_code.to_string(), room_url.to_string(), encoded.clone()));
        encoded
    })
}

fn station_category_label(item_type: &str) -> &'static str {
    match item_type {
        "micro-genre" => "Микрожанр",
        "genre" => "Жанр",
        "mood" => "Настроение",
        "activity" => "Занятие",
        "epoch" => "Эпоха",
        "local-language" => "Язык",
        "personal" => "Личное",
        "tempo" => "Темп",
        "editorial" => "Редакция",
        "author" => "Авторское",
        t if t.starts_with("mix-by-") => "Микс",
        _ => "Станция",
    }
}

/// Choose a responsive column count for "Моя волна на двоих" cards so every card has enough
/// horizontal room for all primary + utility buttons without overflowing its border at any scale.
fn multivibe_grid_cols(center_w: f32, ui_scale: f32, room_count: usize) -> usize {
    if room_count <= 1 || !center_w.is_finite() {
        return 1;
    }
    let scale = if ui_scale.is_finite() {
        ui_scale.clamp(0.75, 1.50)
    } else {
        1.0
    };
    let avail_w = (center_w - 96.0 * scale).max(0.0);
    let gap = 10.0 * scale;
    // All card paddings, gaps, fonts, icons, and buttons scale linearly with `ui_scale`.
    // At 1.0x: "Слушать" (~89) + gap (6) + "Вместе (Jam)" (~119) + gap (6) + 3 icons (92)
    // + card padding/border (26) ≈ 338px; 360px provides safety margin across OS font metrics.
    let min_card_w = 360.0 * scale;
    let max_fit = (((avail_w + gap) / (min_card_w + gap)).floor() as usize).clamp(1, 4);
    let cols = max_fit.min(room_count);
    // For 4 rooms on desktop widths where only 3 fit per row, prefer a balanced 2×2 grid
    // over a 3+1 layout with two empty trailing slots.
    if room_count == 4 && cols == 3 {
        2
    } else {
        cols
    }
}

/// Strip redundant transport prefixes from `jam.status` when the Jam banner already displays
/// the corresponding transport badge and participant count.
pub(super) fn jam_banner_status_detail(jam: &noctune_core::JamSnapshot) -> Option<String> {
    let raw = jam.status.trim();
    if raw.is_empty() {
        return None;
    }
    match jam.transport {
        noctune_core::JamTransport::HybridP2p => {
            if let Some(rest) = raw.strip_prefix("Прямое соединение") {
                let mut rest = rest.trim();
                let mut has_count_paren = false;
                if let Some(after_open) = rest.strip_prefix('(')
                    && let Some((_, after_close)) = after_open.split_once(')')
                {
                    has_count_paren = true;
                    rest = after_close.trim();
                }
                let detail = rest.trim_start_matches(['·', '-', '—', ':']).trim();
                let partial_ratio = (has_count_paren
                    && jam.p2p_peers > 0
                    && jam.p2p_peers < jam.peer_count)
                    .then(|| format!("напрямую: {}/{}", jam.p2p_peers, jam.peer_count));
                return match (partial_ratio, (!detail.is_empty()).then_some(detail)) {
                    (Some(ratio), Some(extra)) => Some(format!("{ratio} · {extra}")),
                    (Some(ratio), None) => Some(ratio),
                    (None, Some(extra)) => Some(extra.to_string()),
                    (None, None) => None,
                };
            }
            Some(raw.to_string())
        }
        noctune_core::JamTransport::LanWs => {
            if let Some(rest) = raw.strip_prefix("Локальная сеть") {
                let detail = rest.trim().trim_start_matches(['·', '-', '—', ':']).trim();
                return if detail.is_empty() {
                    None
                } else {
                    Some(detail.to_string())
                };
            }
            Some(raw.to_string())
        }
        noctune_core::JamTransport::HybridNostr | noctune_core::JamTransport::Off => {
            Some(raw.to_string())
        }
    }
}

impl NoctuneApp {
    /// Assemble the final multi-seed vector from base anchor + selected chips.
    fn collect_constructor_seeds(&self) -> Vec<String> {
        let mut seeds = Vec::new();
        if let Some((ref base_seed, _)) = self.wave_base_seed {
            seeds.push(base_seed.clone());
        } else {
            let has_primary_seed = self.selected_wave_seeds.iter().any(|s| {
                !s.starts_with("setting")
                    && !s.starts_with("moodEnergy:")
                    && !s.starts_with("diversity:")
                    && !s.starts_with("language:")
            });
            if !has_primary_seed {
                seeds.push("user:onyourwave".to_string());
            }
        }
        let mut sorted: Vec<String> = self.selected_wave_seeds.iter().cloned().collect();
        sorted.sort();
        for s in sorted {
            if !seeds.contains(&s) {
                seeds.push(s);
            }
        }
        seeds
    }

    /// Persist deferred draft mood/energy & wave option edits when the user actually launches a mix.
    fn commit_wave_draft_settings(&mut self) {
        let m = self.ui.settings.wave_mood_level.clamp(1, 4);
        let e = self.ui.settings.wave_energy_level.clamp(1, 4);
        let ai = self.ui.settings.wave_ai_reduced;
        let inc = self.ui.settings.wave_incognito;
        let exp = self.ui.settings.wave_allow_explicit;
        let ch = self.ui.settings.wave_child_safe;
        let (opts_changed, mood_changed) = {
            let st = self.core.state.read();
            (
                st.settings.wave_ai_reduced != ai
                    || st.settings.wave_incognito != inc
                    || st.settings.wave_allow_explicit != exp
                    || st.settings.wave_child_safe != ch,
                st.settings.wave_mood_level != m || st.settings.wave_energy_level != e,
            )
        };
        if opts_changed {
            self.ui.wave_ai_reduced = ai;
            self.ui.wave_incognito = inc;
            self.ui.wave_allow_explicit = exp;
            self.ui.wave_child_safe = ch;
            self.core.set_wave_options(ai, inc, exp, ch);
        }
        if mood_changed {
            self.core.mutate_settings(move |st| {
                st.wave_mood_level = m;
                st.wave_energy_level = e;
            });
        }
    }

    // ─────────────────────────── Wave Studio (Clean Editorial Hi-Fi) ───────────────────────────

    pub(super) fn render_wave(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.is_youtube_only() {
            return self.render_youtube_wave(cx).into_any_element();
        }
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = theme::text_on_accent();
        let surface = theme::bg_card();
        let surface_2 = theme::bg_chip();
        let recessed = theme::bg_recessed();

        let wave_playing = self.ui.wave_active && self.ui.is_playing;
        let has_mix = !self.selected_wave_seeds.is_empty() || self.wave_base_seed.is_some();
        let can_save_preset =
            has_mix || (self.ui.wave_active && !self.ui.wave_generative_active);
        let can_clone_live = self.ui.wave_active
            && !self.ui.wave_generative_active
            && self.ui.wave_session_id.is_some();
        let has_cur_non_gen = self
            .ui
            .current_track
            .as_ref()
            .map(|t| !t.id.starts_with("generative:"))
            .unwrap_or(false);

        let subtitle = if self.ui.wave_generative_active {
            let name = if !self.ui.wave_title.is_empty() {
                self.ui.wave_title.clone()
            } else {
                "Нейромузыка".to_string()
            };
            format!("В эфире {name} · бесконечный процедурный поток")
        } else if let Some(ref cur) = self.ui.current_track {
            if self.ui.wave_active {
                format!("Сейчас играет «{}» — {}", cur.title, cur.artist_names())
            } else {
                format!("Играет «{}» — {}", cur.title, cur.artist_names())
            }
        } else {
            "Бесконечный поток под твой вкус".to_string()
        };

        let center_w = self.center_w();
        let wide_bento = center_w >= self.s(740.0);

        // ── 01. Full-Bleed Atmospheric Hero (ZERO box border, ZERO eyebrow clutter) ──
        let disc_phase = if wave_playing {
            self.anim_clock * 0.45
        } else {
            0.0
        };
        let hero_disc = self.render_noctune_wave_disc(accent, disc_phase);

        let primary_btn = div()
            .id("wave_big_go")
            .flex()
            .items_center()
            .gap_2()
            .px_5()
            .h(px(38.))
            .rounded(px(8.))
            .bg(accent)
            .hover(move |s| s.bg(accent_hover))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.selected_wave_seeds.is_empty() || this.wave_base_seed.is_some() {
                    this.commit_wave_draft_settings();
                    let seeds = this.collect_constructor_seeds();
                    let sub = this.describe_wave_seeds(&seeds);
                    let title = if let Some((_, ref base_name)) = this.wave_base_seed {
                        format!("{base_name} · {sub}")
                    } else {
                        format!("Волна: {sub}")
                    };
                    this.start_wave_full(seeds, title, Some(sub), None, cx);
                } else if this.ui.wave_active && this.ui.current_track.is_some() {
                    this.core.toggle_play_pause();
                    cx.notify();
                } else {
                    this.start_default_wave(cx);
                }
            }))
            .child(icon(
                if wave_playing && !has_mix {
                    Icon::Pause
                } else {
                    Icon::Play
                },
                13.0,
                ink,
            ))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink)
                    .child(if has_mix {
                        let n = self.selected_wave_seeds.len()
                            + usize::from(self.wave_base_seed.is_some());
                        format!("Запустить ({n})")
                    } else if wave_playing {
                        "Пауза".into()
                    } else {
                        "Слушать".into()
                    }),
            );

        type WaveAction = Box<dyn Fn(&mut NoctuneApp, &mut gpui::Window, &mut Context<NoctuneApp>)>;
        let quiet_action = |id: &'static str,
                            ic: Icon,
                            ic_col: Hsla,
                            label: &'static str,
                            on_click: WaveAction| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_1p5()
                .px_3p5()
                .h(px(38.))
                .rounded(px(8.))
                .bg(surface_2)
                .hover(|s| s.bg(theme::bg_chip_hover()))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    on_click(this, window, cx);
                }))
                .child(icon(ic, 13.5, ic_col))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::white())
                        .child(label),
                )
        };

        let mut hero_actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(primary_btn);

        if has_mix || (self.ui.wave_active && !self.is_default_wave_active()) {
            hero_actions = hero_actions.child(quiet_action(
                "wave_pure_default_btn",
                Icon::Play,
                accent,
                "Чистая волна",
                Box::new(|this, _, cx| {
                    this.start_default_wave(cx);
                }),
            ));
        }

        if can_save_preset {
            hero_actions = hero_actions.child(quiet_action(
                "wave_save_preset_btn",
                Icon::StarFilled,
                accent,
                "Сохранить",
                Box::new(|this, window, cx| {
                    if !this.selected_wave_seeds.is_empty() || this.wave_base_seed.is_some() {
                        let seeds = this.collect_constructor_seeds();
                        let sub = this.describe_wave_seeds(&seeds);
                        this.open_input_modal(
                            InputModal::SaveWavePreset {
                                seeds,
                                subtitle: sub.clone(),
                                cover_url: None,
                                capture_live_session: false,
                            },
                            sub,
                            window,
                            cx,
                        );
                    } else {
                        this.open_save_current_wave_modal(window, cx);
                    }
                }),
            ));
        }

        if can_clone_live {
            hero_actions = hero_actions.child(quiet_action(
                "wave_clone_live_btn",
                Icon::Repeat,
                theme::text_secondary(),
                "Клон",
                Box::new(|this, _, cx| {
                    this.active_wave_preset_id = None;
                    this.active_wave_seeds = this.ui.wave_seeds.clone();
                    let c = this.core.clone();
                    this.rt.spawn(async move {
                        c.clone_current_wave().await;
                    });
                    cx.notify();
                }),
            ));
        }

        if has_cur_non_gen {
            hero_actions = hero_actions.child(quiet_action(
                "wave_seamless_cur_btn",
                Icon::Wave,
                theme::text_secondary(),
                "С трека",
                Box::new(|this, _, cx| {
                    this.active_wave_preset_id = None;
                    this.active_wave_seeds = this
                        .ui
                        .current_track
                        .as_ref()
                        .map(|t| vec![format!("track:{}", t.id)])
                        .unwrap_or_default();
                    let c = this.core.clone();
                    this.rt.spawn(async move {
                        c.continue_wave_from_current_track().await;
                    });
                    cx.notify();
                }),
            ));
        }

        // 4 clean macOS switches + compact cross-device last wave pill
        let ai_red = self.ui.settings.wave_ai_reduced;
        let incog = self.ui.settings.wave_incognito;
        let no_explicit = !self.ui.settings.wave_allow_explicit;
        let child_safe = self.ui.settings.wave_child_safe;

        type WaveTapAction = Box<dyn Fn(&mut NoctuneApp, &mut Context<NoctuneApp>)>;
        let switch_row_item = |id: &'static str,
                               toggle_id: &'static str,
                               label: &'static str,
                               on: bool,
                               on_tap: WaveTapAction| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    on_tap(this, cx);
                }))
                .child(compact_toggle(toggle_id, on))
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if on {
                            theme::white()
                        } else {
                            theme::text_secondary()
                        })
                        .child(label),
                )
        };

        let mut controls_bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .pt_3()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_4()
                    .child(switch_row_item(
                        "wt_ai_reduced",
                        "wt_sw_ai",
                        "Без AI-треков",
                        ai_red,
                        Box::new(|this, cx| {
                            let next = !this.ui.settings.wave_ai_reduced;
                            let inc = this.ui.settings.wave_incognito;
                            let exp = this.ui.settings.wave_allow_explicit;
                            let ch = this.ui.settings.wave_child_safe;
                            this.ui.settings.wave_ai_reduced = next;
                            this.ui.wave_ai_reduced = next;
                            this.core.set_wave_options(next, inc, exp, ch);
                            this.show_toast(if next {
                                "Фильтр AI-треков включён"
                            } else {
                                "Фильтр AI-треков выключен"
                            });
                            cx.notify();
                        }),
                    ))
                    .child(switch_row_item(
                        "wt_incognito",
                        "wt_sw_incog",
                        "Инкогнито",
                        incog,
                        Box::new(|this, cx| {
                            let ai = this.ui.settings.wave_ai_reduced;
                            let next = !this.ui.settings.wave_incognito;
                            let exp = this.ui.settings.wave_allow_explicit;
                            let ch = this.ui.settings.wave_child_safe;
                            this.ui.settings.wave_incognito = next;
                            this.ui.wave_incognito = next;
                            this.core.set_wave_options(ai, next, exp, ch);
                            this.show_toast(if next {
                                "Инкогнито: прослушивания не влияют на рекомендации"
                            } else {
                                "Обычный режим рекомендаций"
                            });
                            cx.notify();
                        }),
                    ))
                    .child(switch_row_item(
                        "wt_no_explicit",
                        "wt_sw_exp",
                        "Без мата",
                        no_explicit,
                        Box::new(|this, cx| {
                            let ai = this.ui.settings.wave_ai_reduced;
                            let inc = this.ui.settings.wave_incognito;
                            let next_allow = !this.ui.settings.wave_allow_explicit;
                            let ch = this.ui.settings.wave_child_safe;
                            this.ui.settings.wave_allow_explicit = next_allow;
                            this.ui.wave_allow_explicit = next_allow;
                            this.core.set_wave_options(ai, inc, next_allow, ch);
                            cx.notify();
                        }),
                    ))
                    .child(switch_row_item(
                        "wt_child",
                        "wt_sw_child",
                        "Детский",
                        child_safe,
                        Box::new(|this, cx| {
                            let ai = this.ui.settings.wave_ai_reduced;
                            let inc = this.ui.settings.wave_incognito;
                            let exp = this.ui.settings.wave_allow_explicit;
                            let next = !this.ui.settings.wave_child_safe;
                            this.ui.settings.wave_child_safe = next;
                            this.ui.wave_child_safe = next;
                            this.core.set_wave_options(ai, inc, exp, next);
                            cx.notify();
                        }),
                    )),
            )
            .when(
                self.provider_mode().is_hybrid() && self.ui.settings.yt_music.enabled,
                |bar| {
                let yt_pct = self.ui.settings.yt_music.super_wave_yt_percent.min(100);
                let mut mix_row = div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .px_2p5()
                    .py_1()
                    .rounded_full()
                    .bg(rgba(0xffffff0a))
                    .border_1()
                    .border_color(theme::hairline())
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .child("Super-Wave YT:"),
                    );
                for pct in [0u8, 25, 50, 100] {
                    let selected = yt_pct == pct;
                    mix_row = mix_row.child(
                        div()
                            .id(SharedString::from(format!("wave_yt_pct_{pct}")))
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .cursor_pointer()
                            .text_size(self.spx(11.0))
                            .font_weight(if selected {
                                FontWeight::BOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .bg(if selected {
                                if pct == 0 {
                                    theme::accent_gold()
                                } else {
                                    theme::danger_red()
                                }
                            } else {
                                rgba(0x00000000).into()
                            })
                            .text_color(if selected {
                                if pct == 0 {
                                    theme::text_on_accent()
                                } else {
                                    theme::white()
                                }
                            } else {
                                theme::text_muted()
                            })
                            .hover(|s| s.text_color(theme::white()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ui.settings.yt_music.super_wave_yt_percent = pct;
                                this.core.set_yt_super_wave_percent(pct);
                                cx.notify();
                            }))
                            .child(format!("{pct}%")),
                    );
                }
                mix_row = mix_row.child(
                    div()
                        .id("wave_yt_settings_link")
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .cursor_pointer()
                        .text_size(self.spx(11.0))
                        .text_color(theme::text_secondary())
                        .hover(|s| s.bg(theme::bg_chip_hover()).text_color(theme::white()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.navigate(Page::Settings, cx);
                        }))
                        .child("Настройки ›"),
                );
                bar.child(mix_row)
            });

        if let Some(ref lw) = self.rotor_last_wave {
            let lw_seeds = lw.seeds.clone();
            let lw_name = if lw.name.is_empty() {
                self.describe_wave_seeds(&lw.seeds)
            } else {
                lw.name.clone()
            };
            let lw_desc = lw
                .description
                .clone()
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| self.describe_wave_seeds(&lw.seeds));
            let lw_name_click = lw_name.clone();
            let lw_desc_click = lw_desc.clone();

            controls_bar = controls_bar.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .rounded(px(8.))
                    .bg(rgba(0xffffff0a))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child("С другого устройства:"),
                    )
                    .child(
                        div()
                            .max_w(px(190.))
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::white())
                            .child(lw_name),
                    )
                    .child(
                        div()
                            .id("wave_last_resume")
                            .size(px(22.))
                            .rounded(px(6.))
                            .bg(rgba(0xffffff16))
                            .hover(|s| s.bg(rgba(0xffffff28)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.start_wave_full(
                                    lw_seeds.clone(),
                                    lw_name_click.clone(),
                                    Some(lw_desc_click.clone()),
                                    None,
                                    cx,
                                );
                            }))
                            .child(icon(Icon::Play, 9.5, theme::white())),
                    )
                    .child(
                        div()
                            .id("wave_last_reset")
                            .p_1()
                            .rounded(px(5.))
                            .hover(|s| s.bg(rgba(0xffffff18)))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.reset_last_wave().await });
                                cx.notify();
                            }))
                            .child(icon(Icon::Close, 10.0, theme::text_muted())),
                    ),
            );
        }

        let is_lg = self.is_liquid_glass();
        let hero_zone_inner = div()
            .w_full()
            .px_7()
            .when(!is_lg, |d| {
                d.pt_6().bg(linear_gradient(
                    180.0,
                    linear_color_stop(theme::with_alpha(accent, 0.14), 0.0),
                    linear_color_stop(rgba(0x00000000), 1.0),
                ))
            })
            .pb_5()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(hero_disc)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_2p5()
                                            .child(
                                                div()
                                                    .text_3xl()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme::white())
                                                    .child(self.wave_label()),
                                            )
                                            .when(
                                                self.provider_mode().is_hybrid()
                                                    && self.ui.settings.yt_music.enabled
                                                    && self.ui.settings.yt_music.super_wave_yt_percent > 0,
                                                |d| {
                                                    d.child(self.render_source_pill(
                                                        format!(
                                                            "Super-Wave: {}% YT",
                                                            self.ui.settings.yt_music.super_wave_yt_percent
                                                        ),
                                                        true,
                                                        false,
                                                    ))
                                                },
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(if is_lg {
                                                lg_secondary_ink()
                                            } else {
                                                theme::text_secondary()
                                            })
                                            .child(subtitle),
                                    ),
                            ),
                    )
                    .child(hero_actions),
            )
            .child(div().w_full().h(px(1.)).bg(rgba(0xffffff0d)))
            .child(controls_bar);

        let hero_zone = if is_lg {
            self.lg_hero_band(accent, hero_zone_inner)
        } else {
            hero_zone_inner
        };

        // ── 02. Studio Bento Grid (Left: Vibe Mixer | Right: Tactile XY Energy Map) ──
        let mixer_card = self.render_wave_mixer_card(cx);
        let xy_card = self.render_wave_xy_card(accent, surface, recessed, cx);

        let bento_row = if wide_bento {
            let xy_w = (center_w * 0.38).clamp(self.s(280.0), self.s(340.0));
            div()
                .flex()
                .items_stretch()
                .gap_4()
                .child(div().flex_1().min_w_0().child(mixer_card))
                .child(div().w(px(xy_w)).flex_shrink_0().child(xy_card))
        } else {
            div()
                .flex()
                .flex_col()
                .gap_4()
                .child(mixer_card)
                .child(xy_card)
        };

        // ── 02b. Official "My Wave for Two" (Multivibe /wave/rooms) — Yandex-only ──
        let multivibe_block =
            self.render_wave_multivibe_block(center_w, accent, surface, surface_2, cx);

        // ── 03. Unified Presets & Recents Strip (2px Underline Tabs) ──
        let presets_block = self.render_wave_presets_block(accent, surface, surface_2, cx);

        // ── 04. Stations (700) & Generative Neuromusic Explorer ──
        let catalog_block = self.render_wave_catalog_block(center_w, cx);

        div()
            .flex()
            .flex_col()
            .w_full()
            .pb_8()
            .child(hero_zone)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_5()
                    .px_7()
                    .pt_1()
                    .child(bento_row)
                    .child(multivibe_block)
                    .child(presets_block)
                    .child(catalog_block),
            )
            .into_any_element()
    }

    // ─────────────────────────── Native YouTube Music Wave / Radio Hub ───────────────────────────

    fn render_youtube_wave(&self, cx: &mut Context<Self>) -> gpui::Div {
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = theme::text_on_accent();
        let surface = theme::bg_card();
        let surface_2 = theme::bg_chip();
        let yt_red: Hsla = gpui::rgb(0xFF3B30).into();
        let center_w = self.center_w();

        let wave_playing = self.ui.wave_active && self.ui.is_playing;
        let has_cur_track = self.ui.current_track.is_some();
        let no_explicit = !self.ui.settings.wave_allow_explicit;

        let title_str = if self.ui.wave_active && !self.ui.wave_title.trim().is_empty() {
            self.ui.wave_title.clone()
        } else {
            "YouTube-волна".to_string()
        };
        let subtitle = if let Some(ref cur) = self.ui.current_track {
            if self.ui.wave_active {
                format!("Сейчас в эфире «{}» — {}", cur.title, cur.artist_names())
            } else {
                format!("Играет «{}» — {}", cur.title, cur.artist_names())
            }
        } else {
            "Бесконечное радио YouTube Music по вашим лайкам, миксам и настроениям".to_string()
        };

        let disc_phase = if wave_playing {
            self.anim_clock * 0.45
        } else {
            0.0
        };
        let hero_disc = self.render_noctune_wave_disc(yt_red, disc_phase);

        let primary_btn = div()
            .id("yt_wave_big_go")
            .flex()
            .items_center()
            .gap_2()
            .px_5()
            .h(self.spx(38.))
            .rounded(px(8.))
            .bg(accent)
            .hover(move |s| s.bg(accent_hover))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                if this.ui.wave_active && this.ui.current_track.is_some() {
                    this.core.toggle_play_pause();
                    cx.notify();
                } else {
                    this.start_default_wave(cx);
                }
            }))
            .child(icon(
                if wave_playing {
                    Icon::Pause
                } else {
                    Icon::Play
                },
                13.0,
                ink,
            ))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink)
                    .child(if wave_playing {
                        "Пауза"
                    } else if self.ui.wave_active {
                        "Продолжить"
                    } else {
                        "Запустить радио"
                    }),
            );

        let mut hero_actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(primary_btn);

        if self.ui.wave_active {
            hero_actions = hero_actions.child(
                div()
                    .id("yt_wave_refresh_stream")
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .px_3p5()
                    .h(self.spx(38.))
                    .rounded(px(8.))
                    .bg(surface_2)
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.selected_wave_seeds.clear();
                        this.wave_base_seed = None;
                        this.start_wave_full(
                            vec!["user:onyourwave".into()],
                            "YouTube-волна".into(),
                            Some("Новый поток".into()),
                            None,
                            cx,
                        );
                    }))
                    .child(icon(Icon::Repeat, 13.5, theme::text_secondary()))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child("Новый поток"),
                    ),
            );
        }

        if has_cur_track {
            hero_actions = hero_actions.child(
                div()
                    .id("yt_wave_from_current")
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .px_3p5()
                    .h(self.spx(38.))
                    .rounded(px(8.))
                    .bg(surface_2)
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_wave_preset_id = None;
                        this.active_wave_seeds = this
                            .ui
                            .current_track
                            .as_ref()
                            .map(|t| vec![format!("track:{}", t.id)])
                            .unwrap_or_default();
                        let c = this.core.clone();
                        this.rt.spawn(async move {
                            c.continue_wave_from_current_track().await;
                        });
                        cx.notify();
                    }))
                    .child(icon(Icon::Wave, 13.5, yt_red))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child("Радио по треку"),
                    ),
            );
        }

        let explicit_toggle = div()
            .id("yt_wt_no_explicit")
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                let ai = this.ui.settings.wave_ai_reduced;
                let inc = this.ui.settings.wave_incognito;
                let next_allow = !this.ui.settings.wave_allow_explicit;
                let ch = this.ui.settings.wave_child_safe;
                this.ui.settings.wave_allow_explicit = next_allow;
                this.ui.wave_allow_explicit = next_allow;
                this.core.set_wave_options(ai, inc, next_allow, ch);
                this.show_toast(if !next_allow {
                    "Фильтр «Без мата» включён"
                } else {
                    "Explicit-треки разрешены"
                });
                cx.notify();
            }))
            .child(compact_toggle("yt_wt_sw_exp", no_explicit))
            .child(
                div()
                    .whitespace_nowrap()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if no_explicit {
                        theme::white()
                    } else {
                        theme::text_secondary()
                    })
                    .child("Без мата"),
            );

        let refresh_hub_btn = div()
            .id("yt_wave_hub_reload")
            .flex()
            .items_center()
            .gap_1p5()
            .px_2p5()
            .py_1()
            .rounded(px(7.))
            .bg(surface_2)
            .hover(|s| s.bg(theme::bg_chip_hover()))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.yt_wave_hub_loading = true;
                let c = this.core.clone();
                this.rt.spawn(async move { c.load_yt_wave_hub().await });
                cx.notify();
            }))
            .child(icon(Icon::Repeat, 12.0, theme::text_muted()))
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_secondary())
                    .child(if self.yt_wave_hub_loading {
                        "Обновляю..."
                    } else {
                        "Обновить"
                    }),
            );

        let hero_zone_inner = div()
            .w_full()
            .px_7()
            .pb_4()
            .when(!self.is_liquid_glass(), |d| {
                d.pt_6().bg(linear_gradient(
                    180.0,
                    linear_color_stop(theme::with_alpha(yt_red, 0.14), 0.0),
                    linear_color_stop(rgba(0x00000000), 1.0),
                ))
            })
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .flex_1()
                            .min_w(px(self.s(260.0).min((center_w - self.s(56.0)).max(0.0))))
                            .max_w_full()
                            .child(hero_disc)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_2xl()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme::white())
                                                    .truncate()
                                                    .child(title_str),
                                            )
                                            .child(
                                                div()
                                                    .px_2()
                                                    .py(px(2.))
                                                    .rounded_full()
                                                    .bg(theme::with_alpha(yt_red, 0.16))
                                                    .border_1()
                                                    .border_color(theme::with_alpha(yt_red, 0.36))
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(yt_red)
                                                    .child("YouTube Music"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(if self.is_liquid_glass() {
                                                lg_secondary_ink()
                                            } else {
                                                theme::text_secondary()
                                            })
                                            .truncate()
                                            .child(subtitle),
                                    ),
                            ),
                    )
                    .child(hero_actions),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme::hairline())
                    .child(explicit_toggle)
                    .child(refresh_hub_btn),
            );

        let hero_zone = if self.is_liquid_glass() {
            self.lg_hero_band(yt_red, hero_zone_inner)
        } else {
            hero_zone_inner
        };

        // ── Inline Category Drill-Down View (curated playlists & tracks for chosen Mood/Genre) ──
        if let Some((ref cat_title, ref cat_bid, ref cat_params)) = self.yt_wave_active_category {
            let cat_title_play = cat_title.clone();
            let cat_bid_play = cat_bid.clone();
            let cat_params_play = cat_params.clone();
            let cat_title_retry = cat_title.clone();
            let cat_bid_retry = cat_bid.clone();
            let cat_params_retry = cat_params.clone();

            let mut body = div()
                .flex()
                .flex_col()
                .gap_5()
                .px_7()
                .pt_2()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .id("yt_cat_back")
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .px_3()
                                        .h(self.spx(34.))
                                        .rounded(px(8.))
                                        .bg(surface_2)
                                        .hover(|s| s.bg(theme::bg_chip_hover()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.yt_wave_active_category = None;
                                            this.yt_wave_category_shelves.clear();
                                            this.yt_wave_category_loading = false;
                                            this.yt_wave_category_error = None;
                                            cx.notify();
                                        }))
                                        .child(icon(Icon::Back, 13.0, theme::text_secondary()))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme::white())
                                                .child("Настроения и жанры"),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xl()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::white())
                                        .child(cat_title.clone()),
                                ),
                        )
                        .child(
                            div()
                                .id("yt_cat_play_wave")
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_4()
                                .h(self.spx(34.))
                                .rounded(px(8.))
                                .bg(accent)
                                .hover(move |s| s.bg(accent_hover))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let t = cat_title_play.clone();
                                    let b = cat_bid_play.clone();
                                    let p = cat_params_play.clone();
                                    this.active_wave_preset_id = None;
                                    this.active_wave_seeds = vec![format!("yt_mood_genre:{b}|{p}")];
                                    this.show_toast(format!("Запускаю волну «{t}»..."));
                                    let c = this.core.clone();
                                    this.rt.spawn(async move {
                                        c.start_yt_mood_genre_wave(t, b, p).await;
                                    });
                                    cx.notify();
                                }))
                                .child(icon(Icon::Play, 12.0, ink))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(ink)
                                        .child("Запустить волну категории"),
                                ),
                        ),
                );

            if self.yt_wave_category_loading {
                body = body.child(
                    div()
                        .py_8()
                        .text_sm()
                        .text_color(theme::text_muted())
                        .child(format!("Загружаю подборки YouTube Music для «{cat_title}»...")),
                );
            } else if let Some(ref err) = self.yt_wave_category_error {
                body = body.child(
                    div()
                        .p_4()
                        .rounded(px(12.))
                        .bg(surface)
                        .border_1()
                        .border_color(theme::hairline())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::text_secondary())
                                .child(format!("Не удалось загрузить подборки: {err}")),
                        )
                        .child(
                            div()
                                .id("yt_cat_retry")
                                .px_3()
                                .py_1p5()
                                .rounded(px(8.))
                                .bg(surface_2)
                                .hover(|s| s.bg(theme::bg_chip_hover()))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.yt_wave_category_loading = true;
                                    this.yt_wave_category_error = None;
                                    let c = this.core.clone();
                                    let t = cat_title_retry.clone();
                                    let b = cat_bid_retry.clone();
                                    let p = cat_params_retry.clone();
                                    this.rt.spawn(async move {
                                        c.load_yt_mood_genre_category(t, b, p).await;
                                    });
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::white())
                                        .child("Повторить"),
                                ),
                        ),
                );
            } else if self.yt_wave_category_shelves.is_empty() {
                body = body.child(
                    div()
                        .py_6()
                        .text_sm()
                        .text_color(theme::text_muted())
                        .child("YouTube Music не вернул подборки для этой категории."),
                );
            } else {
                let (_cols, card_w, card_cover_base) =
                    yt_wave_card_layout(center_w, self.ui_scale);
                let card_rad = self.lg_card_radius(12.0);
                let cov_rad = self.lg_card_cover_radius(10.0) / self.ui_scale.max(0.75);

                for (s_idx, shelf) in self.yt_wave_category_shelves.iter().enumerate() {
                    let mut playlists: Vec<&noctune_core::YtPlaylist> = Vec::new();
                    let mut tracks: Vec<&noctune_core::YtTrack> = Vec::new();
                    let mut albums: Vec<&noctune_core::YtAlbum> = Vec::new();

                    for item in &shelf.items {
                        match item {
                            noctune_core::YtHomeItem::Playlist(pl) => playlists.push(pl),
                            noctune_core::YtHomeItem::Track(tr) => tracks.push(tr),
                            noctune_core::YtHomeItem::Album(alb) => albums.push(alb),
                            noctune_core::YtHomeItem::Artist(_) => {}
                        }
                    }

                    if playlists.is_empty() && tracks.is_empty() && albums.is_empty() {
                        continue;
                    }
                    let mut shelf_col = div().flex().flex_col().gap_3().child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::white())
                            .child(shelf.title.clone()),
                    );

                    if !playlists.is_empty() {
                        let mut grid = div().flex().flex_wrap().gap_3p5();
                        for (i_idx, yt_pl) in playlists.iter().take(12).enumerate() {
                            let pl_model = noctune_core::yt_playlist_to_model(yt_pl);
                            let pl_kind = pl_model.kind;
                            let pid_radio = yt_pl.playlist_id.clone();
                            let title_radio = yt_pl.title.clone();
                            let author = yt_pl
                                .author
                                .clone()
                                .unwrap_or_else(|| "Плейлист YouTube Music".to_string());
                            let cover_url = yt_pl.cover_url.clone();

                            grid = grid.child(
                                div()
                                    .id(SharedString::from(format!("yt_cat_pl_{s_idx}_{i_idx}")))
                                    .w(px(card_w))
                                    .max_w_full()
                                    .p_2p5()
                                    .rounded(px(card_rad))
                                    .overflow_hidden()
                                    .bg(surface)
                                    .border_1()
                                    .border_color(theme::hairline())
                                    .hover(|s| s.bg(theme::bg_card_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate(
                                            Page::Playlist {
                                                owner_uid: 0,
                                                kind: pl_kind,
                                            },
                                            cx,
                                        );
                                    }))
                                    .child(self.cover_img(cover_url, card_cover_base, cov_rad))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::white())
                                                    .truncate()
                                                    .child(yt_pl.title.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::text_muted())
                                                    .truncate()
                                                    .child(author),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "yt_cat_pl_play_{s_idx}_{i_idx}"
                                            )))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .gap_1p5()
                                            .h(self.spx(28.))
                                            .rounded(px(7.))
                                            .bg(surface_2)
                                            .hover(move |s| s.bg(theme::with_alpha(accent, 0.28)))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                let pid = pid_radio.clone();
                                                let title = title_radio.clone();
                                                this.active_wave_preset_id = None;
                                                this.active_wave_seeds =
                                                    vec![format!("yt_playlist:{pid}")];
                                                this.show_toast(format!("Запускаю «{title}»..."));
                                                let c = this.core.clone();
                                                this.rt.spawn(async move {
                                                    c.start_yt_playlist_radio(pid, title).await;
                                                });
                                                cx.notify();
                                            }))
                                            .child(icon(Icon::Play, 10.5, theme::white()))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme::white())
                                                    .child("Радио"),
                                            ),
                                    ),
                            );
                        }
                        shelf_col = shelf_col.child(grid);
                    }
                    if !tracks.is_empty() {
                        let queue_models: std::sync::Arc<[noctune_api::Track]> = tracks
                            .iter()
                            .take(20)
                            .map(|t| noctune_core::yt_track_to_model(t))
                            .collect();
                        let mut list = div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .p_2()
                            .rounded(px(12.))
                            .bg(surface)
                            .border_1()
                            .border_color(theme::hairline());
                        for (t_idx, tr) in queue_models.iter().take(10).enumerate() {
                            let all_tracks = std::sync::Arc::clone(&queue_models);
                            let tr_cover = tr.cover_url(100);
                            list = list.child(
                                div()
                                    .id(SharedString::from(format!("yt_cat_tr_{s_idx}_{t_idx}")))
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded(px(8.))
                                    .hover(|s| s.bg(theme::bg_card_hover()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let q = all_tracks.to_vec();
                                        let c = this.core.clone();
                                        this.rt.spawn(async move {
                                            c.play_queue(q, t_idx, true).await;
                                        });
                                        cx.notify();
                                    }))
                                    .child(self.cover_img(tr_cover, 40.0, 6.0))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .min_w_0()
                                            .flex_1()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme::white())
                                                    .truncate()
                                                    .child(tr.display_title()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme::text_muted())
                                                    .truncate()
                                                    .child(tr.artist_names()),
                                            ),
                                    )
                                    .child(icon(Icon::Play, 12.0, theme::text_muted())),
                            );
                        }
                        shelf_col = shelf_col.child(list);
                    }
                    if !albums.is_empty() {
                        let mut grid = div().flex().flex_wrap().gap_3p5();
                        for (a_idx, alb) in albums.iter().take(10).enumerate() {
                            let alb_id = format!("{}{}", noctune_api::YT_ID_PREFIX, alb.browse_id);
                            let artist_str = alb
                                .artists
                                .iter()
                                .map(|a| a.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ");
                            grid = grid.child(
                                div()
                                    .id(SharedString::from(format!("yt_cat_alb_{s_idx}_{a_idx}")))
                                    .w(px(card_w))
                                    .max_w_full()
                                    .p_2p5()
                                    .rounded(px(card_rad))
                                    .overflow_hidden()
                                    .bg(surface)
                                    .border_1()
                                    .border_color(theme::hairline())
                                    .hover(|s| s.bg(theme::bg_card_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate(Page::Album(alb_id.clone()), cx);
                                    }))
                                    .child(self.cover_img(
                                        alb.cover_url.clone(),
                                        card_cover_base,
                                        cov_rad,
                                    ))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::white())
                                            .truncate()
                                            .child(alb.title.clone()),
                                    )
                                    .when(!artist_str.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::text_muted())
                                                .truncate()
                                                .child(artist_str),
                                        )
                                    }),
                            );
                        }
                        shelf_col = shelf_col.child(grid);
                    }
                    body = body.child(shelf_col);
                }
            }

            return div()
                .flex()
                .flex_col()
                .w_full()
                .pb_8()
                .child(hero_zone)
                .child(body);
        }

        // ── Main YouTube Music Hub: Personal Mixes + Native Moods & Genres ──
        let mut hub_body = div().flex().flex_col().gap_6().px_7().pt_2();

        // 1. Personal Mixes & Curated Playlists from `FEmusic_home`
        if !self.yt_wave_mixes.is_empty() {
            let (_mix_cols, card_w, card_cover_base) =
                yt_wave_card_layout(center_w, self.ui_scale);
            let card_rad = self.lg_card_radius(12.0);
            let cov_rad = self.lg_card_cover_radius(10.0) / self.ui_scale.max(0.75);
            let mut mix_grid = div().flex().flex_wrap().gap_3p5();

            for (idx, pl) in self.yt_wave_mixes.iter().take(10).enumerate() {
                let pl_kind = pl.kind;
                let pid_opt = pl
                    .description
                    .as_deref()
                    .and_then(noctune_core::parse_yt_playlist_id);
                let pl_title = pl.title.clone();
                let pl_sub = pl
                    .owner
                    .as_ref()
                    .and_then(|o| o.name.clone())
                    .unwrap_or_else(|| "Микс YouTube Music".to_string());
                let cover = pl.cover_url(300);

                mix_grid = mix_grid.child(
                    div()
                        .id(SharedString::from(format!("yt_mix_card_{idx}")))
                        .w(px(card_w))
                        .max_w_full()
                        .p_2p5()
                        .rounded(px(card_rad))
                        .overflow_hidden()
                        .bg(surface)
                        .border_1()
                        .border_color(theme::hairline())
                        .hover(|s| s.bg(theme::bg_card_hover()))
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.navigate(
                                Page::Playlist {
                                    owner_uid: 0,
                                    kind: pl_kind,
                                },
                                cx,
                            );
                        }))
                        .child(self.cover_img(cover, card_cover_base, cov_rad))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::white())
                                        .truncate()
                                        .child(pl.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .truncate()
                                        .child(pl_sub),
                                ),
                        )
                        .when_some(pid_opt, |card, pid| {
                            let t_play = pl_title.clone();
                            card.child(
                                div()
                                    .id(SharedString::from(format!("yt_mix_play_{idx}")))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_1p5()
                                    .h(self.spx(28.))
                                    .rounded(px(7.))
                                    .bg(surface_2)
                                    .hover(move |s| s.bg(theme::with_alpha(accent, 0.28)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let pid = pid.clone();
                                        let title = t_play.clone();
                                        this.active_wave_preset_id = None;
                                        this.active_wave_seeds =
                                            vec![format!("yt_playlist:{pid}")];
                                        this.show_toast(format!("Запускаю микс «{title}»..."));
                                        let c = this.core.clone();
                                        this.rt.spawn(async move {
                                            c.start_yt_playlist_radio(pid, title).await;
                                        });
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Play, 10.5, theme::white()))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::white())
                                            .child("Запустить"),
                                    ),
                            )
                        }),
                );
            }

            hub_body = hub_body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .justify_between()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child("Миксы и подборки YouTube Music"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child("Из вашей ленты YouTube Music"),
                            ),
                    )
                    .child(mix_grid),
            );
        }

        // 2. Native YouTube Music Moods & Genres (`FEmusic_moods_and_genres`)
        if self.yt_wave_hub_loading && self.yt_wave_sections.is_empty() {
            hub_body = hub_body.child(
                div()
                    .py_8()
                    .text_sm()
                    .text_color(theme::text_muted())
                    .child("Загружаю настроения и жанры YouTube Music..."),
            );
        } else if self.yt_wave_sections.is_empty() {
            hub_body = hub_body.child(
                div()
                    .p_5()
                    .rounded(px(12.))
                    .bg(surface)
                    .border_1()
                    .border_color(theme::hairline())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::text_secondary())
                            .child("Не удалось загрузить каталог настроений и жанров YouTube Music"),
                    )
                    .child(
                        div()
                            .id("yt_wave_empty_retry")
                            .px_3p5()
                            .py_1p5()
                            .rounded(px(8.))
                            .bg(surface_2)
                            .hover(|s| s.bg(theme::bg_chip_hover()))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.yt_wave_hub_loading = true;
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.load_yt_wave_hub().await });
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::white())
                                    .child("Повторить"),
                            ),
                    ),
            );
        } else {
            let (_chip_cols, tile_w) = yt_wave_tile_layout(center_w, self.ui_scale);

            for (sec_idx, section) in self.yt_wave_sections.iter().enumerate() {
                let mut grid = div().flex().flex_wrap().gap_2p5();
                for (item_idx, item) in section.items.iter().enumerate() {
                    let stripe = item
                        .color_hex
                        .as_deref()
                        .and_then(parse_hex_color)
                        .unwrap_or(accent);
                    let title_open = item.title.clone();
                    let bid_open = item.browse_id.clone();
                    let params_open = item.params.clone();
                    let title_play = item.title.clone();
                    let bid_play = item.browse_id.clone();
                    let params_play = item.params.clone();

                    let is_active_cat = self.ui.wave_active
                        && self.ui.wave_title.eq_ignore_ascii_case(&item.title);

                    grid = grid.child(
                        div()
                            .id(SharedString::from(format!("yt_mg_{sec_idx}_{item_idx}")))
                            .w(px(tile_w))
                            .max_w_full()
                            .h(self.spx(48.))
                            .rounded(px(10.))
                            .overflow_hidden()
                            .bg(if is_active_cat {
                                theme::with_alpha(stripe, 0.18)
                            } else {
                                surface
                            })
                            .border_1()
                            .border_color(if is_active_cat {
                                theme::with_alpha(stripe, 0.55)
                            } else {
                                theme::hairline()
                            })
                            .hover(|s| s.bg(theme::bg_card_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_between()
                            .pr_2()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let t = title_open.clone();
                                let b = bid_open.clone();
                                let p = params_open.clone();
                                this.yt_wave_active_category =
                                    Some((t.clone(), b.clone(), p.clone()));
                                this.yt_wave_category_shelves.clear();
                                this.yt_wave_category_loading = true;
                                this.yt_wave_category_error = None;
                                let c = this.core.clone();
                                this.rt.spawn(async move {
                                    c.load_yt_mood_genre_category(t, b, p).await;
                                });
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .h_full()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        // Authentic YouTube Music left color stripe
                                        div()
                                            .w(px(5.))
                                            .h_full()
                                            .flex_shrink_0()
                                            .bg(stripe),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::white())
                                            .truncate()
                                            .child(item.title.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!(
                                        "yt_mg_play_{sec_idx}_{item_idx}"
                                    )))
                                    .w(self.spx(28.))
                                    .h(self.spx(28.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(surface_2)
                                    .hover(move |s| s.bg(theme::with_alpha(accent, 0.28)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let t = title_play.clone();
                                        let b = bid_play.clone();
                                        let p = params_play.clone();
                                        this.active_wave_preset_id = None;
                                        this.active_wave_seeds =
                                            vec![format!("yt_mood_genre:{b}|{p}")];
                                        this.show_toast(format!("Запускаю волну «{t}»..."));
                                        let c = this.core.clone();
                                        this.rt.spawn(async move {
                                            c.start_yt_mood_genre_wave(t, b, p).await;
                                        });
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Play, 10.5, theme::white())),
                            ),
                    );
                }

                hub_body = hub_body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .justify_between()
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::white())
                                        .child(section.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .child("Клик — подборки · ▶ — запустить волну"),
                                ),
                        )
                        .child(grid),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .w_full()
            .pb_8()
            .child(hero_zone)
            .child(hub_body)
    }

    fn render_noctune_wave_disc(&self, accent: Hsla, phase: f32) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let cx = bounds.origin.x + bounds.size.width * 0.5;
                let cy = bounds.origin.y + bounds.size.height * 0.5;
                let r_outer = f32::from(bounds.size.width.min(bounds.size.height)) * 0.5;

                // Dark machined squircle tile
                window.paint_quad(
                    fill(bounds, theme::bg_recessed())
                        .corner_radii(px(16.)),
                );

                // Subtle outer & mid concentric vinyl rings
                for (frac, alpha) in [(0.86f32, 0.09f32), (0.68, 0.08)] {
                    let rr = r_outer * frac;
                    let ring_bounds = Bounds::new(
                        point(cx - px(rr), cy - px(rr)),
                        size(px(rr * 2.0), px(rr * 2.0)),
                    );
                    let mut q = fill(ring_bounds, rgba(0x00000000));
                    q.corner_radii = px(rr).into();
                    q.border_widths = px(1.0).into();
                    q.border_color = theme::with_alpha(theme::white(), alpha);
                    window.paint_quad(q);
                }

                // 255-degree glowing accent arc (Noctune acoustic vinyl motif!)
                let arc_r = r_outer * 0.54;
                let start_rad = -0.85 + phase;
                let sweep_rad = 4.45f32;
                let steps = 40;
                let mut pb = PathBuilder::stroke(px(2.4));
                for i in 0..=steps {
                    let a = start_rad + sweep_rad * (i as f32 / steps as f32);
                    let p = point(cx + px(arc_r * a.cos()), cy + px(arc_r * a.sin()));
                    if i == 0 {
                        pb.move_to(p);
                    } else {
                        pb.line_to(p);
                    }
                }
                if let Ok(path) = pb.build() {
                    window.paint_path(path, accent);
                }

                // Soft glow halo on arc
                let mut pb_glow = PathBuilder::stroke(px(6.0));
                for i in 0..=steps {
                    let a = start_rad + sweep_rad * (i as f32 / steps as f32);
                    let p = point(cx + px(arc_r * a.cos()), cy + px(arc_r * a.sin()));
                    if i == 0 {
                        pb_glow.move_to(p);
                    } else {
                        pb_glow.line_to(p);
                    }
                }
                if let Ok(path) = pb_glow.build() {
                    window.paint_path(path, theme::with_alpha(accent, 0.22));
                }

                // Inner center hub
                let hub_r = r_outer * 0.24;
                let hub_bounds = Bounds::new(
                    point(cx - px(hub_r), cy - px(hub_r)),
                    size(px(hub_r * 2.0), px(hub_r * 2.0)),
                );
                window.paint_quad(fill(hub_bounds, theme::bg_outer()).corner_radii(px(hub_r)));
            },
        )
        .w(self.spx(74.))
        .h(self.spx(74.))
        .flex_shrink_0()
    }

    fn render_wave_mixer_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let accent = theme::accent_gold();
        let accent_hover = theme::accent_gold_hover();
        let ink = theme::text_on_accent();
        let surface = theme::bg_card();
        let surface_2 = theme::bg_chip();
        let recessed = theme::bg_recessed();
        let has_draft_mix = !self.selected_wave_seeds.is_empty() || self.wave_base_seed.is_some();
        let has_any_customization = has_draft_mix
            || self.ui.settings.wave_ai_reduced
            || self.ui.settings.wave_incognito
            || !self.ui.settings.wave_allow_explicit
            || self.ui.settings.wave_child_safe
            || self.ui.settings.wave_mood_level != 2
            || self.ui.settings.wave_energy_level != 2
            || (self.ui.wave_active && self.ui.wave_seeds.as_slice() != ["user:onyourwave"]);
        let mix_count =
            self.selected_wave_seeds.len() + usize::from(self.wave_base_seed.is_some());

        // Header with quick track anchor + reset
        let mut header_right = div().flex().items_center().gap_3();
        if let Some(cur) = self
            .ui
            .current_track
            .as_ref()
            .filter(|t| !t.id.starts_with("generative:"))
        {
            let seed_str = format!("track:{}", cur.id);
            let title_label = cur.title.clone();
            let anchored = self
                .wave_base_seed
                .as_ref()
                .map(|(s, _)| s == &seed_str)
                .unwrap_or(false);
            header_right = header_right.child(
                div()
                    .id("wave_anchor_cur_track")
                    .px_2p5()
                    .py_1()
                    .rounded(px(6.))
                    .bg(if anchored { accent } else { surface_2 })
                    .hover(move |s| {
                        s.bg(if anchored {
                            accent_hover
                        } else {
                            theme::bg_chip_hover()
                        })
                    })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this
                            .wave_base_seed
                            .as_ref()
                            .map(|(s, _)| s == &seed_str)
                            .unwrap_or(false)
                        {
                            this.wave_base_seed = None;
                        } else {
                            this.wave_base_seed = Some((
                                seed_str.clone(),
                                format!("Трек: {title_label}"),
                            ));
                        }
                        cx.notify();
                    }))
                    .child(icon(
                        if anchored { Icon::Check } else { Icon::Plus },
                        10.5,
                        if anchored { ink } else { theme::text_secondary() },
                    ))
                    .child(
                        div()
                            .max_w(px(150.))
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if anchored { ink } else { theme::white() })
                            .child(format!("База: {}", cur.title)),
                    ),
            );
        }
        if has_any_customization {
            header_right = header_right.child(
                div()
                    .id("wave_clear_btn")
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_muted())
                    .hover(|s| s.text_color(theme::white()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.selected_wave_seeds.clear();
                        this.wave_base_seed = None;
                        this.active_wave_preset_id = None;
                        this.active_wave_seeds.clear();
                        this.ui.settings.wave_mood_level = 2;
                        this.ui.settings.wave_energy_level = 2;
                        this.ui.settings.wave_ai_reduced = false;
                        this.ui.settings.wave_incognito = false;
                        this.ui.settings.wave_allow_explicit = true;
                        this.ui.settings.wave_child_safe = false;
                        this.ui.wave_ai_reduced = false;
                        this.ui.wave_incognito = false;
                        this.ui.wave_allow_explicit = true;
                        this.ui.wave_child_safe = false;
                        if this.ui.wave_active {
                            this.ui.wave_seeds = vec!["user:onyourwave".into()];
                            let c = this.core.clone();
                            this.rt.spawn(async move {
                                c.reset_wave_to_default(true).await;
                            });
                        } else {
                            this.ui.wave_seeds.clear();
                            this.core.reset_wave_filters_and_saved_session();
                        }
                        cx.notify();
                    }))
                    .child("Сбросить"),
            );
        }

        // Active seeds chip tray — only render the recessed box when chips are actually selected
        // so empty state doesn't look like a dead black placeholder input bar.
        let mut sel_sorted: Vec<String> = self.selected_wave_seeds.iter().cloned().collect();
        sel_sorted.sort();
        let tray: Option<gpui::Div> = if sel_sorted.is_empty() && self.wave_base_seed.is_none() {
            None
        } else {
            let mut tray = div()
                .w_full()
                .px_3()
                .py_2()
                .rounded(px(9.))
                .bg(recessed)
                .border_1()
                .border_color(rgba(0xffffff0c))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1p5();

            if let Some((_, ref base_label)) = self.wave_base_seed {
                tray = tray.child(
                    div()
                        .id("wm_base_chip")
                        .px_2p5()
                        .py_1()
                        .rounded(px(6.))
                        .bg(accent)
                        .hover(move |s| s.bg(accent_hover))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.wave_base_seed = None;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ink)
                                .child(base_label.clone()),
                        )
                        .child(icon(Icon::Close, 9.0, ink)),
                );
            }

            for (si, seed) in sel_sorted.into_iter().enumerate() {
                let pretty = self.describe_wave_seeds(std::slice::from_ref(&seed));
                let s_rm = seed.clone();
                tray = tray.child(
                    div()
                        .id(SharedString::from(format!("wm_sel_{si}")))
                        .px_2p5()
                        .py_1()
                        .rounded(px(6.))
                        .bg(surface_2)
                        .hover(|s| s.bg(theme::bg_chip_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_wave_seeds.remove(&s_rm);
                            if s_rm.starts_with("settingMoodEnergy:")
                                || s_rm.starts_with("moodEnergy:")
                            {
                                let (m, e) = mood_energy_seeds_to_grid(
                                    this.selected_wave_seeds.iter().map(String::as_str),
                                );
                                this.ui.settings.wave_mood_level = m;
                                this.ui.settings.wave_energy_level = e;
                                this.core.mutate_settings(move |s| {
                                    s.wave_mood_level = m;
                                    s.wave_energy_level = e;
                                });
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::white())
                                .child(pretty),
                        )
                        .child(icon(Icon::Close, 9.0, theme::text_muted())),
                );
            }
            Some(tray)
        };

        // 3 clean segmented modifier rows (macOS recessed track style — zero pill borders!)
        let modifiers: &[(&str, &[(&str, &str)])] = &[
            (
                "Характер",
                &[
                    ("Любимое", "settingDiversity:favorite"),
                    ("Незнакомое", "settingDiversity:discover"),
                    ("Популярное", "settingDiversity:popular"),
                ],
            ),
            (
                "Оттенок",
                &[
                    ("Бодрое", "settingMoodEnergy:active"),
                    ("Весёлое", "settingMoodEnergy:fun"),
                    ("Спокойное", "settingMoodEnergy:calm"),
                    ("Грустное", "settingMoodEnergy:sad"),
                ],
            ),
            (
                "Язык",
                &[
                    ("Русский", "settingLanguage:russian"),
                    ("Иностранный", "settingLanguage:not-russian"),
                    ("Без слов", "settingLanguage:without-words"),
                ],
            ),
        ];

        let mut mod_stack = div().flex().flex_col().gap_2();
        for (gi, (label, items)) in modifiers.iter().enumerate() {
            // Hug options tightly (no `.flex_1()` dead void on the right) per Wave Studio design.
            let mut seg = div()
                .max_w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_0p5()
                .p(px(3.))
                .rounded(px(8.))
                .bg(recessed)
                .border_1()
                .border_color(rgba(0xffffff0b));

            for (ii, (opt_label, seed)) in items.iter().enumerate() {
                let active = self.selected_wave_seeds.contains(*seed);
                let s = (*seed).to_string();
                let prefix = s.split(':').next().unwrap_or("").to_string();
                seg = seg.child(
                    div()
                        .id(SharedString::from(format!("wb_{gi}_{ii}")))
                        .px_3()
                        .py_1()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .bg(if active {
                            theme::white()
                        } else {
                            rgba(0x00000000).into()
                        })
                        .hover(move |st| {
                            st.bg(if active {
                                theme::white()
                            } else {
                                rgba(0xffffff0c).into()
                            })
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let added = if !this.selected_wave_seeds.remove(&s) {
                                this.selected_wave_seeds
                                    .retain(|x| !x.starts_with(&format!("{prefix}:")));
                                this.selected_wave_seeds.insert(s.clone());
                                true
                            } else {
                                false
                            };
                            if prefix == "settingMoodEnergy" {
                                let (m, e) = if added {
                                    let val = s.strip_prefix("settingMoodEnergy:").unwrap_or("all");
                                    noctune_core::mood_energy_to_grid(val)
                                } else {
                                    (2, 2)
                                };
                                this.ui.settings.wave_mood_level = m;
                                this.ui.settings.wave_energy_level = e;
                                this.core.mutate_settings(move |st| {
                                    st.wave_mood_level = m;
                                    st.wave_energy_level = e;
                                });
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_xs()
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if active {
                                    theme::text_dark()
                                } else {
                                    theme::text_secondary()
                                })
                                .child(*opt_label),
                        ),
                );
            }

            mod_stack = mod_stack.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .min_w_0()
                    .child(
                        div()
                            .w(self.spx(74.))
                            .min_w(px(68.))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_muted())
                            .child(*label),
                    )
                    .child(seg),
            );
        }

        // Footer launch strip — crisp primary CTA in all states
        let footer = div()
            .mt_auto()
            .pt_2p5()
            .border_t_1()
            .border_color(rgba(0xffffff0a))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(if mix_count == 0 {
                        format!(
                            "Отметь фильтры или «+» на станции · без них запустится {}",
                            self.wave_label()
                        )
                    } else {
                        format!("Активно в миксе: {mix_count}")
                    }),
            )
            .child(
                div()
                    .id("wave_mixer_launch")
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .px_4()
                    .h(self.spx(34.))
                    .rounded_full()
                    .bg(accent)
                    .hover(move |s| s.bg(accent_hover))
                    .active(|s| s.opacity(0.82))
                    .cursor_pointer()
                    .flex_shrink_0()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.commit_wave_draft_settings();
                        if !this.selected_wave_seeds.is_empty() || this.wave_base_seed.is_some() {
                            let seeds = this.collect_constructor_seeds();
                            let sub = this.describe_wave_seeds(&seeds);
                            let title = if let Some((_, ref base_name)) = this.wave_base_seed {
                                format!("{base_name} · {sub}")
                            } else {
                                format!("Волна: {sub}")
                            };
                            this.start_wave_full(seeds, title, Some(sub), None, cx);
                        } else {
                            let wave_title = this.wave_label().to_string();
                            this.start_wave_full(
                                vec!["user:onyourwave".into()],
                                wave_title,
                                Some("Персональный поток".into()),
                                None,
                                cx,
                            );
                        }
                    }))
                    .child(icon(Icon::Play, 10.5, ink))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(ink)
                            .child(if has_draft_mix {
                                "Запустить микс"
                            } else {
                                "Запустить волну"
                            }),
                    ),
            );

        div()
            .h_full()
            .p_5()
            .rounded(px(self.lg_card_radius(12.0)))
            .bg(surface)
            .border_1()
            .border_color(rgba(0xffffff0c))
            .flex()
            .flex_col()
            .gap_3p5()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::white())
                            .child("Микшер вайба"),
                    )
                    .child(header_right),
            )
            .when_some(tray, |d, t| d.child(t))
            .child(mod_stack)
            .child(footer)
    }

    fn render_wave_xy_card(
        &self,
        accent: Hsla,
        surface: Hsla,
        recessed: Hsla,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let cur_m = self.ui.settings.wave_mood_level.clamp(1, 4);
        let cur_e = self.ui.settings.wave_energy_level.clamp(1, 4);
        let is_multivibe = self.ui.wave_active
            && !self.ui.wave_generative_active
            && self.ui.wave_seeds.iter().any(|s| s.starts_with("multivibe:"));
        let has_mix = !self.selected_wave_seeds.is_empty() || self.wave_base_seed.is_some();
        let live_steering =
            self.ui.wave_active && !self.ui.wave_generative_active && !is_multivibe && !has_mix;

        // Tactile GPU-rendered XY field + invisible 4x4 clickable hit-grid on top!
        let xy_canvas = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                let ox = f32::from(bounds.origin.x);
                let oy = f32::from(bounds.origin.y);

                // Coordinate positions inside padded inner field clear of axis labels
                let pad_x = 58.0;
                let pad_y = 26.0;
                let iw = (w - pad_x * 2.0).max(20.0);
                let ih = (h - pad_y * 2.0).max(20.0);
                let nx = (cur_m as f32 - 0.5) / 4.0;
                let ny = (4.5 - cur_e as f32) / 4.0;
                let px_c = ox + pad_x + iw * nx;
                let py_c = oy + pad_y + ih * ny;

                // Smooth GPU-blurred circular Gaussian radial warmth glow under active handle (zero rings).
                // Using `spread_radius: 0` keeps the blurred SDF mathematically pure circular.
                let outer_r = 24.0f32;
                let outer_b = Bounds::new(
                    point(px(px_c - outer_r), px(py_c - outer_r)),
                    size(px(outer_r * 2.0), px(outer_r * 2.0)),
                );
                window.paint_drop_shadows(
                    outer_b,
                    px(outer_r).into(),
                    &[gpui::BoxShadow {
                        color: theme::with_alpha(accent, 0.36),
                        offset: point(px(0.0), px(0.0)),
                        blur_radius: px(48.0),
                        spread_radius: px(0.0),
                        inset: false,
                    }],
                );
                let inner_r = 14.0f32;
                let inner_b = Bounds::new(
                    point(px(px_c - inner_r), px(py_c - inner_r)),
                    size(px(inner_r * 2.0), px(inner_r * 2.0)),
                );
                window.paint_drop_shadows(
                    inner_b,
                    px(inner_r).into(),
                    &[gpui::BoxShadow {
                        color: theme::with_alpha(accent, 0.30),
                        offset: point(px(0.0), px(0.0)),
                        blur_radius: px(20.0),
                        spread_radius: px(0.0),
                        inset: false,
                    }],
                );

                // Subtle 4x4 architectural hairlines
                for (frac, alpha) in [(0.25f32, 0.04f32), (0.50, 0.08), (0.75, 0.04)] {
                    let vx = ox + pad_x + iw * frac;
                    let vb = Bounds::new(point(px(vx), px(oy + pad_y)), size(px(1.0), px(ih)));
                    window.paint_quad(fill(vb, theme::with_alpha(theme::white(), alpha)));

                    let hy = oy + pad_y + ih * frac;
                    let hb = Bounds::new(point(px(ox + pad_x), px(hy)), size(px(iw), px(1.0)));
                    window.paint_quad(fill(hb, theme::with_alpha(theme::white(), alpha)));
                }

                // Precision crosshair intersecting the handle
                let cv = Bounds::new(point(px(px_c), px(oy + pad_y)), size(px(1.0), px(ih)));
                window.paint_quad(fill(cv, theme::with_alpha(accent, 0.34)));
                let ch = Bounds::new(point(px(ox + pad_x), px(py_c)), size(px(iw), px(1.0)));
                window.paint_quad(fill(ch, theme::with_alpha(accent, 0.34)));

                // Crisp hardware white ring + accent core handle
                let ring_r = 10.0;
                let ring_b = Bounds::new(
                    point(px(px_c - ring_r), px(py_c - ring_r)),
                    size(px(ring_r * 2.0), px(ring_r * 2.0)),
                );
                window.paint_quad(fill(ring_b, theme::white()).corner_radii(px(ring_r)));

                let core_r = 4.2;
                let core_b = Bounds::new(
                    point(px(px_c - core_r), px(py_c - core_r)),
                    size(px(core_r * 2.0), px(core_r * 2.0)),
                );
                window.paint_quad(fill(core_b, accent).corner_radii(px(core_r)));
            },
        )
        .size_full();

        // Invisible 4x4 clickable grid overlaid directly on the XY canvas
        let mut hit_rows = div()
            .absolute()
            .inset_0()
            .px(px(58.))
            .py(px(26.))
            .flex()
            .flex_col();
        for e_val in [4u8, 3, 2, 1] {
            let mut row = div().flex_1().flex();
            for m_val in 1u8..=4 {
                row = row.child(
                    div()
                        .id(SharedString::from(format!("wxy_{e_val}_{m_val}")))
                        .flex_1()
                        .h_full()
                        .rounded(px(4.))
                        .when(!is_multivibe, |d| {
                            d.cursor_pointer()
                                .hover(|s| s.bg(rgba(0xffffff07)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mv_now = this.ui.wave_active
                                        && !this.ui.wave_generative_active
                                        && this
                                            .ui
                                            .wave_seeds
                                            .iter()
                                            .any(|s| s.starts_with("multivibe:"));
                                    if mv_now {
                                        return;
                                    }
                                    let draft_mix = !this.selected_wave_seeds.is_empty()
                                        || this.wave_base_seed.is_some();
                                    let live_wave =
                                        this.ui.wave_active && !this.ui.wave_generative_active;
                                    this.ui.settings.wave_mood_level = m_val;
                                    this.ui.settings.wave_energy_level = e_val;
                                    if !live_wave || draft_mix {
                                        this.selected_wave_seeds.retain(|x| {
                                            !x.starts_with("settingMoodEnergy:")
                                                && !x.starts_with("moodEnergy:")
                                        });
                                        let (_, mood_seeds) =
                                            noctune_core::mood_energy_grid_to_seeds(m_val, e_val);
                                        for ms in mood_seeds {
                                            this.selected_wave_seeds.insert(ms.to_string());
                                        }
                                    }
                                    let c = this.core.clone();
                                    this.rt.spawn(async move {
                                        c.set_wave_mood_energy_grid(m_val, e_val).await;
                                    });
                                    cx.notify();
                                }))
                        }),
                );
            }
            hit_rows = hit_rows.child(row);
        }

        let xy_field = div()
            .relative()
            .w_full()
            .h(px(196.))
            .rounded(px(10.))
            .bg(recessed)
            .overflow_hidden()
            .when(is_multivibe, |d| d.opacity(0.42))
            .child(xy_canvas)
            // Quiet edge labels
            .child(
                div()
                    .absolute()
                    .top(px(5.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .text_size(px(10.5))
                    .text_color(theme::text_muted())
                    .child("Бодрее"),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(5.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .text_size(px(10.5))
                    .text_color(theme::text_muted())
                    .child("Спокойнее"),
            )
            .child(
                div()
                    .absolute()
                    .left(px(8.))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .text_size(px(10.5))
                    .text_color(theme::text_muted())
                    .child("Грустнее"),
            )
            .child(
                div()
                    .absolute()
                    .right(px(8.))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .text_size(px(10.5))
                    .text_color(theme::text_secondary())
                    .child("Веселее"),
            )
            .child(hit_rows);

        div()
            .h_full()
            .p_5()
            .rounded(px(self.lg_card_radius(12.0)))
            .bg(surface)
            .border_1()
            .border_color(rgba(0xffffff0c))
            .flex()
            .flex_col()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::white())
                            .child("Настроение и энергия"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_muted())
                            .child(format!("{cur_m} · {cur_e}")),
                    ),
            )
            .child(xy_field)
            .child(if is_multivibe {
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("Настройка настроения недоступна в совместной волне")
            } else {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child(noctune_core::mood_energy_label(cur_m, cur_e)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if live_steering {
                                accent
                            } else {
                                theme::text_muted()
                            })
                            .child(if live_steering {
                                "В эфире"
                            } else {
                                self.wave_label()
                            }),
                    )
            })
    }

    fn render_underline_tab(
        &self,
        id: SharedString,
        label: String,
        active: bool,
        accent: Hsla,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .flex()
            .flex_col()
            .gap_1p5()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                on_click(this, cx);
            }))
            .child(
                div()
                    .whitespace_nowrap()
                    .text_xs()
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if active {
                        theme::white()
                    } else {
                        theme::text_muted()
                    })
                    .hover(|s| s.text_color(theme::white()))
                    .child(label),
            )
            .child(
                div()
                    .w_full()
                    .h(px(2.))
                    .rounded(px(1.))
                    .bg(if active {
                        accent
                    } else {
                        rgba(0x00000000).into()
                    }),
            )
    }

    fn render_wave_presets_block(
        &self,
        accent: Hsla,
        surface: Hsla,
        surface_2: Hsla,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let saved_cnt = self.ui.settings.wave_presets.len();
        let recent_cnt = self.ui.settings.recent_waves.len();
        let tab = self.wave_presets_tab;

        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_5()
                    .child(self.render_underline_tab(
                        "wpt_saved".into(),
                        format!("Мои пресеты · {saved_cnt}"),
                        tab == WavePresetsTab::Saved,
                        accent,
                        |this, cx| {
                            this.wave_presets_tab = WavePresetsTab::Saved;
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(self.render_underline_tab(
                        "wpt_recent".into(),
                        format!("Недавние · {recent_cnt}"),
                        tab == WavePresetsTab::Recent,
                        accent,
                        |this, cx| {
                            this.wave_presets_tab = WavePresetsTab::Recent;
                            cx.notify();
                        },
                        cx,
                    )),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(if tab == WavePresetsTab::Saved {
                        "Сохраняют разогретую историю сессии"
                    } else {
                        "Нажми ★ чтобы закрепить волну в пресетах"
                    }),
            );

        let mut grid = div().flex().flex_wrap().gap_3();

        match tab {
            WavePresetsTab::Saved => {
                if self.ui.settings.wave_presets.is_empty() {
                    grid = grid.child(
                        div()
                            .py_3()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child("Пока нет сохранённых пресетов — нажми «Сохранить» сверху или ★ в плеер-баре"),
                    );
                } else {
                    for (pi, pr) in self.ui.settings.wave_presets.iter().enumerate() {
                        let pr_launch = pr.clone();
                        let pr_edit = pr.clone();
                        let pid_ren = pr.id.clone();
                        let name_ren = pr.name.clone();
                        let pid_del = pr.id.clone();
                        let name_del = pr.name.clone();
                        let confirming_del =
                            self.confirm_delete_preset.as_deref() == Some(pr.id.as_str());
                        let active_now = self.ui.wave_active
                            && (self.active_wave_preset_id.as_deref() == Some(pr.id.as_str())
                                || (self.active_wave_preset_id.is_none()
                                    && ((self.ui.wave_session_id.is_some()
                                        && self.ui.wave_session_id == pr.session_id)
                                        || self.ui.wave_seeds == pr.seeds)));
                        let meta = if !pr.saved_feedbacks.is_empty() {
                            format!("{} сигн.", pr.saved_feedbacks.len())
                        } else if pr.incognito {
                            "Инкогнито".to_string()
                        } else {
                            let n = pr
                                .seeds
                                .iter()
                                .filter(|s| s.as_str() != "user:onyourwave")
                                .count();
                            if n == 0 {
                                self.wave_label().to_string()
                            } else {
                                format!(
                                    "{n} {}",
                                    theme::plural_ru(n as i64, "фильтр", "фильтра", "фильтров")
                                )
                            }
                        };

                        grid = grid.child(
                            div()
                                .id(SharedString::from(format!("wp_card_{pi}")))
                                .w(self.spx(296.))
                                .max_w_full()
                                .flex_shrink_0()
                                .p_3()
                                .rounded(px(10.))
                                .bg(if active_now { surface_2 } else { surface })
                                .when(active_now, |d| {
                                    d.border_1().border_color(theme::with_alpha(accent, 0.42))
                                })
                                .hover(|s| s.bg(theme::bg_card_hover()))
                                .cursor_pointer()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.confirm_delete_preset = None;
                                    this.launch_wave_preset(pr_launch.clone(), cx);
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .child(if let Some(ref url) = pr.cover_url {
                                            self.cover_img(Some(url.clone()), 44.0, 7.0)
                                        } else {
                                            div()
                                                .size(self.spx(44.))
                                                .flex_shrink_0()
                                                .rounded(px(7.))
                                                .bg(surface_2)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(icon(Icon::Wave, self.s(17.0), accent))
                                        })
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .flex()
                                                .flex_col()
                                                .gap_0p5()
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_sm()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(if active_now {
                                                            accent
                                                        } else {
                                                            theme::white()
                                                        })
                                                        .child(pr.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_xs()
                                                        .text_color(theme::text_secondary())
                                                        .child(pr.subtitle.clone()),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(theme::text_muted())
                                                .child(meta),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "wp_edit_{pi}"
                                                        )))
                                                        .px_2()
                                                        .py_0p5()
                                                        .rounded(px(6.))
                                                        .bg(rgba(0xffffff0e))
                                                        .hover(|s| s.bg(rgba(0xffffff1c)))
                                                        .cursor_pointer()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.confirm_delete_preset = None;
                                                                this.selected_wave_seeds.clear();
                                                                this.wave_base_seed = None;
                                                                for raw_seed in &pr_edit.seeds {
                                                                    let s = raw_seed.trim();
                                                                    if s.is_empty()
                                                                        || s == "user:onyourwave"
                                                                    {
                                                                        continue;
                                                                    }
                                                                    if this.wave_base_seed.is_none()
                                                                        && (s.starts_with("track:")
                                                                            || s.starts_with(
                                                                                "artist:",
                                                                            )
                                                                            || s.starts_with(
                                                                                "album:",
                                                                            )
                                                                            || s.starts_with(
                                                                                "playlist:",
                                                                            ))
                                                                    {
                                                                        let base_lbl = if let Some(
                                                                            tid,
                                                                        ) =
                                                                            s.strip_prefix("track:")
                                                                        {
                                                                            this.ui
                                                                                .current_track
                                                                                .as_ref()
                                                                                .filter(|t| {
                                                                                    t.id == tid
                                                                                })
                                                                                .map(|t| {
                                                                                    format!(
                                                                                        "Трек: {}",
                                                                                        t.title
                                                                                    )
                                                                                })
                                                                                .or_else(|| {
                                                                                    this.ui
                                                                                        .liked_tracks
                                                                                        .iter()
                                                                                        .chain(
                                                                                            this.ui
                                                                                                .queue
                                                                                                .iter(),
                                                                                        )
                                                                                        .chain(
                                                                                            this.ui
                                                                                                .history_tracks
                                                                                                .iter(),
                                                                                        )
                                                                                        .find(|t| {
                                                                                            t.id
                                                                                                == tid
                                                                                        })
                                                                                        .map(|t| {
                                                                                            format!(
                                                                                                "Трек: {}",
                                                                                                t.title
                                                                                            )
                                                                                        })
                                                                                })
                                                                                .unwrap_or_else(
                                                                                    || {
                                                                                        this.describe_wave_seeds(
                                                                                            std::slice::from_ref(raw_seed),
                                                                                        )
                                                                                    },
                                                                                )
                                                                        } else {
                                                                            this.describe_wave_seeds(
                                                                                std::slice::from_ref(
                                                                                    raw_seed,
                                                                                ),
                                                                            )
                                                                        };
                                                                        this.wave_base_seed = Some(
                                                                            (
                                                                                s.to_string(),
                                                                                base_lbl,
                                                                            ),
                                                                        );
                                                                        continue;
                                                                    }
                                                                    let normalized =
                                                                        if let Some(val) = s
                                                                            .strip_prefix(
                                                                                "diversity:",
                                                                            )
                                                                        {
                                                                            match val {
                                                                                "diverse"
                                                                                | "discover" => Some(
                                                                                    "settingDiversity:discover"
                                                                                        .to_string(),
                                                                                ),
                                                                                "favorite" => Some(
                                                                                    "settingDiversity:favorite"
                                                                                        .to_string(),
                                                                                ),
                                                                                "popular" => Some(
                                                                                    "settingDiversity:popular"
                                                                                        .to_string(),
                                                                                ),
                                                                                _ => None,
                                                                            }
                                                                        } else if let Some(val) = s
                                                                            .strip_prefix(
                                                                                "moodEnergy:",
                                                                            )
                                                                        {
                                                                            match val {
                                                                                "active" | "fun"
                                                                                | "calm" | "sad" => {
                                                                                    Some(format!(
                                                                                        "settingMoodEnergy:{val}"
                                                                                    ))
                                                                                }
                                                                                _ => None,
                                                                            }
                                                                        } else if let Some(val) = s
                                                                            .strip_prefix(
                                                                                "language:",
                                                                            )
                                                                        {
                                                                            match val {
                                                                                "russian"
                                                                                | "not-russian"
                                                                                | "without-words" => {
                                                                                    Some(format!(
                                                                                        "settingLanguage:{val}"
                                                                                    ))
                                                                                }
                                                                                _ => None,
                                                                            }
                                                                        } else {
                                                                            Some(s.to_string())
                                                                        };
                                                                    if let Some(seed) = normalized {
                                                                        this.selected_wave_seeds
                                                                            .insert(seed);
                                                                    }
                                                                }
                                                                let (m, e) = mood_energy_seeds_to_grid(
                                                                    this.selected_wave_seeds
                                                                        .iter()
                                                                        .map(String::as_str),
                                                                );
                                                                this.ui.settings.wave_mood_level =
                                                                    m;
                                                                this.ui.settings.wave_energy_level =
                                                                    e;
                                                                this.ui.settings.wave_incognito =
                                                                    pr_edit.incognito;
                                                                this.ui.settings.wave_ai_reduced =
                                                                    pr_edit.ai_content_reduced;
                                                                this.center_scroll
                                                                    .scroll_to_smooth(0.0);
                                                                this.show_toast(format!(
                                                                    "Фильтры «{}» загружены в микшер",
                                                                    pr_edit.name
                                                                ));
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(icon(
                                                            Icon::Sliders,
                                                            self.s(11.0),
                                                            theme::text_secondary(),
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_size(px(10.5))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(theme::white())
                                                                .whitespace_nowrap()
                                                                .child("Изменить"),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "wp_ren_{pi}"
                                                        )))
                                                        .p_1p5()
                                                        .rounded(px(6.))
                                                        .hover(|s| s.bg(rgba(0xffffff18)))
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                cx.stop_propagation();
                                                                this.confirm_delete_preset = None;
                                                                this.open_input_modal(
                                                                    InputModal::RenameWavePreset {
                                                                        preset_id: pid_ren.clone(),
                                                                    },
                                                                    name_ren.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(icon(
                                                            Icon::Edit,
                                                            self.s(12.0),
                                                            theme::text_muted(),
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "wp_del_{pi}"
                                                        )))
                                                        .when(confirming_del, |d| {
                                                            d.px_2().py_1().bg(theme::danger_red())
                                                        })
                                                        .when(!confirming_del, |d| d.p_1p5())
                                                        .rounded(px(6.))
                                                        .hover(move |s| {
                                                            s.bg(if confirming_del {
                                                                theme::danger_red()
                                                            } else {
                                                                rgba(0xffffff18).into()
                                                            })
                                                        })
                                                        .cursor_pointer()
                                                        .flex()
                                                        .items_center()
                                                        .flex_shrink_0()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                if this
                                                                    .confirm_delete_preset
                                                                    .as_deref()
                                                                    == Some(pid_del.as_str())
                                                                {
                                                                    this.confirm_delete_preset =
                                                                        None;
                                                                    let id = pid_del.clone();
                                                                    this.ui
                                                                        .settings
                                                                        .wave_presets
                                                                        .retain(|p| p.id != id);
                                                                    this.core.mutate_settings(
                                                                        |s| {
                                                                            s.wave_presets
                                                                                .retain(|p| {
                                                                                    p.id != id
                                                                                });
                                                                        },
                                                                    );
                                                                    this.show_toast(format!(
                                                                        "Пресет «{name_del}» удалён"
                                                                    ));
                                                                } else {
                                                                    this.confirm_delete_preset =
                                                                        Some(pid_del.clone());
                                                                    this.show_toast(format!(
                                                                        "Нажми «Точно?» ещё раз, чтобы удалить «{name_del}»"
                                                                    ));
                                                                }
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(if confirming_del {
                                                            div()
                                                                .text_xs()
                                                                .font_weight(FontWeight::BOLD)
                                                                .text_color(theme::white())
                                                                .whitespace_nowrap()
                                                                .child("Точно?")
                                                                .into_any_element()
                                                        } else {
                                                            icon(
                                                                Icon::Trash,
                                                                self.s(12.0),
                                                                theme::text_muted(),
                                                            )
                                                            .into_any_element()
                                                        }),
                                                ),
                                        ),
                                ),
                        );
                    }
                }
            }
            WavePresetsTab::Recent => {
                if self.ui.settings.recent_waves.is_empty() {
                    grid = grid.child(
                        div()
                            .py_3()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child("Здесь появятся недавно запущенные волны и миксы"),
                    );
                } else {
                    for (ri, rw) in self.ui.settings.recent_waves.iter().enumerate() {
                        let already_saved = self
                            .ui
                            .settings
                            .wave_presets
                            .iter()
                            .any(|p| p.seeds == rw.seeds);
                        let seeds = rw.seeds.clone();
                        let name = rw.name.clone();
                        let sub = rw.subtitle.clone();
                        let cov = rw.cover_url.clone();

                        let save_seeds = rw.seeds.clone();
                        let save_name = rw.name.clone();
                        let save_sub = rw.subtitle.clone();
                        let save_cov = rw.cover_url.clone();

                        grid = grid.child(
                            div()
                                .id(SharedString::from(format!("rw_card_{ri}")))
                                .w(self.spx(278.))
                                .max_w_full()
                                .flex_shrink_0()
                                .p_2p5()
                                .rounded(px(10.))
                                .bg(surface)
                                .hover(|s| s.bg(theme::bg_card_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_3()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.start_wave_full(
                                        seeds.clone(),
                                        name.clone(),
                                        Some(sub.clone()),
                                        cov.clone(),
                                        cx,
                                    );
                                }))
                                .child(if let Some(ref url) = rw.cover_url {
                                    self.cover_img(Some(url.clone()), 48.0, 7.0)
                                } else {
                                    div()
                                        .size(self.spx(48.))
                                        .flex_shrink_0()
                                        .rounded(px(7.))
                                        .bg(surface_2)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icon(Icon::Wave, self.s(18.0), theme::text_secondary()))
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::white())
                                                .child(rw.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_xs()
                                                .text_color(theme::text_secondary())
                                                .child(rw.subtitle.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("rw_save_{ri}")))
                                        .p_1p5()
                                        .rounded(px(6.))
                                        .hover(|s| s.bg(rgba(0xffffff18)))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.open_input_modal(
                                                InputModal::SaveWavePreset {
                                                    seeds: save_seeds.clone(),
                                                    subtitle: save_sub.clone(),
                                                    cover_url: save_cov.clone(),
                                                    capture_live_session: false,
                                                },
                                                save_name.clone(),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(icon(
                                            if already_saved {
                                                Icon::StarFilled
                                            } else {
                                                Icon::Star
                                            },
                                            self.s(14.0),
                                            if already_saved {
                                                accent
                                            } else {
                                                theme::text_muted()
                                            },
                                        )),
                                ),
                        );
                    }
                }
            }
        }

        div().flex().flex_col().gap_3().child(header).child(grid)
    }

    fn render_wave_catalog_block(&self, center_w: f32, cx: &mut Context<Self>) -> gpui::Div {
        let accent = theme::accent_gold();
        let ink = theme::text_on_accent();
        let surface = theme::bg_card();
        let surface_2 = theme::bg_chip();
        let recessed = theme::bg_recessed();
        let total = self.rotor_stations.len();
        let search_focused = self.active_field == ActiveField::WaveStationSearch;
        let query = self.wave_station_search.trim().to_lowercase();

        let tabs: &[(&str, WaveCatalogTab)] = &[
            ("Для тебя", WaveCatalogTab::Dashboard),
            ("Нейромузыка", WaveCatalogTab::Generative),
            ("Микрожанры", WaveCatalogTab::MicroGenres),
            ("Жанры", WaveCatalogTab::Genres),
            ("Настроение", WaveCatalogTab::Moods),
            ("Занятия", WaveCatalogTab::Activities),
            ("Эпохи", WaveCatalogTab::Epochs),
            ("Языки", WaveCatalogTab::Languages),
            ("Личное", WaveCatalogTab::Personal),
            ("Миксы", WaveCatalogTab::Mixes),
        ];

        let active_tab = self.wave_catalog_tab;

        let mut tab_row = div().flex().flex_wrap().items_center().gap_4();
        for (ti, (label, tab)) in tabs.iter().enumerate() {
            let active = query.is_empty() && active_tab == *tab;
            let t = *tab;
            tab_row = tab_row.child(self.render_underline_tab(
                SharedString::from(format!("wcat_tab_{ti}")),
                (*label).to_string(),
                active,
                accent,
                move |this, cx| {
                    this.wave_catalog_tab = t;
                    this.wave_station_search.clear();
                    if this.active_field == ActiveField::WaveStationSearch {
                        this.active_field = ActiveField::None;
                    }
                    cx.notify();
                },
                cx,
            ));
        }

        let search_bar = div()
            .id("wave_station_search_box")
            .w(px(268.))
            .max_w_full()
            .px_3()
            .py_1p5()
            .rounded(px(8.))
            .bg(recessed)
            .when(search_focused, |d| {
                d.border_1().border_color(theme::with_alpha(accent, 0.55))
            })
            .cursor_text()
            .flex()
            .items_center()
            .gap_2()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.active_field = ActiveField::WaveStationSearch;
                    this.input_select_all = false;
                    this.focus_handle.focus(window, cx);
                    cx.notify();
                }),
            )
            .child(icon(Icon::Search, 13.0, theme::text_muted()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(if self.wave_station_search.is_empty() {
                        theme::text_muted()
                    } else {
                        theme::white()
                    })
                    .child(if self.wave_station_search.is_empty() {
                        if search_focused {
                            "Шугейз, 90-е, постпанк...|".to_string()
                        } else {
                            format!("Поиск по {} станциям...", total.max(700))
                        }
                    } else if search_focused {
                        format!("{}|", self.wave_station_search)
                    } else {
                        self.wave_station_search.clone()
                    }),
            )
            .when(!self.wave_station_search.is_empty(), |d| {
                d.child(
                    div()
                        .id("wave_station_search_clear")
                        .p_0p5()
                        .rounded(px(5.))
                        .hover(|s| s.bg(rgba(0xffffff1a)))
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.wave_station_search.clear();
                            this.input_select_all = false;
                            cx.notify();
                        }))
                        .child(icon(Icon::Close, 11.0, theme::text_secondary())),
                )
            });

        // Responsive column count for station tiles (4 on desktop, 3 on medium, 2 on narrow, 1 on ultra-narrow)
        let cols: usize = if center_w >= self.s(820.0) {
            4
        } else if center_w >= self.s(580.0) {
            3
        } else if center_w >= self.s(360.0) {
            2
        } else {
            1
        };

        let render_neuro_row = |prefix: &'static str, cx: &mut Context<Self>| -> gpui::Div {
            let gen_cards: &[(&str, &str, &str, u32)] = &[
                (
                    "generative:focus",
                    "Вдохновение",
                    "Фокус, код и глубокая работа",
                    0xd9923b26,
                ),
                (
                    "generative:relax",
                    "Спокойствие",
                    "Мягкий эмбиент без слов",
                    0x4d8cc922,
                ),
                (
                    "generative:energy",
                    "Бодрость",
                    "Ритмичный фон для тонуса",
                    0x9e5ed622,
                ),
                (
                    "generative:lucky",
                    "Мне повезёт!",
                    "Поток-эксперимент на лету",
                    0xcc3d6622,
                ),
            ];
            let mut row = div().flex().flex_wrap().gap_3();
            for (gi, (sid, title, desc, tone_rgba)) in gen_cards.iter().enumerate() {
                let sid_s = (*sid).to_string();
                let active = self.ui.wave_generative_active
                    && self.ui.wave_seeds.first().map(|s| s.as_str()) == Some(*sid);
                row = row.child(
                    div()
                        .id(SharedString::from(format!("{prefix}_{gi}")))
                        .flex_1()
                        .min_w(px(self.s(185.0).min((center_w - self.s(96.0)).max(0.0))))
                        .max_w_full()
                        .min_h(self.spx(90.))
                        .p_3p5()
                        .rounded(px(10.))
                        .bg(linear_gradient(
                            165.0,
                            linear_color_stop(surface, 0.0),
                            linear_color_stop(rgba(*tone_rgba), 1.0),
                        ))
                        .when(active, |d| {
                            d.border_1().border_color(theme::with_alpha(accent, 0.55))
                        })
                        .hover(|s| s.bg(theme::bg_card_hover()))
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .justify_between()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let c = this.core.clone();
                            let s = sid_s.clone();
                            this.active_wave_preset_id = None;
                            this.active_wave_seeds = vec![s.clone()];
                            this.show_toast(format!("Подключаю поток «{title}»..."));
                            this.rt
                                .spawn(async move { c.start_generative_stream(s).await });
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::white())
                                        .child(*title),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(if active {
                                            accent
                                        } else {
                                            theme::text_muted()
                                        })
                                        .child(if active { "В ЭФИРЕ" } else { "LIVE" }),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_secondary())
                                .child(*desc),
                        ),
                );
            }
            row
        };

        let render_station_grid =
            |stations: &[&RotorStationItem], prefix: &'static str, cx: &mut Context<Self>| -> gpui::Div {
                let mut rows_col = div().flex().flex_col().gap_2p5();
                for (row_i, chunk) in stations.chunks(cols).enumerate() {
                    let mut row = div().flex().gap_2p5();
                    for (ci, st) in chunk.iter().enumerate() {
                        let idx = row_i * cols + ci;
                        let seed = st.seed();
                        let name = st.station.name.clone();
                        let cat_lbl = station_category_label(&st.station.id.item_type);
                        let in_mix = self.selected_wave_seeds.contains(&seed);
                        let seed_play = seed.clone();
                        let name_play = name.clone();
                        let seed_add = seed.clone();

                        row = row.child(
                            div()
                                .id(SharedString::from(format!("{prefix}_{idx}")))
                                .flex_1()
                                .min_w_0()
                                .px_3p5()
                                .py_2p5()
                                .rounded(px(9.))
                                .bg(if in_mix { surface_2 } else { surface })
                                .hover(|s| s.bg(theme::bg_card_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.start_wave_full(
                                        vec![seed_play.clone()],
                                        name_play.clone(),
                                        Some(name_play.clone()),
                                        None,
                                        cx,
                                    );
                                }))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if in_mix {
                                                    accent
                                                } else {
                                                    theme::white()
                                                })
                                                .child(name),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(10.5))
                                                .text_color(theme::text_muted())
                                                .child(cat_lbl),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("{prefix}_add_{idx}")))
                                        .size(px(24.))
                                        .flex_shrink_0()
                                        .rounded(px(6.))
                                        .bg(if in_mix {
                                            accent
                                        } else {
                                            rgba(0xffffff0d).into()
                                        })
                                        .hover(move |s| {
                                            s.bg(if in_mix {
                                                accent
                                            } else {
                                                rgba(0xffffff1e).into()
                                            })
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            if !this.selected_wave_seeds.remove(&seed_add) {
                                                this.selected_wave_seeds.insert(seed_add.clone());
                                            }
                                            cx.notify();
                                        }))
                                        .child(icon(
                                            if in_mix { Icon::Check } else { Icon::Plus },
                                            11.0,
                                            if in_mix { ink } else { theme::text_secondary() },
                                        )),
                                ),
                        );
                    }
                    // Pad incomplete last row so tiles stay uniform width!
                    for _ in chunk.len()..cols {
                        row = row.child(div().flex_1().min_w_0());
                    }
                    rows_col = rows_col.child(row);
                }
                rows_col
            };

        let body: gpui::Div = if query.is_empty() && active_tab == WaveCatalogTab::Generative {
            let micro_preview: Vec<&RotorStationItem> = self
                .rotor_stations
                .iter()
                .filter(|s| s.station.id.item_type == "micro-genre")
                .take(8)
                .collect();
            let mut wrap = div()
                .flex()
                .flex_col()
                .gap_4()
                .child(render_neuro_row("wgen_main", cx));
            if !micro_preview.is_empty() {
                wrap = wrap
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_secondary())
                            .child("Популярные микрожанры"),
                    )
                    .child(render_station_grid(&micro_preview, "wmicro_prev", cx));
            }
            wrap
        } else {
            let filtered: Vec<&RotorStationItem> = if !query.is_empty() {
                self.rotor_stations
                    .iter()
                    .filter(|it| {
                        it.station.name.to_lowercase().contains(&query)
                            || it.station.id.tag.to_lowercase().contains(&query)
                            || it.station.id.item_type.to_lowercase().contains(&query)
                    })
                    .take(64)
                    .collect()
            } else {
                match active_tab {
                    WaveCatalogTab::Dashboard => {
                        let mut list: Vec<&RotorStationItem> = self
                            .rotor_dashboard
                            .iter()
                            .filter(|s| s.seed() != "user:onyourwave")
                            .collect();
                        // Supplement dashboard with curated personal + top micro-genres so the grid is lush
                        for s in self.rotor_stations.iter().filter(|s| {
                            matches!(
                                s.station.id.item_type.as_str(),
                                "personal" | "mood" | "epoch"
                            )
                        }) {
                            if list.len() >= 8 {
                                break;
                            }
                            if !list.iter().any(|x| x.seed() == s.seed()) {
                                list.push(s);
                            }
                        }
                        list
                    }
                    WaveCatalogTab::MicroGenres => self
                        .rotor_stations
                        .iter()
                        .filter(|s| s.station.id.item_type == "micro-genre")
                        .take(64)
                        .collect(),
                    WaveCatalogTab::Genres => self
                        .rotor_stations
                        .iter()
                        .filter(|s| s.station.id.item_type == "genre")
                        .take(64)
                        .collect(),
                    WaveCatalogTab::Moods => self
                        .rotor_stations
                        .iter()
                        .filter(|s| s.station.id.item_type == "mood")
                        .collect(),
                    WaveCatalogTab::Activities => self
                        .rotor_stations
                        .iter()
                        .filter(|s| s.station.id.item_type == "activity")
                        .collect(),
                    WaveCatalogTab::Epochs => self
                        .rotor_stations
                        .iter()
                        .filter(|s| s.station.id.item_type == "epoch")
                        .collect(),
                    WaveCatalogTab::Languages => self
                        .rotor_stations
                        .iter()
                        .filter(|s| s.station.id.item_type == "local-language")
                        .collect(),
                    WaveCatalogTab::Personal => self
                        .rotor_stations
                        .iter()
                        .filter(|s| s.station.id.item_type == "personal")
                        .collect(),
                    WaveCatalogTab::Mixes => self
                        .rotor_stations
                        .iter()
                        .filter(|s| {
                            s.station.id.item_type.starts_with("mix-by-")
                                || s.station.id.item_type == "tempo"
                                || s.station.id.item_type == "editorial"
                                || s.station.id.item_type == "author"
                        })
                        .take(64)
                        .collect(),
                    WaveCatalogTab::Generative => Vec::new(),
                }
            };

            let mut section = div().flex().flex_col().gap_4();
            if filtered.is_empty() {
                section = section.child(
                    div()
                        .py_4()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(if !self.rotor_catalog_loaded {
                            "Загружаю станции..."
                        } else {
                            "Ничего не найдено — попробуй другой запрос"
                        }),
                );
            } else {
                section = section.child(render_station_grid(&filtered, "wst", cx));
            }

            // Show Neuromusic live strip cleanly below Dashboard ("Для тебя") when not searching
            if query.is_empty() && active_tab == WaveCatalogTab::Dashboard {
                section = section
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .pt_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text_secondary())
                                    .child("Нейромузыка"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child("Бесконечные генеративные потоки"),
                            ),
                    )
                    .child(render_neuro_row("wgen_quick", cx));
            }

            section
        };

        div()
            .p_5()
            .rounded(px(self.lg_card_radius(12.0)))
            .bg(surface)
            .flex()
            .flex_col()
            .gap_3p5()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .child("Станции и потоки"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child(format!(
                                        "{} · клик запускает, + добавляет в микс",
                                        total.max(700)
                                    )),
                            ),
                    )
                    .child(search_bar),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(tab_row)
                    .child(div().w_full().h(px(1.)).bg(rgba(0xffffff0d))),
            )
            .child(body)
    }

    /// Official Yandex Music "Моя волна на двоих" (`GET/POST/PUT /wave/rooms`).
    fn render_wave_multivibe_block(
        &self,
        center_w: f32,
        accent: Hsla,
        surface: Hsla,
        surface_2: Hsla,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let ink = theme::text_on_accent();
        let accent_hover = theme::accent_gold_hover();
        let rooms = &self.ui.multivibe_rooms;
        let jam = &self.ui.jam;
        // Available inner width inside the wave page (`px_7` = 56) + section card (`p_5` = 40).
        // Clamp responsive `min_w` hints to `section_inner_w` so `min_width` can never override
        // `max_w_full()` and overflow on ultra-narrow panes.
        let section_inner_w = (center_w - self.s(96.0)).max(0.0);
        let banner_inner_w = (section_inner_w - self.s(24.0) - 2.0).max(0.0);
        let join_input_min_w = self.s(180.0).min(section_inner_w);
        let qr_box_side = self.s(144.0).min(banner_inner_w.max(64.0));
        let qr_desc_min_w = self.s(140.0).min(banner_inner_w);

        let header = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .child("Моя волна на двоих"),
                            )
                            .when(!rooms.is_empty(), |d| {
                                d.child(
                                    div()
                                        .px_1p5()
                                        .py(px(1.))
                                        .rounded(px(5.))
                                        .bg(theme::with_alpha(accent, 0.16))
                                        .text_size(self.spx(10.5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(accent)
                                        .child(rooms.len().to_string()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .max_w_full()
                            .text_xs()
                            .text_color(theme::text_muted())
                            .child("1. Совместный вкус (ссылка Яндекса) · 2. Живой синхрон (код NOCT-…)"),
                    ),
            )
            .child(
                div()
                    .min_w_0()
                    .max_w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("mv_create_btn")
                            .h(self.spx(30.))
                            .flex_shrink_0()
                            .max_w_full()
                            .overflow_hidden()
                            .px_3()
                            .rounded(px(7.))
                            .bg(accent)
                            .hover(move |s| s.bg(accent_hover))
                            .active(|s| s.opacity(0.78))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_toast("Создаю волну на двоих…");
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.create_multivibe_room().await });
                                cx.notify();
                            }))
                            .child(icon(Icon::Plus, self.s(13.0), ink).flex_shrink_0())
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(ink)
                                    .whitespace_nowrap()
                                    .child("Создать на двоих"),
                            ),
                    )
                    .child(
                        div()
                            .id("mv_refresh_btn")
                            .size(self.spx(30.))
                            .flex_shrink_0()
                            .rounded(px(7.))
                            .bg(surface_2)
                            .hover(|s| s.bg(theme::bg_chip_hover()))
                            .active(|s| s.opacity(0.75))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let c = this.core.clone();
                                this.rt.spawn(async move { c.refresh_multivibe_rooms().await });
                                cx.notify();
                            }))
                            .child(icon(Icon::Repeat, self.s(13.0), theme::text_secondary())),
                    ),
            );

        // Join by friend's invite link (`https://music.yandex.ru/multivibe/<uuid>`)
        let join_focused = self.active_field == ActiveField::MultivibeJoin;
        let join_row = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .id("mv_join_input")
                    .flex_1()
                    .min_w(px(join_input_min_w))
                    .max_w_full()
                    .overflow_hidden()
                    .h(self.spx(32.))
                    .px_3()
                    .rounded(px(7.))
                    .bg(theme::bg_input())
                    .border_1()
                    .border_color(if join_focused {
                        accent
                    } else {
                        theme::hairline()
                    })
                    .cursor_text()
                    .flex()
                    .items_center()
                    .gap_2()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.active_field = ActiveField::MultivibeJoin;
                            this.input_select_all = false;
                            this.focus_handle.focus(window, cx);
                            cx.notify();
                        }),
                    )
                    .child(icon(Icon::Link, self.s(13.0), theme::text_muted()).flex_shrink_0())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(if self.multivibe_join_input.is_empty() {
                                theme::text_muted()
                            } else {
                                theme::white()
                            })
                            .child(if self.multivibe_join_input.is_empty() {
                                "Ссылка music.yandex.ru/multivibe/… или код Jam NOCT-XXXX-XXXX".to_string()
                            } else {
                                format!(
                                    "{}{}",
                                    self.multivibe_join_input,
                                    if join_focused { "|" } else { "" }
                                )
                            }),
                    )
                    .when(!self.multivibe_join_input.is_empty(), |d| {
                        d.child(
                            div()
                                .id("mv_join_clear")
                                .flex_shrink_0()
                                .p_0p5()
                                .rounded(px(5.))
                                .hover(|s| s.bg(theme::bg_chip_hover()))
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.multivibe_join_input.clear();
                                    this.input_select_all = false;
                                    cx.notify();
                                }))
                                .child(icon(Icon::Close, self.s(11.0), theme::text_muted())),
                        )
                    }),
            )
            .child(
                div()
                    .id("mv_join_btn")
                    .h(self.spx(32.))
                    .flex_shrink_0()
                    .max_w_full()
                    .overflow_hidden()
                    .px_3()
                    .rounded(px(7.))
                    .bg(surface_2)
                    .hover(|s| s.bg(theme::bg_chip_hover()))
                    .active(|s| s.opacity(0.75))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.submit_multivibe_or_jam_join(cx);
                    }))
                    .child(icon(Icon::Wave, self.s(13.0), accent).flex_shrink_0())
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::white())
                            .whitespace_nowrap()
                            .child("Объединить / Войти"),
                    ),
            );

        // Live Jam sync banner right inside "My Wave for Two" whenever Jam is active
        let jam_banner: Option<gpui::Div> = if jam.role != noctune_core::JamRole::Off {
            let role_lbl = match jam.role {
                noctune_core::JamRole::Host => format!("Jam Хост · участников: {}", jam.peer_count),
                noctune_core::JamRole::Guest => format!("Jam Гость · участников: {}", jam.peer_count),
                noctune_core::JamRole::Off => String::new(),
            };
            let (badge_lbl, badge_col) = match jam.transport {
                noctune_core::JamTransport::HybridP2p => ("Прямая связь", theme::badge_green()),
                noctune_core::JamTransport::HybridNostr => ("По коду", accent),
                noctune_core::JamTransport::LanWs => ("Локальная сеть", theme::text_secondary()),
                noctune_core::JamTransport::Off => ("Jam", theme::text_secondary()),
            };
            let share_code = jam.room_url.clone();
            let copy_code = share_code.clone();
            let status_detail = jam_banner_status_detail(jam);
            Some(
                div()
                    .w_full()
                    .overflow_hidden()
                    .px_3()
                    .py_2()
                    .rounded(px(9.))
                    .bg(theme::with_alpha(badge_col, 0.10))
                    .border_1()
                    .border_color(theme::with_alpha(badge_col, 0.32))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .max_w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .h(self.spx(20.))
                                    .px_2()
                                    .rounded(px(5.))
                                    .bg(theme::with_alpha(badge_col, 0.18))
                                    .flex()
                                    .items_center()
                                    .flex_shrink_0()
                                    .max_w_full()
                                    .overflow_hidden()
                                    .text_size(self.spx(10.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(badge_col)
                                    .whitespace_nowrap()
                                    .child(badge_lbl),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .max_w_full()
                                    .truncate()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::white())
                                    .child(role_lbl),
                            )
                            .when_some(status_detail, |d, detail| {
                                d.child(
                                    div()
                                        .min_w_0()
                                        .max_w_full()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(detail),
                                )
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .max_w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .when(!share_code.is_empty(), |d| {
                                d.child(
                                    div()
                                        .id("mv_jam_copy_code")
                                        .h(self.spx(26.))
                                        .min_w_0()
                                        .max_w_full()
                                        .overflow_hidden()
                                        .px_2p5()
                                        .rounded(px(6.))
                                        .bg(theme::bg_input())
                                        .border_1()
                                        .border_color(theme::hairline())
                                        .hover(|s| s.border_color(accent))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(
                                                gpui::ClipboardItem::new_string(copy_code.clone()),
                                            );
                                            this.show_toast("Код Jam-комнаты скопирован");
                                            cx.notify();
                                        }))
                                        .child(icon(Icon::Link, self.s(11.5), accent).flex_shrink_0())
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .text_xs()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(accent)
                                                .child(share_code),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("mv_jam_qr_btn")
                                        .h(self.spx(26.))
                                        .flex_shrink_0()
                                        .px_2p5()
                                        .rounded(px(6.))
                                        .bg(if self.jam_show_qr {
                                            theme::with_alpha(accent, 0.22)
                                        } else {
                                            theme::bg_input()
                                        })
                                        .border_1()
                                        .border_color(if self.jam_show_qr {
                                            accent
                                        } else {
                                            theme::hairline()
                                        })
                                        .hover(|s| s.border_color(accent))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.jam_show_qr = !this.jam_show_qr;
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::white())
                                                .whitespace_nowrap()
                                                .child("QR"),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .id("mv_jam_stop_btn")
                                    .h(self.spx(26.))
                                    .flex_shrink_0()
                                    .max_w_full()
                                    .overflow_hidden()
                                    .px_2p5()
                                    .rounded(px(6.))
                                    .bg(theme::with_alpha(theme::danger_red(), 0.16))
                                    .hover(|s| s.bg(theme::with_alpha(theme::danger_red(), 0.30)))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.jam_show_qr = false;
                                        this.core.stop_jam();
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Close, self.s(11.0), theme::white()).flex_shrink_0())
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::white())
                                            .whitespace_nowrap()
                                            .child("Стоп Jam"),
                                    ),
                            ),
                    )
                    .when(self.jam_show_qr, |card| {
                        if let Some((side, modules)) =
                            cached_jam_qr_matrix(&jam.room_code, &jam.room_url)
                        {
                            card.child(
                                div()
                                    .w_full()
                                    .pt_2()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .w(px(qr_box_side))
                                            .h(px(qr_box_side))
                                            .p(self.spx(8.))
                                            .rounded(px(8.))
                                            .bg(gpui::rgb(0xffffff))
                                            .flex_shrink_0()
                                            .child(super::auth::render_qr_canvas(side, modules)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(qr_desc_min_w))
                                            .max_w_full()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child("Отсканируй в Noctune на телефоне (Jam → Сканировать QR), чтобы мгновенно войти в комнату."),
                                    ),
                            )
                        } else {
                            card
                        }
                    }),
            )
        } else {
            None
        };

        let rooms_body = if rooms.is_empty() {
            div()
                .py_2()
                .text_xs()
                .text_color(theme::text_muted())
                .child(if !self.rotor_catalog_loaded {
                    "Загружаю совместные волны…"
                } else {
                    "Пока нет совместных волн — создай волну и отправь ссылку другу (шаг 1), а затем нажми «Вместе (Jam)» для живого синхрона (шаг 2)."
                })
        } else {
            let cols = multivibe_grid_cols(center_w, self.ui_scale, rooms.len());
            let mut rows_col = div().w_full().flex().flex_col().gap_2p5();
            for (row_i, chunk) in rooms.chunks(cols).enumerate() {
                let mut row = div().w_full().flex().items_stretch().gap_2p5();
                for (ci, room) in chunk.iter().enumerate() {
                    let ri = row_i * cols + ci;
                    let title = room.display_name();
                    let ready = room.is_ready();
                    let seeds = room.seeds().to_vec();
                    let is_this_room_active = self.ui.wave_active
                        && !self.ui.wave_generative_active
                        && !seeds.is_empty()
                        && self.ui.wave_seeds.len() == seeds.len()
                        && seeds.iter().all(|s| self.ui.wave_seeds.contains(s));
                    let is_playing_this = is_this_room_active && self.ui.is_playing;
                    let avatars = room.avatar_urls(100);
                    let first_av = avatars.first().cloned();
                    let second_av = avatars.get(1).cloned();
                    let status_txt = if is_playing_this {
                        "Сейчас играет".to_string()
                    } else if ready {
                        "Волна на двоих · готова".to_string()
                    } else {
                        "Ожидает друга — отправь ссылку".to_string()
                    };

                    let av_stack = div()
                        .flex()
                        .items_center()
                        .flex_shrink_0()
                        .child(
                            div()
                                .size(self.spx(36.))
                                .rounded_full()
                                .overflow_hidden()
                                .border_2()
                                .border_color(surface)
                                .bg(theme::with_alpha(accent, 0.16))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(if first_av.is_some() {
                                    self.cover_img(first_av.clone(), 34.0, 17.0).into_any_element()
                                } else {
                                    icon(Icon::Artist, self.s(15.0), accent).into_any_element()
                                }),
                        )
                        .child(
                            div()
                                .ml(self.spx(-10.))
                                .size(self.spx(36.))
                                .rounded_full()
                                .overflow_hidden()
                                .border_2()
                                .border_color(surface)
                                .bg(theme::bg_chip())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(if second_av.is_some() {
                                    self.cover_img(second_av, 34.0, 17.0).into_any_element()
                                } else {
                                    icon(Icon::Plus, self.s(13.0), theme::text_muted())
                                        .into_any_element()
                                }),
                        );

                    let invite_url = room.invite_url();
                    let room_id_rename = room.id.clone();
                    let room_title_rename = title.clone();
                    let room_id_exit = room.id.clone();
                    let room_title_exit = title.clone();
                    let confirming_exit =
                        self.confirm_exit_multivibe.as_deref() == Some(room.id.as_str());
                    let play_title = title.clone();
                    let play_seeds = seeds.clone();
                    let play_cov = first_av.clone();
                    let jam_title = title.clone();
                    let jam_seeds = seeds.clone();
                    let jam_cov = first_av;

                    let primary_actions = if ready {
                        Some(
                            div()
                                .min_w_0()
                                .max_w_full()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("mv_play_{ri}")))
                                        .h(self.spx(28.))
                                        .flex_shrink_0()
                                        .max_w_full()
                                        .overflow_hidden()
                                        .px_2p5()
                                        .rounded(px(7.))
                                        .bg(accent)
                                        .hover(move |s| s.bg(accent_hover))
                                        .active(|s| s.opacity(0.78))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if is_this_room_active {
                                                this.core.toggle_play_pause();
                                                cx.notify();
                                            } else {
                                                this.start_wave_full(
                                                    play_seeds.clone(),
                                                    play_title.clone(),
                                                    Some("Моя волна на двоих".into()),
                                                    play_cov.clone(),
                                                    cx,
                                                );
                                            }
                                        }))
                                        .child(
                                            icon(
                                                if is_playing_this {
                                                    Icon::Pause
                                                } else {
                                                    Icon::Play
                                                },
                                                self.s(11.0),
                                                ink,
                                            )
                                            .flex_shrink_0(),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(ink)
                                                .whitespace_nowrap()
                                                .child(if is_playing_this {
                                                    "Пауза"
                                                } else {
                                                    "Слушать"
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("mv_jam_{ri}")))
                                        .h(self.spx(28.))
                                        .flex_shrink_0()
                                        .max_w_full()
                                        .overflow_hidden()
                                        .px_2p5()
                                        .rounded(px(7.))
                                        .bg(theme::with_alpha(accent, 0.16))
                                        .border_1()
                                        .border_color(theme::with_alpha(accent, 0.36))
                                        .hover(|s| s.bg(theme::with_alpha(accent, 0.26)))
                                        .active(|s| s.opacity(0.78))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            // Auto-enable Noctune Jam if disabled so 1-click "Вместе" just works.
                                            if !this.ui.settings.modules.jam_enabled {
                                                this.ui.settings.modules.jam_enabled = true;
                                                this.core.mutate_modules(|m| m.jam_enabled = true);
                                            }
                                            let existing_code = (this.ui.jam.role
                                                == noctune_core::JamRole::Host
                                                && !this.ui.jam.room_url.is_empty())
                                            .then(|| this.ui.jam.room_url.clone());
                                            if is_this_room_active {
                                                if !is_playing_this {
                                                    this.core.play();
                                                }
                                                let code = existing_code
                                                    .or_else(|| this.core.start_jam_host());
                                                if let Some(code) = code {
                                                    cx.write_to_clipboard(
                                                        gpui::ClipboardItem::new_string(
                                                            code.clone(),
                                                        ),
                                                    );
                                                    this.show_toast(format!(
                                                        "Волна + Jam! Код {code} скопирован — отправь другу"
                                                    ));
                                                }
                                                cx.notify();
                                            } else {
                                                let seeds = jam_seeds.clone();
                                                let title = jam_title.clone();
                                                let cov = jam_cov.clone();
                                                this.close_all_popovers();
                                                this.active_wave_preset_id = None;
                                                this.active_wave_seeds = seeds.clone();
                                                this.active_wave_title = title.clone();
                                                this.active_wave_subtitle =
                                                    "Моя волна на двоих".into();
                                                this.active_wave_cover = cov.clone();
                                                let rec_title = title.clone();
                                                let rec_seeds = seeds.clone();
                                                this.core.mutate_settings(|s| {
                                                    s.record_recent_wave(
                                                        rec_title,
                                                        rec_seeds,
                                                        "Моя волна на двоих".into(),
                                                        cov,
                                                    );
                                                });
                                                this.show_toast(format!(
                                                    "Запускаю «{title}» и Jam…"
                                                ));
                                                let c = this.core.clone();
                                                let task = this.rt.spawn(async move {
                                                    c.start_wave(seeds, title).await;
                                                    if let Some(code) = existing_code {
                                                        Some(code)
                                                    } else {
                                                        c.start_jam_host()
                                                    }
                                                });
                                                cx.spawn(async move |this, cx| {
                                                    let result = task.await;
                                                    let _ = this.update(cx, |this, cx| {
                                                        match result {
                                                            Ok(Some(code)) => {
                                                                cx.write_to_clipboard(
                                                                    gpui::ClipboardItem::new_string(
                                                                        code.clone(),
                                                                    ),
                                                                );
                                                                this.show_toast(format!(
                                                                    "Волна + Jam! Код {code} скопирован — отправь другу"
                                                                ));
                                                            }
                                                            Ok(None) => {
                                                                // `core.start_jam_host()` already emitted a detailed error toast.
                                                            }
                                                            Err(_) => {
                                                                this.show_toast(
                                                                    "Не удалось запустить Jam-комнату",
                                                                );
                                                            }
                                                        }
                                                        cx.notify();
                                                    });
                                                })
                                                .detach();
                                                cx.notify();
                                            }
                                        }))
                                        .child(icon(Icon::Wave, self.s(11.5), accent).flex_shrink_0())
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(accent)
                                                .whitespace_nowrap()
                                                .child("Вместе (Jam)"),
                                        ),
                                ),
                        )
                    } else {
                        None
                    };

                    let util_actions = div()
                        .min_w_0()
                        .max_w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .flex_shrink_0()
                        .child(
                            div()
                                .id(SharedString::from(format!("mv_copy_{ri}")))
                                .size(self.spx(28.))
                                .flex_shrink_0()
                                .rounded(px(7.))
                                .bg(surface_2)
                                .hover(|s| s.bg(theme::bg_chip_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        invite_url.clone(),
                                    ));
                                    this.show_toast("Ссылка на волну скопирована");
                                    cx.notify();
                                }))
                                .child(icon(Icon::Link, self.s(12.5), theme::text_secondary())),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("mv_ren_{ri}")))
                                .size(self.spx(28.))
                                .flex_shrink_0()
                                .rounded(px(7.))
                                .bg(surface_2)
                                .hover(|s| s.bg(theme::bg_chip_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_input_modal(
                                        InputModal::RenameMultivibeRoom {
                                            room_id: room_id_rename.clone(),
                                        },
                                        room_title_rename.clone(),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(icon(Icon::Edit, self.s(12.5), theme::text_secondary())),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("mv_exit_{ri}")))
                                .h(self.spx(28.))
                                .flex_shrink_0()
                                .max_w_full()
                                .overflow_hidden()
                                .when(confirming_exit, |d| d.px_2p5().bg(theme::danger_red()))
                                .when(!confirming_exit, |d| {
                                    d.w(self.spx(28.))
                                        .bg(theme::with_alpha(theme::danger_red(), 0.14))
                                })
                                .rounded(px(7.))
                                .hover(move |s| {
                                    s.bg(if confirming_exit {
                                        theme::danger_red()
                                    } else {
                                        theme::with_alpha(theme::danger_red(), 0.28)
                                    })
                                })
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.confirm_exit_multivibe.as_deref()
                                        == Some(room_id_exit.as_str())
                                    {
                                        this.confirm_exit_multivibe = None;
                                        let c = this.core.clone();
                                        let rid = room_id_exit.clone();
                                        this.rt
                                            .spawn(async move { c.exit_multivibe_room(rid).await });
                                    } else {
                                        this.confirm_exit_multivibe = Some(room_id_exit.clone());
                                        this.show_toast(format!(
                                            "Нажми «Точно?» ещё раз, чтобы выйти из «{room_title_exit}»"
                                        ));
                                    }
                                    cx.notify();
                                }))
                                .child(if confirming_exit {
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::white())
                                        .whitespace_nowrap()
                                        .child("Точно?")
                                        .into_any_element()
                                } else {
                                    icon(Icon::Trash, self.s(12.0), theme::white()).into_any_element()
                                }),
                        );

                    let has_primary = primary_actions.is_some();
                    let card_actions = div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .when(has_primary, |d| d.justify_between())
                        .when(!has_primary, |d| d.justify_end())
                        .gap_1p5()
                        .when_some(primary_actions, |d, primary| d.child(primary))
                        .child(util_actions);

                    row = row.child(
                        div()
                            .id(SharedString::from(format!("mv_card_{ri}")))
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .p_3()
                            .rounded(px(self.lg_card_cover_radius(10.0)))
                            .bg(theme::bg_recessed())
                            .border_1()
                            .border_color(if is_playing_this {
                                theme::with_alpha(accent, 0.45)
                            } else {
                                theme::hairline()
                            })
                            .flex()
                            .flex_col()
                            .justify_between()
                            .gap_2p5()
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap_2p5()
                                    .child(av_stack)
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::white())
                                                    .child(title),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_xs()
                                                    .text_color(if is_playing_this {
                                                        accent
                                                    } else {
                                                        theme::text_muted()
                                                    })
                                                    .child(status_txt),
                                            ),
                                    ),
                            )
                            .child(card_actions),
                    );
                }
                for _ in chunk.len()..cols {
                    row = row.child(div().flex_1().min_w_0());
                }
                rows_col = rows_col.child(row);
            }
            rows_col
        };

        div()
            .w_full()
            .overflow_hidden()
            .p_5()
            .rounded(px(self.lg_card_radius(12.0)))
            .bg(surface)
            .flex()
            .flex_col()
            .gap_3()
            .child(header)
            .when_some(jam_banner, |d, b| d.child(b))
            .child(join_row)
            .child(rooms_body)
    }

    pub(super) fn submit_multivibe_or_jam_join(&mut self, cx: &mut Context<Self>) {
        let raw = self.multivibe_join_input.trim().to_string();
        if raw.is_empty() {
            self.show_toast("Вставь ссылку music.yandex.ru/multivibe/… или код Jam NOCT-XXXX-XXXX");
            cx.notify();
            return;
        }

        let upper = raw.to_ascii_uppercase();
        let is_ws = upper.starts_with("WS://") || upper.starts_with("WSS://");
        let is_jam_prefix = upper.starts_with("NOCT-")
            || upper.starts_with("NOCT ")
            || upper.starts_with("NOCTUNE://");
        if is_ws || is_jam_prefix {
            if is_ws && raw.len() <= 6 {
                self.show_toast("Укажи полный адрес локальной Jam-комнаты (ws://…)");
                cx.notify();
                return;
            }
            if is_jam_prefix && !is_valid_jam_code(&raw) {
                self.show_toast("Проверь код Jam-комнаты (формат NOCT-XXXX-XXXX)");
                cx.notify();
                return;
            }
            self.multivibe_join_input.clear();
            self.active_field = ActiveField::None;
            if !self.ui.settings.modules.jam_enabled {
                self.ui.settings.modules.jam_enabled = true;
                self.core.mutate_modules(|m| m.jam_enabled = true);
            }
            self.core.join_jam_room(raw);
            cx.notify();
            return;
        }

        if noctune_api::parse_multivibe_room_id(&raw).is_none() {
            self.show_toast(
                "Вставь ссылку вида https://music.yandex.ru/multivibe/… или код Jam NOCT-XXXX-XXXX",
            );
            cx.notify();
            return;
        }

        self.multivibe_join_input.clear();
        self.active_field = ActiveField::None;
        let c = self.core.clone();
        self.rt
            .spawn(async move { c.enter_multivibe_room(raw).await });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use noctune_core::{JamRole, JamSnapshot, JamTransport};

    #[test]
    fn multivibe_grid_cols_prevents_cramped_four_column_cards_on_desktop() {
        // Standard 1024-1300px center pane with 4 rooms prefers a balanced 2×2 grid
        assert_eq!(multivibe_grid_cols(1024.0, 1.0, 4), 2);
        assert_eq!(multivibe_grid_cols(1200.0, 1.0, 4), 2);
        assert_eq!(multivibe_grid_cols(1300.0, 1.0, 4), 2);
        // Screenshot 2 exact geometry (~1680px center pane at 1.30x scale): 4 cols would overflow,
        // so it switches cleanly to a 2×2 grid (~771px cards).
        assert_eq!(multivibe_grid_cols(1680.0, 1.30, 4), 2);
        // Ultrawide pane with ample room per card (>= 360px * scale each) allows 4 columns
        assert_eq!(multivibe_grid_cols(1600.0, 1.0, 4), 4);
        assert_eq!(multivibe_grid_cols(2050.0, 1.30, 4), 4);
        // Narrow pane collapses cleanly to 1 column
        assert_eq!(multivibe_grid_cols(560.0, 1.0, 4), 1);
        assert_eq!(multivibe_grid_cols(360.0, 1.0, 4), 1);
        assert_eq!(multivibe_grid_cols(260.0, 1.50, 4), 1);
        // Non-finite or zero widths fail safe to 1 column
        assert_eq!(multivibe_grid_cols(f32::NAN, 1.0, 4), 1);
        assert_eq!(multivibe_grid_cols(1200.0, f32::NAN, 4), 2);
        assert_eq!(multivibe_grid_cols(0.0, 1.0, 4), 1);
        // 3 rooms on 1200px uses 3 columns; 1 or 0 rooms always uses 1 column
        assert_eq!(multivibe_grid_cols(1200.0, 1.0, 3), 3);
        assert_eq!(multivibe_grid_cols(1600.0, 1.0, 1), 1);
        assert_eq!(multivibe_grid_cols(1600.0, 1.0, 0), 1);
        // Higher UI scale reduces column count proportionally
        assert_eq!(multivibe_grid_cols(1600.0, 1.25, 4), 2);
        assert_eq!(multivibe_grid_cols(900.0, 1.50, 4), 1);
        // Compact 0.75x scale allows 4 columns once >= 1170px center width
        assert_eq!(multivibe_grid_cols(1200.0, 0.75, 4), 4);

        // Invariant sweep: whenever cols > 1, every card is guaranteed >= 360 * scale wide.
        for scale_pct in (75..=150).step_by(5) {
            let scale = scale_pct as f32 / 100.0;
            for cw in (260..=2400).step_by(20) {
                let center_w = cw as f32;
                for rooms in 1..=6 {
                    let cols = multivibe_grid_cols(center_w, scale, rooms);
                    assert!((1..=rooms.min(4)).contains(&cols));
                    if cols > 1 {
                        let avail_w = (center_w - 96.0 * scale).max(0.0);
                        let gap = 10.0 * scale;
                        let card_w = (avail_w - gap * (cols as f32 - 1.0)) / cols as f32;
                        assert!(
                            card_w + 0.01 >= 360.0 * scale,
                            "card_w={card_w:.1} < min {} at center_w={center_w}, scale={scale}, rooms={rooms}, cols={cols}",
                            360.0 * scale
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn jam_banner_status_detail_removes_tautology_but_keeps_useful_diagnostics() {
        // Exact screenshot case: badge "Прямая связь" + "Jam Хост · участников: 1" + "Прямое соединение (1)"
        let host_all_p2p = JamSnapshot {
            role: JamRole::Host,
            transport: JamTransport::HybridP2p,
            peer_count: 1,
            p2p_peers: 1,
            status: "Прямое соединение (1)".to_string(),
            ..Default::default()
        };
        assert_eq!(jam_banner_status_detail(&host_all_p2p), None);

        // Partial P2P host keeps a concise non-redundant ratio
        let host_partial_p2p = JamSnapshot {
            role: JamRole::Host,
            transport: JamTransport::HybridP2p,
            peer_count: 3,
            p2p_peers: 1,
            status: "Прямое соединение (1)".to_string(),
            ..Default::default()
        };
        assert_eq!(
            jam_banner_status_detail(&host_partial_p2p),
            Some("напрямую: 1/3".to_string())
        );

        // Host with count + latency keeps both partial ratio and RTT without repeating "Прямое соединение"
        let host_partial_rtt = JamSnapshot {
            role: JamRole::Host,
            transport: JamTransport::HybridP2p,
            peer_count: 3,
            p2p_peers: 2,
            status: "Прямое соединение (2) · 14 мс".to_string(),
            ..Default::default()
        };
        assert_eq!(
            jam_banner_status_detail(&host_partial_rtt),
            Some("напрямую: 2/3 · 14 мс".to_string())
        );

        // Guest P2P with RTT keeps only latency, drops redundant "Прямое соединение"
        let guest_p2p_rtt = JamSnapshot {
            role: JamRole::Guest,
            transport: JamTransport::HybridP2p,
            peer_count: 1,
            p2p_peers: 1,
            status: "Прямое соединение · 18 мс".to_string(),
            ..Default::default()
        };
        assert_eq!(
            jam_banner_status_detail(&guest_p2p_rtt),
            Some("18 мс".to_string())
        );

        // Guest P2P without RTT drops redundant phrase completely
        let guest_p2p_plain = JamSnapshot {
            role: JamRole::Guest,
            transport: JamTransport::HybridP2p,
            peer_count: 1,
            p2p_peers: 1,
            status: "Прямое соединение".to_string(),
            ..Default::default()
        };
        assert_eq!(jam_banner_status_detail(&guest_p2p_plain), None);

        // Guest via relay keeps useful path info
        let guest_relay = JamSnapshot {
            role: JamRole::Guest,
            transport: JamTransport::HybridP2p,
            peer_count: 1,
            p2p_peers: 1,
            status: "Через сервер · 42 мс".to_string(),
            ..Default::default()
        };
        assert_eq!(
            jam_banner_status_detail(&guest_relay),
            Some("Через сервер · 42 мс".to_string())
        );

        // LAN strips redundant "Локальная сеть · " prefix while preserving host:port
        let lan_host = JamSnapshot {
            role: JamRole::Host,
            transport: JamTransport::LanWs,
            peer_count: 2,
            status: "Локальная сеть · 192.168.1.10:9876".to_string(),
            ..Default::default()
        };
        assert_eq!(
            jam_banner_status_detail(&lan_host),
            Some("192.168.1.10:9876".to_string())
        );

        let lan_plain = JamSnapshot {
            role: JamRole::Host,
            transport: JamTransport::LanWs,
            peer_count: 1,
            status: "Локальная сеть".to_string(),
            ..Default::default()
        };
        assert_eq!(jam_banner_status_detail(&lan_plain), None);

        // Nostr keeps status intact
        let nostr_host = JamSnapshot {
            role: JamRole::Host,
            transport: JamTransport::HybridNostr,
            peer_count: 0,
            status: "Комната готова".to_string(),
            ..Default::default()
        };
        assert_eq!(
            jam_banner_status_detail(&nostr_host),
            Some("Комната готова".to_string())
        );
    }

    #[test]
    fn yt_wave_card_and_tile_layouts_never_overflow_at_any_ui_scale() {
        for scale_pct in (75..=150).step_by(5) {
            let scale = scale_pct as f32 / 100.0;
            let card_chrome = 20.0 * scale + 2.0;
            let card_gap = 14.0 * scale;
            let tile_gap = 10.0 * scale;

            for cw in (260..=2400).step_by(20) {
                let center_w = cw as f32;
                let avail_w = (center_w - 56.0 * scale).max(0.0);

                let (cols, card_w, cover_unscaled) = yt_wave_card_layout(center_w, scale);
                assert!((1..=6).contains(&cols));
                assert!(
                    card_w <= avail_w + 0.01,
                    "card overflows narrow viewport: card_w={card_w:.2} > avail_w={avail_w:.2} (cw={center_w}, scale={scale})"
                );
                let rendered_cover = cover_unscaled * scale;
                assert!(
                    rendered_cover + card_chrome <= card_w + 0.01,
                    "cover overflows card: rendered_cover={rendered_cover:.2} + chrome={card_chrome:.2} > card_w={card_w:.2} (cw={center_w}, scale={scale})"
                );
                if cols > 1 {
                    let row_w = cols as f32 * card_w + (cols as f32 - 1.0) * card_gap;
                    assert!(
                        row_w <= avail_w + 0.01,
                        "card row overflows viewport: row_w={row_w:.2} > avail_w={avail_w:.2} (cw={center_w}, scale={scale}, cols={cols})"
                    );
                }

                let (t_cols, tile_w) = yt_wave_tile_layout(center_w, scale);
                assert!((1..=5).contains(&t_cols));
                assert!(
                    tile_w <= avail_w + 0.01,
                    "tile overflows narrow viewport: tile_w={tile_w:.2} > avail_w={avail_w:.2} (cw={center_w}, scale={scale})"
                );
                if t_cols > 1 {
                    let t_row_w = t_cols as f32 * tile_w + (t_cols as f32 - 1.0) * tile_gap;
                    assert!(
                        t_row_w <= avail_w + 0.01,
                        "tile row overflows viewport: t_row_w={t_row_w:.2} > avail_w={avail_w:.2} (cw={center_w}, scale={scale}, cols={t_cols})"
                    );
                }
            }
        }
    }

    #[test]
    fn mood_energy_seeds_to_grid_preserves_2d_corners() {
        assert_eq!(mood_energy_seeds_to_grid([]), (2, 2));
        assert_eq!(
            mood_energy_seeds_to_grid(["settingMoodEnergy:active"]),
            (3, 4)
        );
        assert_eq!(mood_energy_seeds_to_grid(["moodEnergy:fun"]), (4, 3));
        assert_eq!(
            mood_energy_seeds_to_grid(["settingMoodEnergy:active", "settingMoodEnergy:fun"]),
            (4, 4)
        );
        assert_eq!(
            mood_energy_seeds_to_grid(["settingMoodEnergy:active", "settingMoodEnergy:sad"]),
            (1, 4)
        );
        assert_eq!(
            mood_energy_seeds_to_grid(["settingMoodEnergy:calm", "settingMoodEnergy:fun"]),
            (4, 1)
        );
        assert_eq!(
            mood_energy_seeds_to_grid(["settingMoodEnergy:calm", "settingMoodEnergy:sad"]),
            (1, 1)
        );
    }

    #[test]
    fn is_valid_jam_code_rejects_short_inputs() {
        assert!(is_valid_jam_code("NOCT-7K4M-9P2X"));
        assert!(is_valid_jam_code("noct 7k4m 9p2x"));
        assert!(is_valid_jam_code("noctune://7k4m9p2x"));
        assert!(!is_valid_jam_code("NOCT-"));
        assert!(!is_valid_jam_code("NOCT-1234"));
        assert!(!is_valid_jam_code("noctune://abc"));
    }
}
