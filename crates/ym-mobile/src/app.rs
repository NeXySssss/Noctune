use crate::runtime;
use makepad_widgets::*;
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::LazyLock;
use ym_api::{
    oauth_authorize_url, parse_token_input, AudioQuality, LandingResponse, Playlist,
    SearchResponse, Track, TrackLyrics,
};
use ym_audio::{DjConfig, DjSetMode, DjTransitionStyle, EqSettings};
use ym_cache::RepeatMode;
use ym_core::CoreNotification;

app_main!(App);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MobileTab {
    Home,
    Search,
    Library,
    Queue,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LibrarySubTab {
    Likes,
    Playlists,
    Offline,
    History,
}

#[derive(Clone, Debug)]
struct ListEntry {
    title: String,
    subtitle: String,
    badge: String,
    cover_path: Option<PathBuf>,
    is_active: bool,
    is_liked: bool,
    can_like: bool,
    action: EntryAction,
}

#[derive(Clone, Debug)]
enum EntryAction {
    WavePreset { seeds: Vec<String>, title: String },
    PlayTrackInList { tracks: Vec<Track>, index: usize },
    OpenPlaylist { owner_uid: u64, kind: u64, title: String },
    JumpQueue { index: usize },
}

#[derive(Default)]
struct MobileListsState {
    home_entries: Vec<ListEntry>,
    search_entries: Vec<ListEntry>,
    library_entries: Vec<ListEntry>,
    queue_entries: Vec<ListEntry>,
    lyrics_lines: Vec<(String, bool)>,
    // Detail playlist view when user tapped a playlist in Library
    opened_playlist: Option<(String, Vec<Track>)>,
    search_resp: Option<SearchResponse>,
    landing: Option<LandingResponse>,
    lyrics: Option<TrackLyrics>,
    lyrics_track_id: Option<String>,
    cover_paths: HashMap<String, PathBuf>,
    liked_ids: HashSet<String>,
    current_track_id: Option<String>,
}

static LISTS: LazyLock<RwLock<MobileListsState>> = LazyLock::new(|| RwLock::new(MobileListsState::default()));

fn fmt_time(secs: f64) -> String {
    let total = secs.max(0.0).floor() as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{m}:{s:02}")
}

fn eq_preset(name: &str) -> EqSettings {
    let mut eq = EqSettings::default();
    eq.enabled = name != "flat";
    eq.preset_name = name.to_string();
    let bands: [f32; 32] = match name {
        "bass" => [
            5.5, 5.2, 4.8, 4.2, 3.5, 2.8, 2.0, 1.2, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            0.0, 0.0, 0.2, 0.5, 0.8, 1.0, 1.2, 1.2, 1.0, 0.8, 0.5, 0.3, 0.0, 0.0, 0.0,
        ],
        "club" => [
            4.8, 4.5, 4.0, 3.2, 2.4, 1.5, 0.5, -0.5, -1.0, -1.0, -0.8, -0.5, 0.0, 0.5, 1.0, 1.5,
            2.0, 2.2, 2.5, 2.8, 3.0, 3.2, 3.0, 2.8, 2.5, 2.2, 2.0, 1.8, 1.5, 1.2, 1.0, 0.8,
        ],
        "vocal" => [
            -2.0, -2.0, -1.5, -1.0, -0.5, 0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 3.8, 4.0, 4.0,
            3.8, 3.5, 3.0, 2.5, 2.0, 1.5, 1.0, 0.5, 0.0, -0.5, -0.8, -1.0, -1.0, -1.2, -1.5, -1.5,
        ],
        "rock" => [
            3.5, 3.2, 2.8, 2.2, 1.5, 0.8, 0.0, -0.8, -1.2, -1.5, -1.2, -0.8, 0.0, 0.8, 1.5, 2.0,
            2.5, 3.0, 3.2, 3.5, 3.5, 3.2, 3.0, 2.8, 2.5, 2.2, 2.0, 1.8, 1.5, 1.2, 1.0, 0.8,
        ],
        "night" => [
            -3.0, -2.5, -2.0, -1.5, -1.0, -0.5, 0.0, 0.5, 1.0, 1.2, 1.5, 1.5, 1.5, 1.2, 1.0, 0.8,
            0.5, 0.2, 0.0, -0.3, -0.6, -1.0, -1.5, -2.0, -2.2, -2.5, -2.8, -3.0, -3.2, -3.5, -3.5,
            -3.8,
        ],
        _ => [0.0; 32],
    };
    eq.gains_db = bands.to_vec();
    eq
}

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    let TrackRow = RoundedView{
        width: Fill height: 62
        padding: Inset{left: 12 right: 10 top: 8 bottom: 8}
        flow: Right spacing: 10
        align: Align{y: 0.5}
        draw_bg.color: #x151519
        draw_bg.border_radius: 12.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x23232b

        cover_wrap := RoundedView{
            width: 44 height: 44
            draw_bg.color: #x22222c
            draw_bg.border_radius: 8.0
            clip_x: true
            clip_y: true
            cover := Image{
                width: 44 height: 44
                fit: ImageFit.Smallest
            }
        }
        info := View{
            width: Fill height: Fit
            flow: Down spacing: 2
            title := Label{
                width: Fill
                text: "Трек"
                draw_text.color: #xf5f5f7
                draw_text.text_style: theme.font_bold{font_size: 13.5}
            }
            subtitle := Label{
                width: Fill
                text: "Исполнитель"
                draw_text.color: #x9494a3
                draw_text.text_style.font_size: 11.5
            }
        }
        badge_wrap := RoundedView{
            width: Fit height: 22
            padding: Inset{left: 7 right: 7 top: 2 bottom: 2}
            align: Center
            draw_bg.color: #x2b2414
            draw_bg.border_radius: 6.0
            badge := Label{
                text: ""
                draw_text.color: #xffcc00
                draw_text.text_style: theme.font_bold{font_size: 10.0}
            }
        }
        like_btn := ButtonFlatter{
            width: 34 height: 34
            text: "♡"
            draw_bg +: { color_hover: #x24242e border_radius: 8.0 }
            draw_text +: { color: #x9494a3 color_hover: #xff4d6d text_style +: { font_size: 16.0 } }
        }
        play_hit := ButtonFlatter{
            width: 34 height: 34
            text: "▶"
            draw_bg +: { color: #x24242e color_hover: #xffcc00 border_radius: 8.0 }
            draw_text +: { color: #xf5f5f7 color_hover: #x0b0b0e text_style +: { font_size: 12.0 } }
        }
    }

    let EmptyRow = View{
        width: Fill height: 140
        align: Center
        flow: Down spacing: 6
        empty_label := Label{
            text: "Пока пусто"
            draw_text.color: #x7a7a88
            draw_text.text_style.font_size: 14.0
        }
    }

    let LyricRow = View{
        width: Fill height: Fit
        padding: Inset{left: 16 right: 16 top: 8 bottom: 8}
        align: Align{x: 0.5 y: 0.5}
        line := Label{
            width: Fill
            align: Align{x: 0.5}
            text: ""
            draw_text.color: #x8c8c9a
            draw_text.text_style.font_size: 17.0
        }
    }

    let LyricActiveRow = RoundedView{
        width: Fill height: Fit
        padding: Inset{left: 16 right: 16 top: 10 bottom: 10}
        align: Align{x: 0.5 y: 0.5}
        draw_bg.color: #x242014
        draw_bg.border_radius: 12.0
        line := Label{
            width: Fill
            align: Align{x: 0.5}
            text: ""
            draw_text.color: #xffd43b
            draw_text.text_style: theme.font_bold{font_size: 20.0}
        }
    }

    let PillBtn = Button{
        width: Fit height: 34
        padding: Inset{left: 12 right: 12 top: 6 bottom: 6}
        draw_bg +: {
            color: #x1d1d24
            color_hover: #x2a2a35
            color_down: #x353544
            border_color: #x2c2c38
            border_color_hover: #x424254
            border_radius: 10.0
        }
        draw_text +: {
            color: #xe4e4ec
            color_hover: #xffffff
            text_style +: { font_size: 12.0 }
        }
    }

    let AccentBtn = Button{
        width: Fit height: 38
        padding: Inset{left: 14 right: 14 top: 8 bottom: 8}
        draw_bg +: {
            color: #xffcc00
            color_hover: #xffd633
            color_down: #xe6b800
            border_color: #xffcc00
            border_radius: 12.0
        }
        draw_text +: {
            color: #x0b0b0f
            color_hover: #x0b0b0f
            color_down: #x0b0b0f
            text_style: theme.font_bold{ font_size: 13.0 }
        }
    }

    let NavBtn = Button{
        width: Fill height: 48
        padding: Inset{left: 4 right: 4 top: 6 bottom: 6}
        draw_bg +: {
            color: #x111116
            color_hover: #x1c1c24
            color_down: #x24242e
            border_color: #x111116
            border_radius: 10.0
        }
        draw_text +: {
            color: #x9494a4
            color_hover: #xffffff
            text_style +: { font_size: 11.5 }
        }
    }

    mod.widgets.HomeListBase = #(HomeList::register_widget(vm))
    mod.widgets.HomeList = set_type_default() do mod.widgets.HomeListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 8
            scroll_bar: ScrollBar{}
            Item := CachedView{TrackRow{}}
            Empty := CachedView{EmptyRow{}}
        }
    }

    mod.widgets.SearchListBase = #(SearchList::register_widget(vm))
    mod.widgets.SearchList = set_type_default() do mod.widgets.SearchListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 8
            scroll_bar: ScrollBar{}
            Item := CachedView{TrackRow{}}
            Empty := CachedView{EmptyRow{}}
        }
    }

    mod.widgets.LibraryListBase = #(LibraryList::register_widget(vm))
    mod.widgets.LibraryList = set_type_default() do mod.widgets.LibraryListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 8
            scroll_bar: ScrollBar{}
            Item := CachedView{TrackRow{}}
            Empty := CachedView{EmptyRow{}}
        }
    }

    mod.widgets.QueueListBase = #(QueueList::register_widget(vm))
    mod.widgets.QueueList = set_type_default() do mod.widgets.QueueListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 8
            scroll_bar: ScrollBar{}
            Item := CachedView{TrackRow{}}
            Empty := CachedView{EmptyRow{}}
        }
    }

    mod.widgets.LyricsListBase = #(LyricsList::register_widget(vm))
    mod.widgets.LyricsList = set_type_default() do mod.widgets.LyricsListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 4
            scroll_bar: ScrollBar{}
            Line := CachedView{LyricRow{}}
            Active := CachedView{LyricActiveRow{}}
            Empty := CachedView{EmptyRow{}}
        }
    }

    let app = startup() do #(App::script_component(vm)){
        ui: Root{
            main_window := Window{
                pass.clear_color: #x0b0b0e
                window.inner_size: vec2(412, 860)
                window.title: "YM-Rust Mobile (Makepad)"
                body +: {
                    width: Fill height: Fill
                    flow: Overlay

                    // ===== MAIN APP SHELL =====
                    shell_view := SolidView{
                        width: Fill height: Fill
                        flow: Down
                        spacing: 0
                        draw_bg.color: #x0b0b0e
                        padding: Inset{
                            top: mod.widgets.SAFE_INSET_PAD_TOP
                            right: mod.widgets.SAFE_INSET_PAD_RIGHT
                            bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM
                            left: mod.widgets.SAFE_INSET_PAD_LEFT
                        }

                        // Top Header Bar
                        header := SolidView{
                            width: Fill height: 54
                            padding: Inset{left: 16 right: 16 top: 8 bottom: 8}
                            flow: Right spacing: 10
                            align: Align{y: 0.5}
                            draw_bg.color: #x0e0e13

                            header_title := Label{
                                width: Fill
                                text: "Яндекс Музыка"
                                draw_text.color: #xf5f5f7
                                draw_text.text_style: theme.font_bold{font_size: 18.0}
                            }
                            header_badge := RoundedView{
                                width: Fit height: 26
                                padding: Inset{left: 10 right: 10 top: 4 bottom: 4}
                                align: Center
                                draw_bg.color: #x221e10
                                draw_bg.border_radius: 13.0
                                header_badge_label := Label{
                                    text: "Makepad 120Hz"
                                    draw_text.color: #xffcc00
                                    draw_text.text_style: theme.font_bold{font_size: 10.5}
                                }
                            }
                        }

                        // Toast banner (auto-hidden when empty)
                        toast_bar := RoundedView{
                            visible: false
                            width: Fill height: Fit
                            margin: Inset{left: 12 right: 12 top: 6 bottom: 2}
                            padding: Inset{left: 12 right: 12 top: 8 bottom: 8}
                            draw_bg.color: #x242014
                            draw_bg.border_radius: 10.0
                            draw_bg.border_size: 1.0
                            draw_bg.border_color: #x554414
                            toast_label := Label{
                                width: Fill
                                text: ""
                                draw_text.color: #xffe066
                                draw_text.text_style.font_size: 12.0
                            }
                        }

                        // ===== PAGE CONTENT AREA =====
                        content_area := View{
                            width: Fill height: Fill
                            flow: Overlay

                            // --- PAGE 0: HOME (WAVE + PRESETS + LANDING) ---
                            page_home := View{
                                visible: true
                                width: Fill height: Fill
                                flow: Down spacing: 10
                                padding: Inset{left: 14 right: 14 top: 10 bottom: 6}

                                // Hero Wave Card
                                wave_hero := RoundedView{
                                    width: Fill height: Fit
                                    padding: Inset{left: 16 right: 16 top: 16 bottom: 16}
                                    flow: Down spacing: 10
                                    draw_bg.color: #x191610
                                    draw_bg.border_radius: 18.0
                                    draw_bg.border_size: 1.0
                                    draw_bg.border_color: #x463a15

                                    View{
                                        width: Fill height: Fit
                                        flow: Right spacing: 12
                                        align: Align{y: 0.5}
                                        View{
                                            width: Fill height: Fit
                                            flow: Down spacing: 3
                                            wave_hero_title := Label{
                                                text: "Моя волна"
                                                draw_text.color: #xffffff
                                                draw_text.text_style: theme.font_bold{font_size: 22.0}
                                            }
                                            wave_hero_sub := Label{
                                                text: "Бесконечный поток без настроек в один тап"
                                                draw_text.color: #xb4a882
                                                draw_text.text_style.font_size: 12.0
                                            }
                                        }
                                        btn_start_wave := AccentBtn{
                                            width: Fit height: 42
                                            text: "▶ Волна"
                                        }
                                    }

                                    // Quick Mood Filter Row 1
                                    View{
                                        width: Fill height: Fit
                                        flow: Right spacing: 6
                                        btn_wave_energy := PillBtn{ width: Fill text: "⚡ Бодрое" }
                                        btn_wave_calm := PillBtn{ width: Fill text: "🌙 Спокойное" }
                                        btn_wave_discovery := PillBtn{ width: Fill text: "✨ Новое" }
                                    }
                                    // Quick Launch Row 2
                                    View{
                                        width: Fill height: Fit
                                        flow: Right spacing: 6
                                        btn_home_likes_dj := PillBtn{ width: Fill text: "🎧 Любимые AI DJ" }
                                        btn_home_likes_smart := PillBtn{ width: Fill text: "✦ Smart Shuffle" }
                                    }
                                }

                                Label{
                                    text: "Пресеты волны и подборки"
                                    draw_text.color: #xa2a2b2
                                    draw_text.text_style: theme.font_bold{font_size: 13.0}
                                }

                                home_list := mod.widgets.HomeList{}
                            }

                            // --- PAGE 1: SEARCH ---
                            page_search := View{
                                visible: false
                                width: Fill height: Fill
                                flow: Down spacing: 10
                                padding: Inset{left: 14 right: 14 top: 10 bottom: 6}

                                View{
                                    width: Fill height: Fit
                                    flow: Right spacing: 8
                                    align: Align{y: 0.5}
                                    search_input := TextInput{
                                        width: Fill height: 42
                                        padding: Inset{left: 12 right: 12 top: 10 bottom: 0}
                                        empty_text: "Трек, исполнитель, альбом..."
                                        return_key_type: Search
                                        draw_bg +: {
                                            color: #x17171e
                                            color_hover: #x1c1c25
                                            color_focus: #x1e1e28
                                            color_empty: #x17171e
                                            border_color: #x2c2c38
                                            border_color_focus: #xffcc00
                                            border_radius: 12.0
                                        }
                                        draw_text +: {
                                            color: #xf5f5f7
                                            color_focus: #xf5f5f7
                                            color_empty: #x707080
                                        }
                                        draw_cursor +: { color: #xffcc00 }
                                    }
                                    btn_search_go := AccentBtn{
                                        width: Fit height: 42
                                        text: "Найти"
                                    }
                                }

                                search_status := Label{
                                    text: "Введите запрос для поиска по Яндекс Музыке"
                                    draw_text.color: #x888898
                                    draw_text.text_style.font_size: 12.0
                                }

                                search_list := mod.widgets.SearchList{}
                            }

                            // --- PAGE 2: LIBRARY ---
                            page_library := View{
                                visible: false
                                width: Fill height: Fill
                                flow: Down spacing: 10
                                padding: Inset{left: 14 right: 14 top: 10 bottom: 6}

                                View{
                                    width: Fill height: Fit
                                    flow: Right spacing: 6
                                    btn_lib_likes := PillBtn{ width: Fill text: "♥ Любимые" }
                                    btn_lib_playlists := PillBtn{ width: Fill text: "♫ Плейлисты" }
                                    btn_lib_offline := PillBtn{ width: Fill text: "↓ Офлайн" }
                                    btn_lib_history := PillBtn{ width: Fill text: "◷ История" }
                                }

                                // Context action bar (Play / Smart Shuffle / DJ Mix or Back from playlist)
                                View{
                                    width: Fill height: Fit
                                    flow: Right spacing: 6
                                    align: Align{y: 0.5}
                                    btn_lib_back := PillBtn{ visible: false text: "← Назад" }
                                    lib_header_label := Label{
                                        width: Fill
                                        text: "Мне нравится"
                                        draw_text.color: #xe4e4ec
                                        draw_text.text_style: theme.font_bold{font_size: 14.0}
                                    }
                                    btn_lib_play := AccentBtn{ height: 34 text: "▶" }
                                    btn_lib_smart := PillBtn{ text: "✦ AI" }
                                    btn_lib_dj := PillBtn{ text: "⚡ DJ" }
                                }

                                library_list := mod.widgets.LibraryList{}
                            }

                            // --- PAGE 3: QUEUE + CLUB AI DJ CONSOLE ---
                            page_queue := View{
                                visible: false
                                width: Fill height: Fill
                                flow: Down spacing: 10
                                padding: Inset{left: 14 right: 14 top: 10 bottom: 6}

                                dj_card := RoundedView{
                                    width: Fill height: Fit
                                    padding: Inset{left: 14 right: 14 top: 12 bottom: 12}
                                    flow: Down spacing: 8
                                    draw_bg.color: #x15151c
                                    draw_bg.border_radius: 16.0
                                    draw_bg.border_size: 1.0
                                    draw_bg.border_color: #x292938

                                    View{
                                        width: Fill height: Fit
                                        flow: Right spacing: 8
                                        align: Align{y: 0.5}
                                        dj_title := Label{
                                            width: Fill
                                            text: "Club AI DJ & Очередь"
                                            draw_text.color: #xffffff
                                            draw_text.text_style: theme.font_bold{font_size: 15.0}
                                        }
                                        btn_dj_toggle := AccentBtn{
                                            height: 32
                                            text: "AI DJ: ВЫКЛ"
                                        }
                                    }

                                    View{
                                        width: Fill height: Fit
                                        flow: Right spacing: 6
                                        btn_dj_style := PillBtn{ width: Fill text: "Стиль: Клуб" }
                                        btn_dj_mode := PillBtn{ width: Fill text: "Сет: Вечеринка" }
                                        btn_dj_bpm := PillBtn{ width: Fill text: "BPM: ВКЛ" }
                                    }

                                    View{
                                        width: Fill height: Fit
                                        flow: Right spacing: 6
                                        btn_dj_mix_now := AccentBtn{ width: Fill height: 36 text: "⚡ Свести сейчас" }
                                        btn_queue_ai := PillBtn{ width: Fill text: "✦ +AI треки" }
                                        btn_queue_clear := PillBtn{ width: Fit text: "Очистить" }
                                    }

                                    dj_status_label := Label{
                                        width: Fill
                                        text: "Готов к бесшовному сведению (AAudio/Oboe)"
                                        draw_text.color: #x9494a6
                                        draw_text.text_style.font_size: 11.5
                                    }
                                }

                                queue_count_label := Label{
                                    text: "В очереди: 0"
                                    draw_text.color: #x9a9aaa
                                    draw_text.text_style: theme.font_bold{font_size: 12.5}
                                }

                                queue_list := mod.widgets.QueueList{}
                            }

                            // --- PAGE 4: SETTINGS ---
                            page_settings := ScrollYView{
                                visible: false
                                width: Fill height: Fill
                                flow: Down spacing: 12
                                padding: Inset{left: 14 right: 14 top: 10 bottom: 16}

                                // Account Card
                                RoundedView{
                                    width: Fill height: Fit
                                    padding: Inset{left: 14 right: 14 top: 14 bottom: 14}
                                    flow: Down spacing: 8
                                    draw_bg.color: #x15151c
                                    draw_bg.border_radius: 14.0
                                    Label{
                                        text: "Аккаунт"
                                        draw_text.color: #x9494a4
                                        draw_text.text_style: theme.font_bold{font_size: 12.0}
                                    }
                                    View{
                                        width: Fill height: Fit
                                        flow: Right spacing: 8
                                        align: Align{y: 0.5}
                                        account_label := Label{
                                            width: Fill
                                            text: "Не авторизован"
                                            draw_text.color: #xf5f5f7
                                            draw_text.text_style: theme.font_bold{font_size: 14.0}
                                        }
                                        btn_logout := PillBtn{ text: "Выйти" }
                                    }
                                }

                                // Audio Quality & Loudness
                                RoundedView{
                                    width: Fill height: Fit
                                    padding: Inset{left: 14 right: 14 top: 14 bottom: 14}
                                    flow: Down spacing: 8
                                    draw_bg.color: #x15151c
                                    draw_bg.border_radius: 14.0
                                    Label{
                                        text: "Качество звука и DSP"
                                        draw_text.color: #x9494a4
                                        draw_text.text_style: theme.font_bold{font_size: 12.0}
                                    }
                                    View{
                                        width: Fill height: Fit
                                        flow: Right spacing: 6
                                        btn_q_lossless := PillBtn{ width: Fill text: "FLAC" }
                                        btn_q_high := PillBtn{ width: Fill text: "320k HQ" }
                                        btn_q_normal := PillBtn{ width: Fill text: "192k" }
                                    }
                                    quality_status := Label{
                                        text: "Текущее качество: FLAC (Lossless)"
                                        draw_text.color: #xb0b0c0
                                        draw_text.text_style.font_size: 12.0
                                    }
                                    btn_norm_toggle := PillBtn{ width: Fill text: "Нормализация громкости R128: ВКЛ" }
                                }

                                // 32-Band EQ Presets
                                RoundedView{
                                    width: Fill height: Fit
                                    padding: Inset{left: 14 right: 14 top: 14 bottom: 14}
                                    flow: Down spacing: 8
                                    draw_bg.color: #x15151c
                                    draw_bg.border_radius: 14.0
                                    eq_status := Label{
                                        text: "32-полосный эквалайзер: Ровно"
                                        draw_text.color: #xf5f5f7
                                        draw_text.text_style: theme.font_bold{font_size: 13.0}
                                    }
                                    View{
                                        width: Fill height: Fit
                                        flow: Right spacing: 6
                                        btn_eq_flat := PillBtn{ width: Fill text: "Ровно" }
                                        btn_eq_bass := PillBtn{ width: Fill text: "Басс" }
                                        btn_eq_club := PillBtn{ width: Fill text: "Клуб" }
                                    }
                                    View{
                                        width: Fill height: Fit
                                        flow: Right spacing: 6
                                        btn_eq_vocal := PillBtn{ width: Fill text: "Вокал" }
                                        btn_eq_rock := PillBtn{ width: Fill text: "Рок" }
                                        btn_eq_night := PillBtn{ width: Fill text: "Ночь" }
                                    }
                                }

                                // Color Accent Theme Picker
                                RoundedView{
                                    width: Fill height: Fit
                                    padding: Inset{left: 14 right: 14 top: 14 bottom: 14}
                                    flow: Down spacing: 8
                                    draw_bg.color: #x15151c
                                    draw_bg.border_radius: 14.0
                                    theme_status := Label{
                                        text: "Цветовая гамма: Золото"
                                        draw_text.color: #xf5f5f7
                                        draw_text.text_style: theme.font_bold{font_size: 13.0}
                                    }
                                    View{
                                        width: Fill height: Fit
                                        flow: Right spacing: 6
                                        btn_th_gold := PillBtn{ width: Fill text: "Золото" }
                                        btn_th_emerald := PillBtn{ width: Fill text: "Изумруд" }
                                        btn_th_amethyst := PillBtn{ width: Fill text: "Аметист" }
                                    }
                                    View{
                                        width: Fill height: Fit
                                        flow: Right spacing: 6
                                        btn_th_ruby := PillBtn{ width: Fill text: "Рубин" }
                                        btn_th_cyber := PillBtn{ width: Fill text: "Кибер" }
                                        btn_th_sunset := PillBtn{ width: Fill text: "Закат" }
                                        btn_th_mono := PillBtn{ width: Fill text: "Моно" }
                                    }
                                }

                                // Android Auto & Native Engine Status
                                RoundedView{
                                    width: Fill height: Fit
                                    padding: Inset{left: 14 right: 14 top: 14 bottom: 14}
                                    flow: Down spacing: 6
                                    draw_bg.color: #x131915
                                    draw_bg.border_radius: 14.0
                                    draw_bg.border_size: 1.0
                                    draw_bg.border_color: #x213b29
                                    Label{
                                        text: "Android Auto & Native Rust Stack"
                                        draw_text.color: #x6ee7b7
                                        draw_text.text_style: theme.font_bold{font_size: 13.0}
                                    }
                                    Label{
                                        width: Fill
                                        text: "UI: Makepad 2.0 GPU Shaders (Zero JVM UI)\nAudio: Symphonia + 32-Band EQ + Oboe/AAudio\nAndroid Auto: MediaBrowserService + MediaSession + Голосовой поиск"
                                        draw_text.color: #x9cc5ad
                                        draw_text.text_style.font_size: 11.5
                                    }
                                }
                            }
                        }

                        // ===== PERSISTENT FLOATING MINI-PLAYER =====
                        mini_player := RoundedView{
                            visible: false
                            width: Fill height: 64
                            margin: Inset{left: 10 right: 10 top: 4 bottom: 4}
                            padding: Inset{left: 10 right: 8 top: 8 bottom: 8}
                            flow: Right spacing: 10
                            align: Align{y: 0.5}
                            draw_bg.color: #x191922
                            draw_bg.border_radius: 16.0
                            draw_bg.border_size: 1.0
                            draw_bg.border_color: #x2d2d3d

                            mini_cover_wrap := RoundedView{
                                width: 46 height: 46
                                draw_bg.color: #x262632
                                draw_bg.border_radius: 10.0
                                clip_x: true
                                clip_y: true
                                mini_cover := Image{
                                    width: 46 height: 46
                                    fit: ImageFit.Smallest
                                }
                            }

                            mini_open_btn := ButtonFlatter{
                                width: Fill height: Fill
                                text: ""
                                draw_bg +: { color: #x00000000 color_hover: #x222230 border_radius: 10.0 }
                                flow: Down
                                align: Align{x: 0.0 y: 0.5}
                                mini_title := Label{
                                    width: Fill
                                    text: "Нет трека"
                                    draw_text.color: #xffffff
                                    draw_text.text_style: theme.font_bold{font_size: 13.5}
                                }
                                mini_artist := Label{
                                    width: Fill
                                    text: ""
                                    draw_text.color: #x9a9aaa
                                    draw_text.text_style.font_size: 11.5
                                }
                            }

                            btn_mini_like := ButtonFlatter{
                                width: 36 height: 36
                                text: "♡"
                                draw_text +: { color: #xa0a0b0 color_hover: #xff4d6d text_style +: { font_size: 17.0 } }
                            }
                            btn_mini_play := AccentBtn{
                                width: 40 height: 40
                                padding: Inset{left: 0 right: 0 top: 0 bottom: 0}
                                text: "▶"
                            }
                            btn_mini_next := ButtonFlatter{
                                width: 34 height: 36
                                text: "⏭"
                                draw_text +: { color: #xe4e4ec text_style +: { font_size: 15.0 } }
                            }
                        }

                        // ===== BOTTOM NAVIGATION BAR =====
                        bottom_nav := SolidView{
                            width: Fill height: 58
                            padding: Inset{left: 8 right: 8 top: 5 bottom: 5}
                            flow: Right spacing: 4
                            align: Align{y: 0.5}
                            draw_bg.color: #x111116

                            nav_home := NavBtn{ text: "Главная" }
                            nav_search := NavBtn{ text: "Поиск" }
                            nav_library := NavBtn{ text: "Медиатека" }
                            nav_queue := NavBtn{ text: "Очередь" }
                            nav_settings := NavBtn{ text: "Настройки" }
                        }
                    }

                    // ===== FULLSCREEN NOW PLAYING + KARAOKE OVERLAY =====
                    now_playing_overlay := SolidView{
                        visible: false
                        width: Fill height: Fill
                        flow: Down spacing: 14
                        draw_bg.color: #x0d0d12
                        padding: Inset{
                            top: mod.widgets.SAFE_INSET_PAD_TOP + 12.0
                            right: mod.widgets.SAFE_INSET_PAD_RIGHT + 18.0
                            bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 18.0
                            left: mod.widgets.SAFE_INSET_PAD_LEFT + 18.0
                        }

                        View{
                            width: Fill height: Fit
                            flow: Right spacing: 8
                            align: Align{y: 0.5}
                            btn_np_close := PillBtn{ text: "↓ Свернуть" }
                            Filler{}
                            np_quality_label := Label{
                                text: "FLAC"
                                draw_text.color: #xffcc00
                                draw_text.text_style: theme.font_bold{font_size: 11.5}
                            }
                            btn_np_lyrics := PillBtn{ text: "Текст" }
                        }

                        // Center stage: Big Cover OR Karaoke Lyrics
                        View{
                            width: Fill height: Fill
                            flow: Overlay
                            align: Center

                            np_cover_stage := RoundedView{
                                visible: true
                                width: 300 height: 300
                                draw_bg.color: #x1a1a22
                                draw_bg.border_radius: 22.0
                                clip_x: true
                                clip_y: true
                                np_cover := Image{
                                    width: 300 height: 300
                                    fit: ImageFit.Smallest
                                }
                            }

                            np_lyrics_stage := View{
                                visible: false
                                width: Fill height: Fill
                                lyrics_list := mod.widgets.LyricsList{}
                            }
                        }

                        // Track Title + Artist + Like
                        View{
                            width: Fill height: Fit
                            flow: Right spacing: 10
                            align: Align{y: 0.5}
                            View{
                                width: Fill height: Fit
                                flow: Down spacing: 4
                                np_title := Label{
                                    width: Fill
                                    text: "Название трека"
                                    draw_text.color: #xffffff
                                    draw_text.text_style: theme.font_bold{font_size: 20.0}
                                }
                                np_artist := Label{
                                    width: Fill
                                    text: "Исполнитель"
                                    draw_text.color: #x9c9cac
                                    draw_text.text_style.font_size: 14.0
                                }
                            }
                            btn_np_like := ButtonFlatter{
                                width: 44 height: 44
                                text: "♡"
                                draw_text +: { color: #xb0b0c0 color_hover: #xff4d6d text_style +: { font_size: 22.0 } }
                            }
                        }

                        // Seekbar + Time
                        View{
                            width: Fill height: Fit
                            flow: Down spacing: 4
                            np_seek := Slider{
                                width: Fill height: 32
                                min: 0.0
                                max: 1.0
                                step: 0.001
                                default: 0.0
                                text: ""
                            }
                            View{
                                width: Fill height: Fit
                                flow: Right
                                np_pos_label := Label{
                                    text: "0:00"
                                    draw_text.color: #x88889a
                                    draw_text.text_style.font_size: 11.5
                                }
                                Filler{}
                                np_dur_label := Label{
                                    text: "0:00"
                                    draw_text.color: #x88889a
                                    draw_text.text_style.font_size: 11.5
                                }
                            }
                        }

                        // Primary Transport Controls
                        View{
                            width: Fill height: Fit
                            flow: Right spacing: 10
                            align: Align{x: 0.5 y: 0.5}
                            btn_np_shuffle := PillBtn{ width: 48 height: 44 text: "🔀" }
                            btn_np_prev := PillBtn{ width: 54 height: 50 text: "⏮" }
                            btn_np_play := AccentBtn{ width: 68 height: 60 text: "▶" }
                            btn_np_next := PillBtn{ width: 54 height: 50 text: "⏭" }
                            btn_np_repeat := PillBtn{ width: 48 height: 44 text: "🔁" }
                        }

                        // Quick AI DJ Action Row
                        View{
                            width: Fill height: Fit
                            flow: Right spacing: 8
                            btn_np_dj_now := PillBtn{ width: Fill text: "⚡ Свести следующий трек (AI DJ)" }
                            btn_np_offline := PillBtn{ width: Fit text: "↓ Офлайн" }
                        }
                    }

                    // ===== AUTH LOGIN OVERLAY =====
                    auth_overlay := SolidView{
                        visible: false
                        width: Fill height: Fill
                        flow: Down spacing: 16
                        align: Center
                        draw_bg.color: #x0b0b0e
                        padding: Inset{left: 24 right: 24 top: 48 bottom: 32}

                        RoundedView{
                            width: Fill height: Fit
                            padding: Inset{left: 20 right: 20 top: 24 bottom: 24}
                            flow: Down spacing: 14
                            draw_bg.color: #x15151c
                            draw_bg.border_radius: 20.0
                            draw_bg.border_size: 1.0
                            draw_bg.border_color: #x2c2c38

                            Label{
                                text: "YM-Rust Mobile"
                                draw_text.color: #xffcc00
                                draw_text.text_style: theme.font_bold{font_size: 24.0}
                            }
                            Label{
                                width: Fill
                                text: "Нативный клиент Яндекс Музыки на чистом Rust (Makepad + Android Auto). Откройте Яндекс OAuth, скопируйте токен или URL после входа и вставьте ниже."
                                draw_text.color: #xa2a2b4
                                draw_text.text_style.font_size: 13.0
                            }
                            btn_open_oauth := PillBtn{
                                width: Fill height: 42
                                text: "🌐 Открыть страницу входа Яндекс OAuth"
                            }
                            token_input := TextInput{
                                width: Fill height: 44
                                padding: Inset{left: 12 right: 12 top: 10 bottom: 0}
                                empty_text: "Вставьте y0_... токен или URL"
                                return_key_type: Done
                                draw_bg +: {
                                    color: #x0e0e13
                                    color_focus: #x111118
                                    color_empty: #x0e0e13
                                    border_color: #x2c2c38
                                    border_color_focus: #xffcc00
                                    border_radius: 12.0
                                }
                                draw_text +: {
                                    color: #xf5f5f7
                                    color_focus: #xf5f5f7
                                    color_empty: #x686878
                                }
                                draw_cursor +: { color: #xffcc00 }
                            }
                            btn_login := AccentBtn{
                                width: Fill height: 46
                                text: "Войти в Яндекс Музыку"
                            }
                            auth_error := Label{
                                width: Fill
                                text: ""
                                draw_text.color: #xff6b6b
                                draw_text.text_style.font_size: 12.5
                            }
                        }
                    }
                }
            }
        }
    }
    app
}

fn draw_entry_list(
    view: &mut View,
    cx: &mut Cx2d,
    scope: &mut Scope,
    walk: Walk,
    entries: &[ListEntry],
    empty_msg: &str,
) -> DrawStep {
    while let Some(step) = view.draw_walk(cx, scope, walk).step() {
        if let Some(mut list) = step.as_portal_list().borrow_mut() {
            if entries.is_empty() {
                list.set_item_range(cx, 0, 1);
                while let Some(item_id) = list.next_visible_item(cx) {
                    let item = list.item(cx, item_id, id!(Empty));
                    item.label(cx, ids!(empty_label)).set_text(cx, empty_msg);
                    item.draw_all_unscoped(cx);
                }
            } else {
                list.set_item_range(cx, 0, entries.len());
                while let Some(item_id) = list.next_visible_item(cx) {
                    let Some(entry) = entries.get(item_id) else {
                        continue;
                    };
                    let item = list.item(cx, item_id, id!(Item));
                    item.label(cx, ids!(info.title)).set_text(cx, &entry.title);
                    item.label(cx, ids!(info.subtitle))
                        .set_text(cx, &entry.subtitle);
                    item.label(cx, ids!(badge_wrap.badge))
                        .set_text(cx, &entry.badge);
                    item.view(cx, ids!(badge_wrap))
                        .set_visible(cx, !entry.badge.is_empty());
                    item.button(cx, ids!(like_btn))
                        .set_visible(cx, entry.can_like);
                    item.button(cx, ids!(like_btn))
                        .set_text(cx, if entry.is_liked { "♥" } else { "♡" });
                    item.button(cx, ids!(play_hit))
                        .set_text(cx, if entry.is_active { "▌▌" } else { "▶" });
                    if let Some(ref p) = entry.cover_path {
                        let _ = item
                            .image(cx, ids!(cover_wrap.cover))
                            .load_image_file_by_path_async(cx, p);
                    }
                    item.draw_all_unscoped(cx);
                }
            }
        }
    }
    DrawStep::done()
}

#[derive(Script, ScriptHook, Widget)]
struct HomeList {
    #[deref]
    view: View,
}

impl Widget for HomeList {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let entries = LISTS.read().home_entries.clone();
        draw_entry_list(
            &mut self.view,
            cx,
            scope,
            walk,
            &entries,
            "Загружаем подборки и пресеты волны...",
        )
    }
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

#[derive(Script, ScriptHook, Widget)]
struct SearchList {
    #[deref]
    view: View,
}

impl Widget for SearchList {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let entries = LISTS.read().search_entries.clone();
        draw_entry_list(
            &mut self.view,
            cx,
            scope,
            walk,
            &entries,
            "Ничего не найдено — попробуйте другой запрос",
        )
    }
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

#[derive(Script, ScriptHook, Widget)]
struct LibraryList {
    #[deref]
    view: View,
}

impl Widget for LibraryList {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let entries = LISTS.read().library_entries.clone();
        draw_entry_list(&mut self.view, cx, scope, walk, &entries, "Список пуст")
    }
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

#[derive(Script, ScriptHook, Widget)]
struct QueueList {
    #[deref]
    view: View,
}

impl Widget for QueueList {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let entries = LISTS.read().queue_entries.clone();
        draw_entry_list(
            &mut self.view,
            cx,
            scope,
            walk,
            &entries,
            "Очередь пуста — запустите Мою волну или трек",
        )
    }
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

#[derive(Script, ScriptHook, Widget)]
struct LyricsList {
    #[deref]
    view: View,
}

impl Widget for LyricsList {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let lines = LISTS.read().lyrics_lines.clone();
        while let Some(step) = self.view.draw_walk(cx, scope, walk).step() {
            if let Some(mut list) = step.as_portal_list().borrow_mut() {
                if lines.is_empty() {
                    list.set_item_range(cx, 0, 1);
                    while let Some(item_id) = list.next_visible_item(cx) {
                        let item = list.item(cx, item_id, id!(Empty));
                        item.label(cx, ids!(empty_label))
                            .set_text(cx, "Текст для этого трека не найден");
                        item.draw_all_unscoped(cx);
                    }
                } else {
                    list.set_item_range(cx, 0, lines.len());
                    while let Some(item_id) = list.next_visible_item(cx) {
                        let Some((text, active)) = lines.get(item_id) else {
                            continue;
                        };
                        let tmpl = if *active { id!(Active) } else { id!(Line) };
                        let item = list.item(cx, item_id, tmpl);
                        item.label(cx, ids!(line)).set_text(cx, text);
                        item.draw_all_unscoped(cx);
                    }
                }
            }
        }
        DrawStep::done()
    }
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

#[derive(Script, ScriptHook)]
pub struct App {
    #[live]
    ui: WidgetRef,
    #[rust]
    tab: Option<MobileTab>,
    #[rust]
    lib_sub: Option<LibrarySubTab>,
    #[rust]
    now_playing_open: bool,
    #[rust]
    lyrics_open: bool,
    #[rust]
    tick_timer: Timer,
    #[rust]
    last_cover_path: Option<PathBuf>,
    #[rust]
    toast_ticks: u32,
}

impl App {
    fn active_lib_sub(&self) -> LibrarySubTab {
        self.lib_sub.unwrap_or(LibrarySubTab::Likes)
    }

    fn set_tab(&mut self, cx: &mut Cx, tab: MobileTab) {
        self.tab = Some(tab);
        self.ui
            .view(cx, ids!(page_home))
            .set_visible(cx, tab == MobileTab::Home);
        self.ui
            .view(cx, ids!(page_search))
            .set_visible(cx, tab == MobileTab::Search);
        self.ui
            .view(cx, ids!(page_library))
            .set_visible(cx, tab == MobileTab::Library);
        self.ui
            .view(cx, ids!(page_queue))
            .set_visible(cx, tab == MobileTab::Queue);
        self.ui
            .view(cx, ids!(page_settings))
            .set_visible(cx, tab == MobileTab::Settings);
        let title = match tab {
            MobileTab::Home => "Яндекс Музыка",
            MobileTab::Search => "Поиск",
            MobileTab::Library => "Медиатека",
            MobileTab::Queue => "AI DJ & Очередь",
            MobileTab::Settings => "Настройки",
        };
        self.ui.label(cx, ids!(header_title)).set_text(cx, title);
        self.rebuild_lists();
        self.ui.redraw(cx);
    }

    fn show_toast(&mut self, cx: &mut Cx, msg: &str) {
        self.toast_ticks = 30;
        self.ui.label(cx, ids!(toast_label)).set_text(cx, msg);
        self.ui.view(cx, ids!(toast_bar)).set_visible(cx, true);
        self.ui.redraw(cx);
    }

    fn rebuild_lists(&self) {
        let Some(core) = runtime::get_core() else {
            return;
        };
        let _rt_guard = runtime::tokio_rt().enter();
        let st = core.state.read();
        let mut lists = LISTS.write();
        lists.liked_ids = st.liked_ids.clone();
        lists.current_track_id = st.current_track.as_ref().map(|t| t.id.clone());

        let cover_for = |lists: &MobileListsState, url: Option<String>| -> Option<PathBuf> {
            let u = url?;
            if let Some(p) = lists.cover_paths.get(&u) {
                return Some(p.clone());
            }
            core.request_cover(u);
            None
        };

        // 1. Home list: saved wave presets + recent waves + landing playlists
        let mut home = Vec::new();
        for p in &st.settings.wave_presets {
            home.push(ListEntry {
                title: format!("★ {}", p.name),
                subtitle: if p.subtitle.is_empty() {
                    "Сохранённый пресет волны".into()
                } else {
                    p.subtitle.clone()
                },
                badge: "Волна".into(),
                cover_path: cover_for(&lists, p.cover_url.clone()),
                is_active: st.wave_active && st.wave_seeds == p.seeds,
                is_liked: false,
                can_like: false,
                action: EntryAction::WavePreset {
                    seeds: p.seeds.clone(),
                    title: p.name.clone(),
                },
            });
        }
        for p in st.settings.recent_waves.iter().take(6) {
            home.push(ListEntry {
                title: p.name.clone(),
                subtitle: "Недавняя волна".into(),
                badge: "Волна".into(),
                cover_path: cover_for(&lists, p.cover_url.clone()),
                is_active: st.wave_active && st.wave_seeds == p.seeds,
                is_liked: false,
                can_like: false,
                action: EntryAction::WavePreset {
                    seeds: p.seeds.clone(),
                    title: p.name.clone(),
                },
            });
        }
        if let Some(ref landing) = lists.landing {
            for block in &landing.blocks {
                for ent in &block.entities {
                    let pl_opt: Option<Playlist> = ent
                        .data
                        .get("data")
                        .cloned()
                        .and_then(|v| serde_json::from_value(v).ok())
                        .or_else(|| serde_json::from_value(ent.data.clone()).ok());
                    if let Some(pl) = pl_opt.filter(|p| !p.title.is_empty() && p.kind > 0) {
                        home.push(ListEntry {
                            title: pl.title.clone(),
                            subtitle: format!("{} · {} треков", block.title, pl.track_count),
                            badge: "Подборка".into(),
                            cover_path: cover_for(&lists, pl.cover_url(200)),
                            is_active: false,
                            is_liked: false,
                            can_like: false,
                            action: EntryAction::OpenPlaylist {
                                owner_uid: pl.owner_uid(),
                                kind: pl.kind,
                                title: pl.title.clone(),
                            },
                        });
                    }
                }
            }
        }
        lists.home_entries = home;

        // 2. Search list
        let mut search = Vec::new();
        if let Some(ref resp) = lists.search_resp {
            if let Some(ref trs) = resp.tracks {
                let all_tracks = trs.results.clone();
                for (i, t) in trs.results.iter().enumerate() {
                    search.push(ListEntry {
                        title: t.display_title(),
                        subtitle: t.artist_names(),
                        badge: fmt_time(t.duration_secs()),
                        cover_path: cover_for(&lists, t.cover_url(200)),
                        is_active: lists.current_track_id.as_deref() == Some(t.id.as_str()),
                        is_liked: st.liked_ids.contains(&t.id),
                        can_like: true,
                        action: EntryAction::PlayTrackInList {
                            tracks: all_tracks.clone(),
                            index: i,
                        },
                    });
                }
            }
            if let Some(ref pls) = resp.playlists {
                for pl in pls.results.iter().take(12) {
                    search.push(ListEntry {
                        title: pl.title.clone(),
                        subtitle: format!("Плейлист · {} треков", pl.track_count),
                        badge: "Плейлист".into(),
                        cover_path: cover_for(&lists, pl.cover_url(200)),
                        is_active: false,
                        is_liked: false,
                        can_like: false,
                        action: EntryAction::OpenPlaylist {
                            owner_uid: pl.owner_uid(),
                            kind: pl.kind,
                            title: pl.title.clone(),
                        },
                    });
                }
            }
        }
        lists.search_entries = search;

        // 3. Library list
        let mut lib = Vec::new();
        if let Some((_, ref pl_tracks)) = lists.opened_playlist {
            let all_tracks = pl_tracks.clone();
            for (i, t) in pl_tracks.iter().enumerate() {
                lib.push(ListEntry {
                    title: t.display_title(),
                    subtitle: t.artist_names(),
                    badge: fmt_time(t.duration_secs()),
                    cover_path: cover_for(&lists, t.cover_url(200)),
                    is_active: lists.current_track_id.as_deref() == Some(t.id.as_str()),
                    is_liked: st.liked_ids.contains(&t.id),
                    can_like: true,
                    action: EntryAction::PlayTrackInList {
                        tracks: all_tracks.clone(),
                        index: i,
                    },
                });
            }
        } else {
            match self.active_lib_sub() {
                LibrarySubTab::Likes => {
                    let all_tracks = st.liked_tracks.clone();
                    for (i, t) in st.liked_tracks.iter().enumerate() {
                        lib.push(ListEntry {
                            title: t.display_title(),
                            subtitle: t.artist_names(),
                            badge: if st.offline_ids.contains(&t.id) {
                                "↓ Офлайн".into()
                            } else {
                                fmt_time(t.duration_secs())
                            },
                            cover_path: cover_for(&lists, t.cover_url(200)),
                            is_active: lists.current_track_id.as_deref() == Some(t.id.as_str()),
                            is_liked: true,
                            can_like: true,
                            action: EntryAction::PlayTrackInList {
                                tracks: all_tracks.clone(),
                                index: i,
                            },
                        });
                    }
                }
                LibrarySubTab::Playlists => {
                    for pl in &st.playlists {
                        lib.push(ListEntry {
                            title: pl.title.clone(),
                            subtitle: format!("{} треков", pl.track_count),
                            badge: "Открыть".into(),
                            cover_path: cover_for(&lists, pl.cover_url(200)),
                            is_active: false,
                            is_liked: false,
                            can_like: false,
                            action: EntryAction::OpenPlaylist {
                                owner_uid: pl.owner_uid(),
                                kind: pl.kind,
                                title: pl.title.clone(),
                            },
                        });
                    }
                }
                LibrarySubTab::Offline => {
                    let all_tracks: Vec<Track> =
                        st.offline_tracks.iter().map(|(t, _)| t.clone()).collect();
                    for (i, (t, sz)) in st.offline_tracks.iter().enumerate() {
                        let mb = *sz as f64 / (1024.0 * 1024.0);
                        lib.push(ListEntry {
                            title: t.display_title(),
                            subtitle: t.artist_names(),
                            badge: format!("{mb:.1} MB"),
                            cover_path: cover_for(&lists, t.cover_url(200)),
                            is_active: lists.current_track_id.as_deref() == Some(t.id.as_str()),
                            is_liked: st.liked_ids.contains(&t.id),
                            can_like: true,
                            action: EntryAction::PlayTrackInList {
                                tracks: all_tracks.clone(),
                                index: i,
                            },
                        });
                    }
                }
                LibrarySubTab::History => {
                    let all_tracks = st.history_tracks.clone();
                    for (i, t) in st.history_tracks.iter().enumerate() {
                        lib.push(ListEntry {
                            title: t.display_title(),
                            subtitle: t.artist_names(),
                            badge: fmt_time(t.duration_secs()),
                            cover_path: cover_for(&lists, t.cover_url(200)),
                            is_active: lists.current_track_id.as_deref() == Some(t.id.as_str()),
                            is_liked: st.liked_ids.contains(&t.id),
                            can_like: true,
                            action: EntryAction::PlayTrackInList {
                                tracks: all_tracks.clone(),
                                index: i,
                            },
                        });
                    }
                }
            }
        }
        lists.library_entries = lib;

        // 4. Queue list
        let mut queue = Vec::with_capacity(st.queue.len());
        for (i, t) in st.queue.iter().enumerate() {
            let is_cur = i == st.queue_index;
            let badge = if is_cur {
                "Сейчас".into()
            } else if st.ai_injected_ids.contains(&t.id) {
                "✦ AI".into()
            } else {
                String::new()
            };
            queue.push(ListEntry {
                title: t.display_title(),
                subtitle: t.artist_names(),
                badge,
                cover_path: cover_for(&lists, t.cover_url(200)),
                is_active: is_cur,
                is_liked: st.liked_ids.contains(&t.id),
                can_like: true,
                action: EntryAction::JumpQueue { index: i },
            });
        }
        lists.queue_entries = queue;

        // 5. Synchronized Karaoke Lyrics
        if let Some(ref lyr) = lists.lyrics {
            let pos = core.live_position_secs();
            if lyr.synced && !lyr.lines.is_empty() {
                let active_idx = lyr.lines.iter().rposition(|l| l.time_secs <= pos + 0.18);
                lists.lyrics_lines = lyr
                    .lines
                    .iter()
                    .enumerate()
                    .map(|(i, l)| (l.text.clone(), active_idx == Some(i)))
                    .collect();
            } else {
                lists.lyrics_lines = lyr
                    .lines
                    .iter()
                    .map(|l| (l.text.clone(), false))
                    .collect();
            }
        } else {
            lists.lyrics_lines.clear();
        }
    }

    fn sync_ui(&mut self, cx: &mut Cx) {
        let Some(core) = runtime::get_core() else {
            return;
        };
        let live_pos = core.live_position_secs();
        let st = core.state.read().clone();

        // Header status badge
        let badge_txt = if st.dj_mixing {
            "⚡ AI DJ MIX".to_string()
        } else if st.dj_enabled {
            "🎧 AI DJ".to_string()
        } else if st.wave_active {
            "🌊 Волна".to_string()
        } else {
            "Makepad 120Hz".to_string()
        };
        self.ui
            .label(cx, ids!(header_badge_label))
            .set_text(cx, &badge_txt);

        // Hero wave subtitle
        if st.wave_active && !st.wave_title.is_empty() {
            self.ui
                .label(cx, ids!(wave_hero_sub))
                .set_text(cx, &format!("Сейчас играет: {}", st.wave_title));
        }

        // Mini player & Now Playing sync
        if let Some(ref tr) = st.current_track {
            self.ui.view(cx, ids!(mini_player)).set_visible(cx, true);
            let mini_title = if st.dj_mixing {
                if let Some(ref nxt) = st.dj_next_track {
                    format!("⚡ {} ››› {}", tr.display_title(), nxt.display_title())
                } else {
                    format!("⚡ {}", tr.display_title())
                }
            } else {
                tr.display_title()
            };
            self.ui.label(cx, ids!(mini_title)).set_text(cx, &mini_title);
            self.ui
                .label(cx, ids!(mini_artist))
                .set_text(cx, &tr.artist_names());
            let play_icon = if st.is_playing { "⏸" } else { "▶" };
            self.ui
                .button(cx, ids!(btn_mini_play))
                .set_text(cx, play_icon);
            let is_liked = st.liked_ids.contains(&tr.id);
            let heart = if is_liked { "♥" } else { "♡" };
            self.ui.button(cx, ids!(btn_mini_like)).set_text(cx, heart);

            // Fullscreen Now Playing
            self.ui
                .label(cx, ids!(np_title))
                .set_text(cx, &tr.display_title());
            self.ui
                .label(cx, ids!(np_artist))
                .set_text(cx, &tr.artist_names());
            self.ui.button(cx, ids!(btn_np_like)).set_text(cx, heart);
            self.ui
                .button(cx, ids!(btn_np_play))
                .set_text(cx, play_icon);
            self.ui
                .label(cx, ids!(np_quality_label))
                .set_text(cx, if st.quality_badge.is_empty() { "FLAC" } else { &st.quality_badge });
            self.ui
                .label(cx, ids!(np_pos_label))
                .set_text(cx, &fmt_time(live_pos));
            self.ui
                .label(cx, ids!(np_dur_label))
                .set_text(cx, &fmt_time(st.duration_secs));
            if st.duration_secs > 0.5 {
                let frac = (live_pos / st.duration_secs).clamp(0.0, 1.0);
                self.ui.slider(cx, ids!(np_seek)).set_value(cx, frac);
            }
            let shuf_lbl = if st.smart_shuffle {
                "✦"
            } else if st.shuffle {
                "🔀*"
            } else {
                "🔀"
            };
            self.ui
                .button(cx, ids!(btn_np_shuffle))
                .set_text(cx, shuf_lbl);
            let rep_lbl = match st.repeat {
                RepeatMode::None => "🔁",
                RepeatMode::Playlist => "🔁*",
                RepeatMode::Track => "🔂",
            };
            self.ui
                .button(cx, ids!(btn_np_repeat))
                .set_text(cx, rep_lbl);

            // Cover art async load when path changes
            if st.current_cover_path != self.last_cover_path {
                self.last_cover_path = st.current_cover_path.clone();
                if let Some(ref p) = self.last_cover_path {
                    let _ = self
                        .ui
                        .image(cx, ids!(mini_cover))
                        .load_image_file_by_path_async(cx, p);
                    let _ = self
                        .ui
                        .image(cx, ids!(np_cover))
                        .load_image_file_by_path_async(cx, p);
                }
            }

            // Auto-fetch lyrics when track changes and lyrics view is open
            if self.lyrics_open {
                let need_fetch = LISTS.read().lyrics_track_id.as_deref() != Some(tr.id.as_str());
                if need_fetch {
                    LISTS.write().lyrics_track_id = Some(tr.id.clone());
                    let tid = tr.id.clone();
                    let core_c = core.clone();
                    runtime::spawn(async move {
                        core_c.load_lyrics(tid).await;
                    });
                }
            }
        } else {
            self.ui.view(cx, ids!(mini_player)).set_visible(cx, false);
        }

        // DJ Console & Queue telemetry
        self.ui.button(cx, ids!(btn_dj_toggle)).set_text(
            cx,
            if st.dj_enabled {
                "AI DJ: ВКЛ"
            } else {
                "AI DJ: ВЫКЛ"
            },
        );
        self.ui
            .button(cx, ids!(btn_dj_style))
            .set_text(cx, &format!("Стиль: {}", st.dj_style.label()));
        self.ui
            .button(cx, ids!(btn_dj_mode))
            .set_text(cx, &format!("Сет: {}", st.dj_set_mode.label()));
        self.ui.button(cx, ids!(btn_dj_bpm)).set_text(
            cx,
            if st.dj_beatmatch {
                "BPM: ВКЛ"
            } else {
                "BPM: ВЫКЛ"
            },
        );
        let dj_info = if !st.dj_active_fx.is_empty() {
            st.dj_active_fx.clone()
        } else if !st.dj_neural_status.is_empty() {
            st.dj_neural_status.clone()
        } else {
            "Готов к бесшовному сведению (AAudio/Oboe)".into()
        };
        self.ui
            .label(cx, ids!(dj_status_label))
            .set_text(cx, &dj_info);
        self.ui
            .label(cx, ids!(queue_count_label))
            .set_text(cx, &format!("В очереди: {} треков", st.queue.len()));

        // Library header
        let opened_pl_title = LISTS
            .read()
            .opened_playlist
            .as_ref()
            .map(|(title, _)| title.clone());
        if let Some(pl_title) = opened_pl_title {
            self.ui.button(cx, ids!(btn_lib_back)).set_visible(cx, true);
            self.ui
                .label(cx, ids!(lib_header_label))
                .set_text(cx, &pl_title);
        } else {
            self.ui
                .button(cx, ids!(btn_lib_back))
                .set_visible(cx, false);
            let sub_lbl = match self.active_lib_sub() {
                LibrarySubTab::Likes => format!("Мне нравится ({})", st.liked_tracks.len()),
                LibrarySubTab::Playlists => format!("Плейлисты ({})", st.playlists.len()),
                LibrarySubTab::Offline => format!("Офлайн ({})", st.offline_tracks.len()),
                LibrarySubTab::History => format!("История ({})", st.history_tracks.len()),
            };
            self.ui
                .label(cx, ids!(lib_header_label))
                .set_text(cx, &sub_lbl);
        }

        // Settings telemetry
        let acc_txt = if let Some(ref acc) = st.account {
            let name = acc
                .account
                .display_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&acc.account.login);
            format!("{name} (UID {})", acc.account.uid)
        } else {
            "Не авторизован".into()
        };
        self.ui
            .label(cx, ids!(account_label))
            .set_text(cx, &acc_txt);
        let q_txt = match st.settings.quality {
            AudioQuality::Lossless => "Текущее качество: FLAC (Lossless)",
            AudioQuality::High => "Текущее качество: Высокое (320 kbps)",
            AudioQuality::Standard => "Текущее качество: Стандартное (192 kbps)",
        };
        self.ui
            .label(cx, ids!(quality_status))
            .set_text(cx, q_txt);
        self.ui.button(cx, ids!(btn_norm_toggle)).set_text(
            cx,
            if st.settings.normalization {
                "Нормализация громкости R128: ВКЛ"
            } else {
                "Нормализация громкости R128: ВЫКЛ"
            },
        );
        self.ui.label(cx, ids!(eq_status)).set_text(
            cx,
            &format!(
                "32-полосный эквалайзер: {}",
                if st.settings.eq.enabled {
                    st.settings.eq.preset_name.as_str()
                } else {
                    "Выключен (Ровно)"
                }
            ),
        );

        self.ui.label(cx, ids!(theme_status)).set_text(
            cx,
            &format!("Цветовая гамма: {}", st.settings.theme_accent),
        );

        // Update lyrics highlight if open
        if self.now_playing_open && self.lyrics_open {
            self.rebuild_lists();
        }
        self.ui.redraw(cx);
    }

    fn process_notifications(&mut self, cx: &mut Cx) {
        let notifs = runtime::drain_notifications();
        if notifs.is_empty() {
            return;
        }
        let mut need_rebuild = false;
        for n in notifs {
            match n {
                CoreNotification::AuthReady(_) => {
                    self.ui.view(cx, ids!(auth_overlay)).set_visible(cx, false);
                    self.ui.label(cx, ids!(auth_error)).set_text(cx, "");
                    need_rebuild = true;
                }
                CoreNotification::AuthRequired(err) => {
                    self.ui.view(cx, ids!(auth_overlay)).set_visible(cx, true);
                    self.ui
                        .label(cx, ids!(auth_error))
                        .set_text(cx, err.as_deref().unwrap_or(""));
                }
                CoreNotification::LibraryUpdated => {
                    need_rebuild = true;
                }
                CoreNotification::LandingLoaded(l) => {
                    LISTS.write().landing = Some(l);
                    need_rebuild = true;
                }
                CoreNotification::SearchLoaded(resp) => {
                    let cnt = resp.tracks.as_ref().map(|t| t.results.len()).unwrap_or(0);
                    self.ui
                        .label(cx, ids!(search_status))
                        .set_text(cx, &format!("Найдено треков: {cnt}"));
                    LISTS.write().search_resp = Some(resp);
                    need_rebuild = true;
                }
                CoreNotification::PlaylistLoaded(pl) => {
                    let tracks: Vec<Track> =
                        pl.tracks.into_iter().filter_map(|i| i.track).collect();
                    LISTS.write().opened_playlist = Some((pl.title, tracks));
                    self.set_tab(cx, MobileTab::Library);
                    need_rebuild = true;
                }
                CoreNotification::LyricsLoaded(lyr) => {
                    LISTS.write().lyrics = Some(lyr);
                    need_rebuild = true;
                }
                CoreNotification::LyricsFailed(_) => {
                    LISTS.write().lyrics = None;
                    need_rebuild = true;
                }
                CoreNotification::CoverReady { url, path } => {
                    LISTS.write().cover_paths.insert(url, path);
                    need_rebuild = true;
                }
                CoreNotification::Toast(msg) => {
                    self.show_toast(cx, &msg);
                }
                CoreNotification::DownloadProgress { done, error, .. } => {
                    if let Some(e) = error {
                        self.show_toast(cx, &format!("Ошибка скачивания: {e}"));
                    } else if done {
                        self.show_toast(cx, "Трек сохранён в офлайн ✓");
                        need_rebuild = true;
                    }
                }
                _ => {}
            }
        }
        if need_rebuild {
            self.rebuild_lists();
        }
        self.sync_ui(cx);
    }

    fn execute_entry_action(&mut self, cx: &mut Cx, action: EntryAction) {
        let Some(core) = runtime::get_core() else {
            return;
        };
        match action {
            EntryAction::WavePreset { seeds, title } => {
                self.show_toast(cx, &format!("Запускаем волну: {title}"));
                runtime::spawn(async move {
                    core.start_wave(seeds, title).await;
                });
            }
            EntryAction::PlayTrackInList { tracks, index } => {
                runtime::spawn(async move {
                    core.play_queue(tracks, index, false).await;
                });
            }
            EntryAction::OpenPlaylist {
                owner_uid,
                kind,
                title,
            } => {
                self.show_toast(cx, &format!("Открываем плейлист: {title}"));
                runtime::spawn(async move {
                    core.load_playlist(owner_uid, kind).await;
                });
            }
            EntryAction::JumpQueue { index } => {
                runtime::spawn(async move {
                    core.jump_to_queue_index(index).await;
                });
            }
        }
    }

    fn handle_list_item_actions(
        &mut self,
        cx: &mut Cx,
        actions: &Actions,
        widget_id: &[LiveId],
        entries: Vec<ListEntry>,
    ) {
        let list = self.ui.widget(cx, widget_id).portal_list(cx, ids!(list));
        for (item_id, item) in list.items_with_actions(actions) {
            let Some(entry) = entries.get(item_id) else {
                continue;
            };
            if item.button(cx, ids!(like_btn)).clicked(actions) {
                if let EntryAction::PlayTrackInList { ref tracks, index } = entry.action {
                    if let (Some(core), Some(tr)) = (runtime::get_core(), tracks.get(index).cloned())
                    {
                        runtime::spawn(async move {
                            core.toggle_like_track(tr).await;
                        });
                    }
                } else if let EntryAction::JumpQueue { index } = entry.action {
                    if let Some(core) = runtime::get_core() {
                        let tr = core.state.read().queue.get(index).cloned();
                        if let Some(t) = tr {
                            runtime::spawn(async move {
                                core.toggle_like_track(t).await;
                            });
                        }
                    }
                }
            } else if item.button(cx, ids!(play_hit)).clicked(actions) {
                self.execute_entry_action(cx, entry.action.clone());
            }
        }
    }

    fn apply_dj_update(&self, f: impl FnOnce(&mut DjConfig)) {
        if let Some(core) = runtime::get_core() {
            let mut cfg = {
                let st = core.state.read();
                DjConfig {
                    enabled: st.dj_enabled,
                    style: st.dj_style,
                    set_mode: st.dj_set_mode,
                    transition_secs: st.dj_transition_secs,
                    beatmatch: st.dj_beatmatch,
                }
            };
            f(&mut cfg);
            runtime::spawn(async move {
                core.set_dj_config(
                    cfg.enabled,
                    cfg.style,
                    cfg.set_mode,
                    cfg.transition_secs,
                    cfg.beatmatch,
                )
                .await;
            });
        }
    }
}

impl MatchEvent for App {
    fn handle_startup(&mut self, cx: &mut Cx) {
        let data_dir = cx.os_type().get_data_dir().map(PathBuf::from);
        runtime::ensure_core_started(data_dir);
        self.tick_timer = cx.start_interval(0.25);
        self.set_tab(cx, MobileTab::Home);
    }

    fn handle_signal(&mut self, cx: &mut Cx) {
        self.process_notifications(cx);
    }

    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        let _rt_guard = runtime::tokio_rt().enter();
        // Bottom Navigation
        if self.ui.button(cx, ids!(nav_home)).clicked(actions) {
            self.set_tab(cx, MobileTab::Home);
        }
        if self.ui.button(cx, ids!(nav_search)).clicked(actions) {
            self.set_tab(cx, MobileTab::Search);
        }
        if self.ui.button(cx, ids!(nav_library)).clicked(actions) {
            self.set_tab(cx, MobileTab::Library);
        }
        if self.ui.button(cx, ids!(nav_queue)).clicked(actions) {
            self.set_tab(cx, MobileTab::Queue);
        }
        if self.ui.button(cx, ids!(nav_settings)).clicked(actions) {
            self.set_tab(cx, MobileTab::Settings);
        }

        // Auth Overlay
        if self.ui.button(cx, ids!(btn_open_oauth)).clicked(actions) {
            cx.open_url(&oauth_authorize_url(), OpenUrlInPlace::No);
        }
        let login_submitted = self.ui.button(cx, ids!(btn_login)).clicked(actions)
            || self
                .ui
                .text_input(cx, ids!(token_input))
                .returned(actions)
                .is_some();
        if login_submitted {
            let raw = self.ui.text_input(cx, ids!(token_input)).text();
            if let Some(tok) = parse_token_input(&raw) {
                self.ui
                    .label(cx, ids!(auth_error))
                    .set_text(cx, "Авторизация...");
                if let Some(core) = runtime::get_core() {
                    runtime::spawn(async move {
                        match core.login_with_token(tok).await {
                            Ok(_) => core.load_landing().await,
                            Err(e) => core.emit(CoreNotification::AuthRequired(Some(format!(
                                "Ошибка входа: {e}"
                            )))),
                        }
                    });
                }
            } else {
                self.ui
                    .label(cx, ids!(auth_error))
                    .set_text(cx, "Неверный токен — вставьте y0_... или URL целиком");
            }
        }

        // Home Wave Buttons
        if self.ui.button(cx, ids!(btn_start_wave)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                self.show_toast(cx, "Запускаем Мою волну 🌊");
                runtime::spawn(async move {
                    core.start_wave(vec!["user:onyourwave".into()], "Моя волна".into())
                        .await;
                });
            }
        }
        if self.ui.button(cx, ids!(btn_wave_energy)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                self.show_toast(cx, "Волна: Бодрое ⚡");
                runtime::spawn(async move {
                    core.start_wave(
                        vec!["user:onyourwave".into(), "moodEnergy:active".into()],
                        "Моя волна · Бодрое".into(),
                    )
                    .await;
                });
            }
        }
        if self.ui.button(cx, ids!(btn_wave_calm)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                self.show_toast(cx, "Волна: Спокойное 🌙");
                runtime::spawn(async move {
                    core.start_wave(
                        vec!["user:onyourwave".into(), "moodEnergy:calm".into()],
                        "Моя волна · Спокойное".into(),
                    )
                    .await;
                });
            }
        }
        if self
            .ui
            .button(cx, ids!(btn_wave_discovery))
            .clicked(actions)
        {
            if let Some(core) = runtime::get_core() {
                self.show_toast(cx, "Волна: Незнакомое ✨");
                runtime::spawn(async move {
                    core.start_wave(
                        vec!["user:onyourwave".into(), "diversity:discover".into()],
                        "Моя волна · Новое".into(),
                    )
                    .await;
                });
            }
        }
        if self.ui.button(cx, ids!(btn_home_likes_dj)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                let tracks = core.state.read().liked_tracks.clone();
                if !tracks.is_empty() {
                    self.show_toast(cx, "Запускаем AI DJ Mix по любимым 🎧");
                    runtime::spawn(async move {
                        core.play_queue_dj_mix(tracks, 0).await;
                    });
                }
            }
        }
        if self
            .ui
            .button(cx, ids!(btn_home_likes_smart))
            .clicked(actions)
        {
            if let Some(core) = runtime::get_core() {
                let tracks = core.state.read().liked_tracks.clone();
                if !tracks.is_empty() {
                    self.show_toast(cx, "Smart Shuffle ✦: добавляем AI-треки");
                    runtime::spawn(async move {
                        core.play_queue_smart_shuffle(tracks, Some("Мне нравится".into()))
                            .await;
                    });
                }
            }
        }

        // Search
        let search_triggered = self.ui.button(cx, ids!(btn_search_go)).clicked(actions)
            || self
                .ui
                .text_input(cx, ids!(search_input))
                .returned(actions)
                .is_some();
        if search_triggered {
            let q = self.ui.text_input(cx, ids!(search_input)).text();
            let q = q.trim().to_string();
            if !q.is_empty() {
                self.ui
                    .label(cx, ids!(search_status))
                    .set_text(cx, &format!("Ищем «{q}»..."));
                if let Some(core) = runtime::get_core() {
                    runtime::spawn(async move {
                        core.search(q, "all".into()).await;
                    });
                }
            }
        }

        // Library Subtabs & Actions
        if self.ui.button(cx, ids!(btn_lib_likes)).clicked(actions) {
            LISTS.write().opened_playlist = None;
            self.lib_sub = Some(LibrarySubTab::Likes);
            self.rebuild_lists();
            self.sync_ui(cx);
        }
        if self.ui.button(cx, ids!(btn_lib_playlists)).clicked(actions) {
            LISTS.write().opened_playlist = None;
            self.lib_sub = Some(LibrarySubTab::Playlists);
            self.rebuild_lists();
            self.sync_ui(cx);
        }
        if self.ui.button(cx, ids!(btn_lib_offline)).clicked(actions) {
            LISTS.write().opened_playlist = None;
            self.lib_sub = Some(LibrarySubTab::Offline);
            self.rebuild_lists();
            self.sync_ui(cx);
        }
        if self.ui.button(cx, ids!(btn_lib_history)).clicked(actions) {
            LISTS.write().opened_playlist = None;
            self.lib_sub = Some(LibrarySubTab::History);
            self.rebuild_lists();
            self.sync_ui(cx);
        }
        if self.ui.button(cx, ids!(btn_lib_back)).clicked(actions) {
            LISTS.write().opened_playlist = None;
            self.rebuild_lists();
            self.sync_ui(cx);
        }
        if self.ui.button(cx, ids!(btn_lib_play)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                let tracks = if let Some((_, ref t)) = LISTS.read().opened_playlist {
                    t.clone()
                } else {
                    match self.active_lib_sub() {
                        LibrarySubTab::Likes => core.state.read().liked_tracks.clone(),
                        LibrarySubTab::Offline => core
                            .state
                            .read()
                            .offline_tracks
                            .iter()
                            .map(|(t, _)| t.clone())
                            .collect(),
                        LibrarySubTab::History => core.state.read().history_tracks.clone(),
                        LibrarySubTab::Playlists => Vec::new(),
                    }
                };
                if !tracks.is_empty() {
                    runtime::spawn(async move {
                        core.play_queue(tracks, 0, false).await;
                    });
                }
            }
        }
        if self.ui.button(cx, ids!(btn_lib_smart)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                let tracks = if let Some((_, ref t)) = LISTS.read().opened_playlist {
                    t.clone()
                } else {
                    core.state.read().liked_tracks.clone()
                };
                if !tracks.is_empty() {
                    self.show_toast(cx, "Smart Shuffle ✦ запущен");
                    runtime::spawn(async move {
                        core.play_queue_smart_shuffle(tracks, None).await;
                    });
                }
            }
        }
        if self.ui.button(cx, ids!(btn_lib_dj)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                let tracks = if let Some((_, ref t)) = LISTS.read().opened_playlist {
                    t.clone()
                } else {
                    core.state.read().liked_tracks.clone()
                };
                if !tracks.is_empty() {
                    self.show_toast(cx, "Club AI DJ Mix запущен ⚡");
                    runtime::spawn(async move {
                        core.play_queue_dj_mix(tracks, 0).await;
                    });
                }
            }
        }

        // Queue & AI DJ Console
        if self.ui.button(cx, ids!(btn_dj_toggle)).clicked(actions) {
            self.apply_dj_update(|c| c.enabled = !c.enabled);
        }
        if self.ui.button(cx, ids!(btn_dj_style)).clicked(actions) {
            self.apply_dj_update(|c| {
                c.style = match c.style {
                    DjTransitionStyle::Auto => DjTransitionStyle::ClubPhrase,
                    DjTransitionStyle::ClubPhrase => DjTransitionStyle::EchoDrop,
                    DjTransitionStyle::EchoDrop => DjTransitionStyle::FilterSweep,
                    DjTransitionStyle::FilterSweep => DjTransitionStyle::RollDrop,
                    DjTransitionStyle::RollDrop => DjTransitionStyle::Auto,
                };
            });
        }
        if self.ui.button(cx, ids!(btn_dj_mode)).clicked(actions) {
            self.apply_dj_update(|c| {
                c.set_mode = match c.set_mode {
                    DjSetMode::Party => DjSetMode::FullTrack,
                    DjSetMode::FullTrack => DjSetMode::Party,
                };
            });
        }
        if self.ui.button(cx, ids!(btn_dj_bpm)).clicked(actions) {
            self.apply_dj_update(|c| c.beatmatch = !c.beatmatch);
        }
        if self.ui.button(cx, ids!(btn_dj_mix_now)).clicked(actions)
            || self.ui.button(cx, ids!(btn_np_dj_now)).clicked(actions)
        {
            if let Some(core) = runtime::get_core() {
                self.show_toast(cx, "Сводим следующий трек ⚡");
                runtime::spawn(async move {
                    core.trigger_dj_mix_now().await;
                });
            }
        }
        if self.ui.button(cx, ids!(btn_queue_ai)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                self.show_toast(cx, "Подбираем +AI треки в очередь ✦");
                runtime::spawn(async move {
                    core.inject_smart_shuffle_tracks(None).await;
                });
            }
        }
        if self.ui.button(cx, ids!(btn_queue_clear)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                core.clear_upcoming_queue();
                self.rebuild_lists();
                self.sync_ui(cx);
            }
        }

        // Settings
        if self.ui.button(cx, ids!(btn_logout)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                core.logout();
                self.ui.view(cx, ids!(auth_overlay)).set_visible(cx, true);
            }
        }
        if self.ui.button(cx, ids!(btn_q_lossless)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                core.set_quality(AudioQuality::Lossless);
                self.sync_ui(cx);
            }
        }
        if self.ui.button(cx, ids!(btn_q_high)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                core.set_quality(AudioQuality::High);
                self.sync_ui(cx);
            }
        }
        if self.ui.button(cx, ids!(btn_q_normal)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                core.set_quality(AudioQuality::Standard);
                self.sync_ui(cx);
            }
        }
        if self.ui.button(cx, ids!(btn_norm_toggle)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                let next = !core.state.read().settings.normalization;
                core.set_normalization(next);
                self.sync_ui(cx);
            }
        }
        for (btn_id, preset) in [
            (ids!(btn_eq_flat), "flat"),
            (ids!(btn_eq_bass), "bass"),
            (ids!(btn_eq_club), "club"),
            (ids!(btn_eq_vocal), "vocal"),
            (ids!(btn_eq_rock), "rock"),
            (ids!(btn_eq_night), "night"),
        ] {
            if self.ui.button(cx, btn_id).clicked(actions) {
                if let Some(core) = runtime::get_core() {
                    core.set_eq(eq_preset(preset));
                    self.show_toast(cx, &format!("EQ пресет: {preset}"));
                    self.sync_ui(cx);
                }
            }
        }

        for (btn_id, accent_id, accent_name) in [
            (ids!(btn_th_gold), "gold", "Золото"),
            (ids!(btn_th_emerald), "emerald", "Изумруд"),
            (ids!(btn_th_amethyst), "amethyst", "Аметист"),
            (ids!(btn_th_ruby), "ruby", "Рубин"),
            (ids!(btn_th_cyber), "cyber", "Кибер"),
            (ids!(btn_th_sunset), "sunset", "Закат"),
            (ids!(btn_th_mono), "mono", "Монохром"),
        ] {
            if self.ui.button(cx, btn_id).clicked(actions) {
                if let Some(core) = runtime::get_core() {
                    let bg = core.state.read().settings.theme_bg.clone();
                    core.set_theme(accent_id.into(), bg);
                    self.show_toast(cx, &format!("Тема: {accent_name}"));
                    self.sync_ui(cx);
                }
            }
        }

        // Mini-player & Fullscreen Now Playing Controls
        if self.ui.button(cx, ids!(mini_open_btn)).clicked(actions) {
            self.now_playing_open = true;
            self.ui
                .view(cx, ids!(now_playing_overlay))
                .set_visible(cx, true);
            self.sync_ui(cx);
        }
        if self.ui.button(cx, ids!(btn_np_close)).clicked(actions) {
            self.now_playing_open = false;
            self.ui
                .view(cx, ids!(now_playing_overlay))
                .set_visible(cx, false);
            self.ui.redraw(cx);
        }
        if self.ui.button(cx, ids!(btn_np_lyrics)).clicked(actions) {
            self.lyrics_open = !self.lyrics_open;
            self.ui
                .view(cx, ids!(np_cover_stage))
                .set_visible(cx, !self.lyrics_open);
            self.ui
                .view(cx, ids!(np_lyrics_stage))
                .set_visible(cx, self.lyrics_open);
            self.sync_ui(cx);
        }
        if self.ui.button(cx, ids!(btn_mini_play)).clicked(actions)
            || self.ui.button(cx, ids!(btn_np_play)).clicked(actions)
        {
            if let Some(core) = runtime::get_core() {
                core.toggle_play_pause();
                self.sync_ui(cx);
            }
        }
        if self.ui.button(cx, ids!(btn_mini_next)).clicked(actions)
            || self.ui.button(cx, ids!(btn_np_next)).clicked(actions)
        {
            if let Some(core) = runtime::get_core() {
                runtime::spawn(async move {
                    core.next_track().await;
                });
            }
        }
        if self.ui.button(cx, ids!(btn_np_prev)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                runtime::spawn(async move {
                    core.prev_track().await;
                });
            }
        }
        if self.ui.button(cx, ids!(btn_mini_like)).clicked(actions)
            || self.ui.button(cx, ids!(btn_np_like)).clicked(actions)
        {
            if let Some(core) = runtime::get_core() {
                let tr = core.state.read().current_track.clone();
                if let Some(t) = tr {
                    runtime::spawn(async move {
                        core.toggle_like_track(t).await;
                    });
                }
            }
        }
        if self.ui.button(cx, ids!(btn_np_shuffle)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                runtime::spawn(async move {
                    core.cycle_shuffle_mode(None).await;
                });
            }
        }
        if self.ui.button(cx, ids!(btn_np_repeat)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                let next = core.state.read().repeat.cycle();
                core.set_repeat(next);
                self.sync_ui(cx);
            }
        }
        if self.ui.button(cx, ids!(btn_np_offline)).clicked(actions) {
            if let Some(core) = runtime::get_core() {
                let tr = core.state.read().current_track.clone();
                if let Some(t) = tr {
                    self.show_toast(cx, "Скачиваем трек в офлайн...");
                    runtime::spawn(async move {
                        core.download_offline_track(t).await;
                    });
                }
            }
        }
        if let Some(val) = self.ui.slider(cx, ids!(np_seek)).slided(actions) {
            if let Some(core) = runtime::get_core() {
                let dur = core.state.read().duration_secs;
                if dur > 0.5 {
                    let target = val.clamp(0.0, 1.0) * dur;
                    runtime::spawn(async move {
                        core.seek_secs(target).await;
                    });
                }
            }
        }

        // PortalList Row Actions
        let home_entries = LISTS.read().home_entries.clone();
        self.handle_list_item_actions(cx, actions, ids!(home_list), home_entries);

        let search_entries = LISTS.read().search_entries.clone();
        self.handle_list_item_actions(cx, actions, ids!(search_list), search_entries);

        let library_entries = LISTS.read().library_entries.clone();
        self.handle_list_item_actions(cx, actions, ids!(library_list), library_entries);

        let queue_entries = LISTS.read().queue_entries.clone();
        self.handle_list_item_actions(cx, actions, ids!(queue_list), queue_entries);
    }
}

impl AppMain for App {
    fn script_mod(vm: &mut ScriptVm) -> ScriptValue {
        crate::makepad_widgets::script_mod(vm);
        self::script_mod(vm)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event) {
        if self.tick_timer.is_event(event).is_some() {
            if self.toast_ticks > 0 {
                self.toast_ticks -= 1;
                if self.toast_ticks == 0 {
                    self.ui.view(cx, ids!(toast_bar)).set_visible(cx, false);
                }
            }
            self.process_notifications(cx);
            self.sync_ui(cx);
        }
        self.match_event(cx, event);
        self.ui.handle_event(cx, event, &mut Scope::empty());
    }
}
