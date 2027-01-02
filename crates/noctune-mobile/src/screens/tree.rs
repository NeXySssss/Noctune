//! Seasonal artist radio. The desktop and mobile views share the ranked artists in PlayerCore.
use crate::runtime;
use crate::state::{MobileState, UiAction};
use crate::widgets::{lists::visible_cover, tapped, tint};
use makepad_widgets::*;
use noctune_core::{HolidayTreeArtist, JamRole};

pub(crate) const SLOTS: usize = 6;
const BALLS: [&[LiveId]; SLOTS] = [
    ids!(tree_ball_0),
    ids!(tree_ball_1),
    ids!(tree_ball_2),
    ids!(tree_ball_3),
    ids!(tree_ball_4),
    ids!(tree_ball_5),
];

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    let Bauble = View{
        width: 48 height: 48 flow: Overlay align: Center
        rim := RoundedView{
            width: 46 height: 46 flow: Overlay align: Center
            draw_bg.border_radius: 11.5
            RoundedView{
                width: 42 height: 42 align: Center flow: Overlay
                draw_bg.color: #x172624 draw_bg.border_radius: 10.5
                initials := Label{
                    text: "" padding: 0 draw_text.color: #xf3efe8
                    draw_text.text_style: theme.font_bold{font_size: 9.0}
                }
                fallback_note := View{
                    visible: true width: Fit height: Fit
                    IconArtwork{ width: 16 height: 16 }
                }
                portrait := Image{
                    visible: false width: 42 height: 42 fit: ImageFit.CropToFill
                    draw_bg.border_radius: 10.5
                }
            }
        }
        active := View{
            visible: false width: Fill height: Fill align: Align{x: 1.0 y: 1.0}
            RoundedView{
                width: 18 height: 18 align: Center
                draw_bg.color: #xffd443 draw_bg.border_radius: 4.5
                IconPlayDark{width: 12 height: 12}
            }
        }
        press_pad := TouchPad{radius: 12.0}
    }

    mod.widgets.TreePage = ScrollYView{
        scroll_bars.scroll_bar_y.bounce_at_start: false
        scroll_bars.scroll_bar_y.bounce_at_end: false
        visible: false width: Fill height: Fill flow: Down
        show_bg: true
        draw_bg.color: #x08080a
        tree_scroll_body := View{
            width: Fill height: Fit flow: Down align: Align{x: 0.5}
            padding: Inset{top: 8 bottom: 24}
            View{
                width: Fill height: 48 flow: Right align: Align{y: 0.5}
                tree_back := TabItem{
                    width: 48 height: 48
                    IconBack{}
                    press_pad := TouchPad{a11y_name: "На главную"}
                }
                tree_title := Label{
                    width: Fill padding: 0 text: "Музыкальная ёлка"
                    align: Align{x: 0.5} draw_text.color: #xf3efe8
                    draw_text.text_style: theme.font_bold{font_size: 12.75}
                }
                View{width: 48 height: 1}
            }
            View{width: Fill height: 12}
            View{
                width: 288 height: 276 flow: Overlay align: Center
                Vector{
                    width: 288 height: 276 viewbox: vec4(0 0 288 276)
                    Path{d: "M134 240H154V263Q144 268 134 263Z" fill: #x8a5838 stroke: false}
                    Path{d: "M144 152Q99 200 12 235Q23 255 57 246Q73 263 102 249Q144 270 186 249Q215 263 231 246Q265 255 276 235Q189 200 144 152Z" fill: #x164432 stroke: false}
                    Path{d: "M144 127Q98 178 32 205Q56 226 85 213Q115 228 144 216Q173 228 203 213Q232 226 256 205Q190 178 144 127Z" fill: #x1d5640 stroke: false}
                    Path{d: "M144 101Q110 144 52 172Q69 191 99 180Q144 199 189 180Q219 191 236 172Q178 144 144 101Z" fill: #x22644a stroke: false}
                    Path{d: "M144 78Q117 115 72 142Q92 162 122 149Q144 162 166 149Q196 162 216 142Q171 115 144 78Z" fill: #x2c7556 stroke: false}
                    Path{d: "M144 55Q127 85 92 108Q111 126 144 114Q177 126 196 108Q161 85 144 55Z" fill: #x308361 stroke: false}
                    Path{d: "M144 30Q133 58 112 77Q144 94 176 77Q155 58 144 30Z" fill: #x419e76 stroke: false}
                    Path{d: "M112 77Q144 94 176 77M52 172Q69 191 99 180Q144 199 189 180Q219 191 236 172M12 235Q23 255 57 246Q73 263 102 249Q144 270 186 249Q215 263 231 246Q265 255 276 235" fill: false stroke: #x8dcfb299 stroke_width: 2.0}
                    Path{d: "M98 108Q131 150 202 132M55 175Q149 217 217 155M32 231Q150 215 242 237" fill: false stroke: #xffdc8199 stroke_width: 1.5}
                    Path{d: "M104 113h1M146 133h1M190 133h1M64 178h1M96 188h1M130 192h1M163 185h1M206 163h1M39 230h1M102 225h1M182 227h1M240 236h1" fill: false stroke: #xffffb6 stroke_linecap: "round" stroke_width: 5.0}
                    Path{d: "M70 56L73 63L80 66L73 69L70 76L67 69L60 66L67 63ZM233 85L235 91L241 93L235 95L233 101L231 95L225 93L231 91ZM209 25L211 30L216 32L211 34L209 39L207 34L202 32L207 30Z" fill: #xffd980 stroke: false}
                }
                View{
                    width: Fill height: Fill flow: Down align: Align{x: 0.5}
                    padding: Inset{top: 6}
                    tree_star := TabItem{
                        width: 48 height: 48
                        Vector{
                            width: 48 height: 48 viewbox: vec4(0 0 48 48)
                            Path{d: "M24 0L31 15L48 18L36 30L39 47L24 39L9 47L12 30L0 18L17 15Z" fill: #xffcf32 stroke: false}
                            Path{d: "M24 0L24 25L0 18L17 15ZM24 25L48 18L36 30L39 47Z" fill: #xffe986 stroke: false}
                            Path{d: "M15 25Q18 19 24 25Q30 31 33 25" fill: false stroke: #x372811 stroke_width: 2.6 stroke_linecap: "round"}
                        }
                        press_pad := TouchPad{a11y_name: "Моя волна"}
                    }
                    View{width: 1 height: 18}
                    tree_ball_0 := Bauble{ rim.draw_bg.color: #xf0c24b press_pad.a11y_name: "Артист 1" }
                    View{width: 1 height: 8}
                    View{width: Fit height: 48 flow: Right spacing: 28
                        tree_ball_1 := Bauble{ rim.draw_bg.color: #xd96b78 press_pad.a11y_name: "Артист 2" }
                        tree_ball_2 := Bauble{ rim.draw_bg.color: #x67b9b0 press_pad.a11y_name: "Артист 3" }
                    }
                    View{width: 1 height: 10}
                    View{width: Fit height: 48 flow: Right spacing: 26
                        tree_ball_3 := Bauble{ rim.draw_bg.color: #x9b86d6 press_pad.a11y_name: "Артист 4" }
                        tree_ball_4 := Bauble{ rim.draw_bg.color: #xe2a854 press_pad.a11y_name: "Артист 5" }
                        tree_ball_5 := Bauble{ rim.draw_bg.color: #x6ea4d8 press_pad.a11y_name: "Артист 6" }
                    }
                }
            }
            tree_hint := Label{
                width: Fill padding: Inset{left: 20 right: 20 top: 8 bottom: 12}
                align: Align{x: 0.5} draw_text.color: #xff6b2c
                draw_text.text_style: theme.font_bold{font_size: 9.75}
            }
            tree_names := Label{
                width: Fill padding: Inset{left: 24 right: 24}
                align: Align{x: 0.5} draw_text.color: #x9c9891
                draw_text.text_style: theme.font_regular{font_size: 9.5}
            }
        }
    }
}

fn initials(name: &str) -> String {
    let mut parts = name.split_whitespace();
    let Some(first) = parts.next() else {
        return "♪".into();
    };
    let second = parts
        .next()
        .and_then(|word| word.chars().next())
        .or_else(|| first.chars().nth(1));
    first
        .chars()
        .take(1)
        .chain(second)
        .collect::<String>()
        .to_uppercase()
}

fn portrait(ball: &WidgetRef, cx: &mut Cx, artist: Option<&HolidayTreeArtist>) {
    let path = artist
        .and_then(|a| a.cover_url.as_deref())
        .and_then(visible_cover);
    let image = ball.image(cx, ids!(portrait));
    let loaded = path.is_some_and(|p| image.load_image_file_in_background(cx, &p).is_ok());
    if !loaded {
        image.set_texture(cx, None);
    }
    ball.widget(cx, ids!(portrait)).set_visible(cx, loaded);
}

pub(crate) fn cover_ready(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, url: &str) {
    for (id, artist) in BALLS.iter().zip(&state.tree_artists) {
        if artist.cover_url.as_deref() == Some(url) {
            portrait(&ui.widget(cx, id), cx, Some(artist));
        }
    }
}

pub(crate) fn on_cover_failed(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, urls: &[String]) {
    for (id, artist) in BALLS.iter().zip(&state.tree_artists) {
        if let Some(url) = artist.cover_url.as_deref()
            && urls.iter().any(|failed| failed == url)
        {
            let ball = ui.widget(cx, id);
            ball.image(cx, ids!(portrait)).set_texture(cx, None);
            ball.widget(cx, ids!(portrait)).set_visible(cx, false);
        }
    }
}

pub(crate) fn render(ui: &WidgetRef, cx: &mut Cx, state: &MobileState, loading: bool) {
    let artists = &state.tree_artists;
    let is_yt_only = state.provider_mode.is_youtube_only();
    ui.label(cx, ids!(tree_hint)).set_text(
        cx,
        if loading {
            "Собираем вашу ёлку…"
        } else if artists.is_empty() {
            if is_yt_only {
                "Нажмите звезду для запуска «Волны YouTube»"
            } else {
                "Нажмите звезду для запуска «Моей волны»"
            }
        } else if is_yt_only {
            "Звезда — волна YouTube. Шар — волна артиста."
        } else {
            "Звезда — моя волна. Шар — волна артиста."
        },
    );
    let text = if !loading && artists.is_empty() {
        "Здесь появятся артисты из вашей коллекции и истории прослушиваний.".to_owned()
    } else {
        artists
            .iter()
            .take(SLOTS)
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join("  ·  ")
    };
    ui.label(cx, ids!(tree_names)).set_text(cx, &text);
    for (i, id) in BALLS.iter().enumerate() {
        let ball = ui.widget(cx, id);
        let artist = artists.get(i);
        let name = artist.map_or("", |a| a.name.as_str());
        let has_name = !name.trim().is_empty();
        let initials_lbl = ball.label(cx, ids!(initials));
        initials_lbl.set_visible(cx, has_name);
        if has_name {
            initials_lbl.set_text(cx, &initials(name));
        }
        ball.view(cx, ids!(fallback_note))
            .set_visible(cx, !has_name);
        portrait(&ball, cx, artist);
        if let Some(mut pad) = ball
            .widget(cx, ids!(press_pad))
            .borrow_mut::<crate::widgets::touch_pad::TouchPad>()
        {
            pad.a11y_name.as_mut_empty().push_str(name);
        }
    }
}

fn artist_wave_matches(st: &noctune_core::PlayerUiState, artist: &HolidayTreeArtist) -> bool {
    if !st.wave_active || st.wave_seeds.len() != 1 {
        return false;
    }
    let Some(seed) = st.wave_seeds.first() else {
        return false;
    };
    if !artist.artist_id.is_empty() {
        return seed.strip_prefix("artist:") == Some(artist.artist_id.as_str());
    }
    if !(seed.starts_with("artist:") || seed.starts_with("track:yt:")) {
        return false;
    }
    let target = artist.name.trim().to_lowercase();
    if target.is_empty() {
        return false;
    }
    let title = st.wave_title.trim().to_lowercase();
    let normalized = title
        .strip_prefix("похоже на ")
        .or_else(|| title.strip_prefix("волна по "))
        .or_else(|| title.strip_prefix("похоже на:"))
        .or_else(|| title.strip_prefix("волна по:"))
        .unwrap_or(&title)
        .trim();
    normalized == target
}

pub(crate) fn sync(
    ui: &WidgetRef,
    cx: &mut Cx,
    state: &MobileState,
    core: &noctune_core::PlayerCore,
) {
    let st = core.state.read();
    for (i, id) in BALLS.iter().enumerate() {
        let active = st.is_playing
            && state
                .tree_artists
                .get(i)
                .is_some_and(|a| artist_wave_matches(&st, a));
        ui.widget(cx, id)
            .view(cx, ids!(active))
            .set_visible(cx, active);
    }
}

pub(crate) fn apply_palette(
    ui: &WidgetRef,
    cx: &mut Cx,
    palette: &crate::theme::ThemePalette,
) {
    tint(cx, ui.widget(cx, ids!(page_tree)), palette.bg_outer);
    ui.label(cx, ids!(tree_title))
        .set_text_color(cx, palette.text_primary);
    ui.label(cx, ids!(tree_hint))
        .set_text_color(cx, palette.accent_primary);
    ui.label(cx, ids!(tree_names))
        .set_text_color(cx, palette.text_secondary);
}

pub(crate) fn handle_actions(
    ui: &WidgetRef,
    cx: &mut Cx,
    actions: &Actions,
    state: &MobileState,
) -> Vec<UiAction> {
    if tapped(ui.widget(cx, ids!(tree_back)), actions, cx) {
        return vec![UiAction::GoBack];
    }
    let star = tapped(ui.widget(cx, ids!(tree_star)), actions, cx);
    let ball = BALLS
        .iter()
        .position(|id| tapped(ui.widget(cx, id), actions, cx));
    if !star && ball.is_none() {
        return Vec::new();
    }
    let Some(core) = runtime::get_core() else {
        return Vec::new();
    };
    if core.state.read().jam.role == JamRole::Guest {
        return vec![UiAction::ShowToast(
            "Воспроизведением управляет ведущий Jam".into(),
        )];
    }
    let (seed, title) = if star {
        let wave_name = if core.is_youtube_only() {
            "Волна YouTube"
        } else {
            "Моя волна"
        };
        ("user:onyourwave".to_owned(), wave_name.to_owned())
    } else if let Some(artist) = ball.and_then(|i| state.tree_artists.get(i)) {
        if artist.artist_id.is_empty() {
            let selected = {
                let st = core.state.read();
                st.current_track.is_some() && artist_wave_matches(&st, artist)
            };
            if selected {
                core.toggle_play_pause();
                return vec![UiAction::SyncUi];
            }
            core.start_artist_wave_by_name(artist.name.clone());
            return vec![UiAction::ShowToast(format!("Волна по {}", artist.name))];
        }
        (
            format!("artist:{}", artist.artist_id),
            format!("Похоже на {}", artist.name),
        )
    } else {
        return vec![UiAction::ShowToast(
            "Пока нет артиста для этого шара".into(),
        )];
    };
    let selected = {
        let st = core.state.read();
        st.current_track.is_some()
            && st.wave_active
            && st.wave_seeds.as_slice() == std::slice::from_ref(&seed)
    };
    if selected {
        core.toggle_play_pause();
        return vec![UiAction::SyncUi];
    }
    let message = UiAction::ShowToast(title.clone());
    runtime::spawn(async move {
        core.start_wave(vec![seed], title).await;
        runtime::notify_ui();
    });
    vec![message]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ornament_titles_are_unicode_aware() {
        assert_eq!(initials("Кино"), "КИ");
        assert_eq!(initials("  Моя   Мишель "), "ММ");
        assert_eq!(initials(""), "♪");
    }

    #[test]
    fn artist_wave_matches_handles_id_and_name_only_artists() {
        let mut st = noctune_core::PlayerUiState {
            wave_active: true,
            ..Default::default()
        };

        let by_id = HolidayTreeArtist {
            artist_id: "123".into(),
            name: "Кино".into(),
            cover_url: None,
            plays: 0,
            from_history: false,
        };
        st.wave_seeds = vec!["artist:123".into()];
        assert!(artist_wave_matches(&st, &by_id));
        st.wave_seeds = vec!["artist:999".into()];
        assert!(!artist_wave_matches(&st, &by_id));

        let name_only = HolidayTreeArtist {
            artist_id: String::new(),
            name: "Моя Мишель".into(),
            cover_url: None,
            plays: 0,
            from_history: false,
        };
        st.wave_seeds = vec!["artist:yt:UCabc".into()];
        st.wave_title = "Похоже на Моя Мишель".into();
        assert!(artist_wave_matches(&st, &name_only));

        st.wave_seeds = vec!["artist:42".into()];
        st.wave_title = "моя мишель".into();
        assert!(artist_wave_matches(&st, &name_only));

        st.wave_seeds = vec!["track:yt:vid1".into()];
        st.wave_title = "Волна по Моя Мишель".into();
        assert!(artist_wave_matches(&st, &name_only));

        st.wave_seeds = vec!["user:onyourwave".into()];
        assert!(!artist_wave_matches(&st, &name_only));

        st.wave_seeds = vec!["artist:42".into()];
        st.wave_title = "Похоже на Кино".into();
        assert!(!artist_wave_matches(&st, &name_only));

        let empty_name = HolidayTreeArtist {
            artist_id: String::new(),
            name: "   ".into(),
            cover_url: None,
            plays: 0,
            from_history: false,
        };
        st.wave_title = String::new();
        assert!(!artist_wave_matches(&st, &empty_name));
    }
}
