use super::types::*;
use super::YmApp;
use crate::icons::{icon, Icon};
use crate::theme;
use crate::widgets::soft_card_shadow;
use gpui::{
    div, prelude::*, px, rgb, rgba, Context, FontWeight, MouseButton, SharedString,
};
use std::collections::HashSet;
use ym_core::CoreNotification;

#[derive(Debug, Clone)]
pub(super) enum PowerAction {
    Navigate(Page),
    PlayTrack(ym_api::Track),
    StartWaveStation { seed: String, title: String },
    TogglePlayPause,
    NextTrack,
    ToggleShuffle,
    ToggleFullscreen,
    TogglePipLyrics,
    ToggleCycleAbLoop,
    ExportBackup,
    StartJamHost,
    OpenSearch(String),
}

#[derive(Debug, Clone)]
pub(super) struct PowerBarItem {
    pub(super) icon: Icon,
    pub(super) title: String,
    pub(super) subtitle: String,
    pub(super) badge: &'static str,
    pub(super) action: PowerAction,
}

fn fuzzy_match_score(haystack_lower: &str, query_lower: &str, allow_subseq: bool) -> Option<u8> {
    if query_lower.is_empty() {
        return Some(1);
    }
    if haystack_lower == query_lower {
        return Some(5);
    }
    if haystack_lower.starts_with(query_lower) {
        return Some(4);
    }
    if haystack_lower.contains(query_lower) {
        return Some(3);
    }
    let mut token_count = 0usize;
    let mut all_tokens_hit = true;
    for tok in query_lower.split_whitespace() {
        token_count += 1;
        if !haystack_lower.contains(tok) {
            all_tokens_hit = false;
            break;
        }
    }
    if token_count > 1 && all_tokens_hit {
        return Some(2);
    }
    if allow_subseq && token_count == 1 && query_lower.chars().count() >= 2 {
        let mut q_chars = query_lower.chars().peekable();
        for ch in haystack_lower.chars() {
            if q_chars.peek() == Some(&ch) {
                q_chars.next();
                if q_chars.peek().is_none() {
                    return Some(1);
                }
            }
        }
    }
    None
}

fn station_kind_label(item_type: &str) -> &'static str {
    match item_type {
        "micro-genre" => "Микрожанр",
        "genre" => "Жанр",
        "mood" => "Настроение",
        "activity" => "Занятие",
        "epoch" => "Эпоха",
        "language" => "Язык",
        "personal" => "Персональная волна",
        "generative" => "Нейромузыка",
        _ => "Станция волны",
    }
}

impl YmApp {
    pub(super) fn power_bar_items(&self) -> Vec<PowerBarItem> {
        let raw_query = self.power_bar_query.trim();
        let query = raw_query.to_lowercase();

        let play_title = if self.ui.is_playing {
            "Пауза"
        } else {
            "Воспроизвести"
        };
        let play_icon = if self.ui.is_playing {
            Icon::Pause
        } else {
            Icon::Play
        };
        let play_sub = self
            .ui
            .current_track
            .as_ref()
            .map(|t| format!("{} · {}", t.display_title(), t.artist_names()))
            .unwrap_or_else(|| "Переключить воспроизведение".to_string());

        let ab_sub = match (self.ui.ab_loop_a, self.ui.ab_loop_b) {
            (Some(a), Some(b)) => format!(
                "Активна ({} – {}) · нажми для сброса",
                theme::format_mmss(a),
                theme::format_mmss(b)
            ),
            (Some(a), None) => format!("Точка A: {} · задать точку B", theme::format_mmss(a)),
            _ => "Задать точку A для зацикливания отрезка".to_string(),
        };

        let shuffle_sub = if self.ui.smart_shuffle {
            "Сейчас: Умное перемешивание"
        } else if self.ui.shuffle {
            "Сейчас: Случайный порядок"
        } else {
            "Переключить случайный / умный порядок"
        };

        if query.is_empty() {
            return vec![
                PowerBarItem {
                    icon: Icon::Wave,
                    title: "Моя волна".to_string(),
                    subtitle: "Персональный поток и 700+ станций".to_string(),
                    badge: "Команда",
                    action: PowerAction::Navigate(Page::Wave),
                },
                PowerBarItem {
                    icon: Icon::Sliders,
                    title: "Модули".to_string(),
                    subtitle: "Настройка расширений и функций Noctune".to_string(),
                    badge: "Команда",
                    action: PowerAction::Navigate(Page::Modules),
                },
                PowerBarItem {
                    icon: Icon::History,
                    title: "Статистика".to_string(),
                    subtitle: "История и аналитика прослушиваний".to_string(),
                    badge: "Команда",
                    action: PowerAction::Navigate(Page::Stats),
                },
                PowerBarItem {
                    icon: Icon::Star,
                    title: "AI-плейлист".to_string(),
                    subtitle: "Генерация плейлиста по текстовому описанию".to_string(),
                    badge: "Команда",
                    action: PowerAction::Navigate(Page::AiPlaylist),
                },
                PowerBarItem {
                    icon: Icon::Eq,
                    title: "Эквалайзер".to_string(),
                    subtitle: "10-полосный параметрический EQ".to_string(),
                    badge: "Команда",
                    action: PowerAction::Navigate(Page::Eq),
                },
                PowerBarItem {
                    icon: Icon::Settings,
                    title: "Настройки".to_string(),
                    subtitle: "Звук, тема оформления, кэш и аккаунт".to_string(),
                    badge: "Команда",
                    action: PowerAction::Navigate(Page::Settings),
                },
                PowerBarItem {
                    icon: play_icon,
                    title: play_title.to_string(),
                    subtitle: play_sub,
                    badge: "Команда",
                    action: PowerAction::TogglePlayPause,
                },
                PowerBarItem {
                    icon: Icon::Fullscreen,
                    title: "Полноэкранный режим".to_string(),
                    subtitle: "Обложка и синхронный текст во всё окно".to_string(),
                    badge: "Команда",
                    action: PowerAction::ToggleFullscreen,
                },
                PowerBarItem {
                    icon: Icon::Lyrics,
                    title: "PiP текст".to_string(),
                    subtitle: "Плавающее мини-окно с текстом песни".to_string(),
                    badge: "Команда",
                    action: PowerAction::TogglePipLyrics,
                },
                PowerBarItem {
                    icon: Icon::Offline,
                    title: "Сохранить бэкап".to_string(),
                    subtitle: "Экспорт настроек, тегов и оценок в JSON".to_string(),
                    badge: "Команда",
                    action: PowerAction::ExportBackup,
                },
                PowerBarItem {
                    icon: Icon::Link,
                    title: "Создать Jam-комнату".to_string(),
                    subtitle: "Совместное прослушивание в реальном времени".to_string(),
                    badge: "Команда",
                    action: PowerAction::StartJamHost,
                },
            ];
        }

        let mut items: Vec<PowerBarItem> = Vec::with_capacity(14);

        // 1. App commands & pages
        let commands: Vec<(&str, &str, String, Icon, PowerAction)> = vec![
            (
                "Главная",
                "главная home main старт рекомендации витрина",
                "Рекомендации, чарты и новые релизы".to_string(),
                Icon::Home,
                PowerAction::Navigate(Page::Home),
            ),
            (
                "Моя волна",
                "моя волна wave поток радио станции rotor",
                "Персональный поток и 700+ станций".to_string(),
                Icon::Wave,
                PowerAction::Navigate(Page::Wave),
            ),
            (
                "AI-плейлист",
                "ai-плейлист ai playlist ии генерация плейлист студия",
                "Генерация плейлиста по описанию".to_string(),
                Icon::Star,
                PowerAction::Navigate(Page::AiPlaylist),
            ),
            (
                "Модули",
                "модули modules плагины расширения spicetify",
                "Настройка расширений и функций Noctune".to_string(),
                Icon::Sliders,
                PowerAction::Navigate(Page::Modules),
            ),
            (
                "Статистика",
                "статистика stats аналитика история топ прослушивания",
                "История и аналитика прослушиваний".to_string(),
                Icon::History,
                PowerAction::Navigate(Page::Stats),
            ),
            (
                "Настройки",
                "настройки settings параметры тема кэш качество звук",
                "Звук, тема оформления, кэш и аккаунт".to_string(),
                Icon::Settings,
                PowerAction::Navigate(Page::Settings),
            ),
            (
                "Эквалайзер",
                "эквалайзер eq equalizer звук частоты бас пресеты",
                "10-полосный параметрический EQ".to_string(),
                Icon::Eq,
                PowerAction::Navigate(Page::Eq),
            ),
            (
                play_title,
                "пауза воспроизвести играть стоп play pause toggle",
                play_sub,
                play_icon,
                PowerAction::TogglePlayPause,
            ),
            (
                "Следующий трек",
                "следующий трек пропустить скип next skip track",
                "Переключить на следующий трек в очереди".to_string(),
                Icon::Next,
                PowerAction::NextTrack,
            ),
            (
                "Случайный порядок",
                "случайный порядок перемешать шафл shuffle smart",
                shuffle_sub.to_string(),
                Icon::Shuffle,
                PowerAction::ToggleShuffle,
            ),
            (
                "Полный экран",
                "полный экран полноэкранный режим fullscreen f11 караоке",
                "Обложка и синхронный текст во всё окно".to_string(),
                Icon::Fullscreen,
                PowerAction::ToggleFullscreen,
            ),
            (
                "PiP текст",
                "pip текст лирика мини окно плавающий текст lyrics",
                "Плавающее мини-окно с текстом песни".to_string(),
                Icon::Lyrics,
                PowerAction::TogglePipLyrics,
            ),
            (
                "A–B петля",
                "a–b петля a-b ab loop повтор отрезок цикл фрагмент",
                ab_sub,
                Icon::Repeat,
                PowerAction::ToggleCycleAbLoop,
            ),
            (
                "Бэкап",
                "бэкап backup экспорт сохранить резервная копия json",
                "Экспорт настроек, тегов и оценок в JSON".to_string(),
                Icon::Offline,
                PowerAction::ExportBackup,
            ),
            (
                "Jam комната",
                "jam комната джем совместное прослушивание хост сеть",
                "Создать комнату совместного прослушивания".to_string(),
                Icon::Link,
                PowerAction::StartJamHost,
            ),
        ];

        let mut matched_cmds: Vec<(u8, PowerBarItem)> = Vec::new();
        for (title, keywords, subtitle, ic, action) in commands {
            let title_lower = title.to_lowercase();
            let title_score = fuzzy_match_score(&title_lower, &query, true).unwrap_or(0);
            let kw_score = fuzzy_match_score(keywords, &query, false).unwrap_or(0);
            let best = title_score.max(kw_score);
            if best > 0 {
                matched_cmds.push((
                    best,
                    PowerBarItem {
                        icon: ic,
                        title: title.to_string(),
                        subtitle,
                        badge: "Команда",
                        action,
                    },
                ));
            }
        }
        matched_cmds.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, item) in matched_cmds.into_iter().take(5) {
            items.push(item);
        }

        // 2. Tracks: liked_tracks + history_tracks + queue (deduped by track.id, up to 6)
        let tag_query = query.strip_prefix('#').unwrap_or(&query);
        let mut seen_tracks: HashSet<&str> = HashSet::new();
        let mut matched_tracks: Vec<(u8, PowerBarItem)> = Vec::new();
        for track in self
            .ui
            .liked_tracks
            .iter()
            .chain(self.ui.history_tracks.iter())
            .chain(self.ui.queue.iter())
        {
            if track.id.is_empty() || !seen_tracks.insert(track.id.as_str()) {
                continue;
            }
            let display_title = track.display_title();
            let artists = track.artist_names();
            let album = track.album_title();
            let tags = self.ui.track_tags.get(&track.id);

            let title_lower = display_title.to_lowercase();
            let artist_lower = artists.to_lowercase();
            let album_lower = album.to_lowercase();

            let mut best = fuzzy_match_score(&title_lower, &query, false).unwrap_or(0);
            if let Some(s) = fuzzy_match_score(&artist_lower, &query, false) {
                best = best.max(s);
            }
            if !album_lower.is_empty() {
                if let Some(s) = fuzzy_match_score(&album_lower, &query, false) {
                    best = best.max(s.saturating_sub(1).max(1));
                }
            }
            if let Some(tag_list) = tags {
                for tg in tag_list {
                    let tg_lower = tg.to_lowercase();
                    if let Some(s) = fuzzy_match_score(&tg_lower, tag_query, false) {
                        best = best.max(s);
                    }
                }
            }
            if best == 0 {
                let combined = format!("{title_lower} {artist_lower} {album_lower}");
                if let Some(s) = fuzzy_match_score(&combined, &query, false) {
                    best = s;
                }
            }

            if best > 0 {
                let subtitle = if let Some(tag_list) = tags.filter(|t| !t.is_empty()) {
                    let tag_str = tag_list
                        .iter()
                        .take(3)
                        .map(|t| format!("#{t}"))
                        .collect::<Vec<_>>()
                        .join(" ");
                    format!("{artists} · {tag_str}")
                } else if !album.is_empty() {
                    format!("{artists} · {album}")
                } else {
                    artists
                };
                matched_tracks.push((
                    best,
                    PowerBarItem {
                        icon: Icon::Note,
                        title: display_title,
                        subtitle,
                        badge: "Трек",
                        action: PowerAction::PlayTrack(track.clone()),
                    },
                ));
            }
        }
        matched_tracks.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, item) in matched_tracks.into_iter().take(6) {
            items.push(item);
        }

        // 3. Playlists (up to 3)
        let mut matched_playlists: Vec<(u8, PowerBarItem)> = Vec::new();
        for pl in &self.ui.playlists {
            let owner = pl.owner_uid();
            let display = self.item_display_name(&playlist_key(owner, pl.kind), &pl.title);
            let disp_lower = display.to_lowercase();
            let orig_lower = pl.title.to_lowercase();
            let mut best = fuzzy_match_score(&disp_lower, &query, false).unwrap_or(0);
            if orig_lower != disp_lower {
                best = best.max(fuzzy_match_score(&orig_lower, &query, false).unwrap_or(0));
            }
            if best == 0 {
                if let Some(ref desc) = pl.description {
                    let desc_lower = desc.to_lowercase();
                    if fuzzy_match_score(&desc_lower, &query, false).is_some() {
                        best = 1;
                    }
                }
            }
            if best > 0 {
                let count = if pl.track_count > 0 {
                    pl.track_count as usize
                } else {
                    pl.tracks.len()
                };
                matched_playlists.push((
                    best,
                    PowerBarItem {
                        icon: Icon::Playlist,
                        title: display,
                        subtitle: format!("{count} треков"),
                        badge: "Плейлист",
                        action: PowerAction::Navigate(Page::Playlist {
                            owner_uid: owner,
                            kind: pl.kind,
                        }),
                    },
                ));
            }
        }
        matched_playlists.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, item) in matched_playlists.into_iter().take(3) {
            items.push(item);
        }

        // 4. Liked albums (up to 2)
        let mut matched_albums: Vec<(u8, PowerBarItem)> = Vec::new();
        for alb in &self.ui.liked_albums {
            let display = self.item_display_name(&album_key(&alb.id), &alb.title);
            let artists = alb.artist_names();
            let disp_lower = display.to_lowercase();
            let orig_lower = alb.title.to_lowercase();
            let art_lower = artists.to_lowercase();
            let mut best = fuzzy_match_score(&disp_lower, &query, false).unwrap_or(0);
            if orig_lower != disp_lower {
                best = best.max(fuzzy_match_score(&orig_lower, &query, false).unwrap_or(0));
            }
            if !art_lower.is_empty() {
                best = best.max(fuzzy_match_score(&art_lower, &query, false).unwrap_or(0));
            }
            if best == 0 {
                let combined = format!("{disp_lower} {art_lower}");
                if let Some(s) = fuzzy_match_score(&combined, &query, false) {
                    best = s;
                }
            }
            if best > 0 {
                let subtitle = match (artists.is_empty(), alb.year) {
                    (false, Some(y)) => format!("{artists} · {y}"),
                    (false, None) => artists,
                    (true, Some(y)) => format!("Альбом · {y}"),
                    (true, None) => "Альбом".to_string(),
                };
                matched_albums.push((
                    best,
                    PowerBarItem {
                        icon: Icon::Library,
                        title: display,
                        subtitle,
                        badge: "Альбом",
                        action: PowerAction::Navigate(Page::Album(alb.id.clone())),
                    },
                ));
            }
        }
        matched_albums.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, item) in matched_albums.into_iter().take(2) {
            items.push(item);
        }

        // 5. Liked artists (up to 2)
        let mut matched_artists: Vec<(u8, PowerBarItem)> = Vec::new();
        for art in &self.ui.liked_artists {
            let name_lower = art.name.to_lowercase();
            let mut best = fuzzy_match_score(&name_lower, &query, false).unwrap_or(0);
            if best == 0 && !art.genres.is_empty() {
                let genres_lower = art.genres.join(" ").to_lowercase();
                if fuzzy_match_score(&genres_lower, &query, false).is_some() {
                    best = 1;
                }
            }
            if best > 0 {
                let subtitle = if art.genres.is_empty() {
                    "Артист".to_string()
                } else {
                    art.genres
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                matched_artists.push((
                    best,
                    PowerBarItem {
                        icon: Icon::Artist,
                        title: art.name.clone(),
                        subtitle,
                        badge: "Артист",
                        action: PowerAction::Navigate(Page::Artist(art.id.clone())),
                    },
                ));
            }
        }
        matched_artists.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, item) in matched_artists.into_iter().take(2) {
            items.push(item);
        }

        // 6. Rotor Wave stations (700+ stations, up to 3)
        let mut seen_seeds: HashSet<String> = HashSet::new();
        let mut matched_stations: Vec<(u8, PowerBarItem)> = Vec::new();
        for st in &self.rotor_stations {
            let seed = st.seed();
            if seed.is_empty() || !seen_seeds.insert(seed.clone()) {
                continue;
            }
            let name_lower = st.station.name.to_lowercase();
            let tag_lower = st.station.id.tag.to_lowercase();
            let mut best = fuzzy_match_score(&name_lower, &query, false).unwrap_or(0);
            best = best.max(fuzzy_match_score(&tag_lower, &query, false).unwrap_or(0));
            if best == 0 {
                if let Some(ref rup) = st.rup_title {
                    let rup_lower = rup.to_lowercase();
                    if let Some(s) = fuzzy_match_score(&rup_lower, &query, false) {
                        best = s;
                    }
                }
            }
            if best == 0 {
                if let Some(ref desc) = st.rup_description {
                    let desc_lower = desc.to_lowercase();
                    if fuzzy_match_score(&desc_lower, &query, false).is_some() {
                        best = 1;
                    }
                }
            }
            if best > 0 {
                let kind_lbl = station_kind_label(&st.station.id.item_type);
                let subtitle = st
                    .rup_description
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("{kind_lbl} · {}", st.station.id.tag));
                matched_stations.push((
                    best,
                    PowerBarItem {
                        icon: Icon::Wave,
                        title: st.station.name.clone(),
                        subtitle,
                        badge: "Станция",
                        action: PowerAction::StartWaveStation {
                            seed,
                            title: st.station.name.clone(),
                        },
                    },
                ));
            }
        }
        matched_stations.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, item) in matched_stations.into_iter().take(3) {
            items.push(item);
        }

        // Reserve final slot so total never exceeds 14 and search fallback is always included
        items.truncate(13);
        items.push(PowerBarItem {
            icon: Icon::Search,
            title: format!("Искать «{raw_query}» в Яндекс Музыке"),
            subtitle: "Открыть полный поиск по каталогу".to_string(),
            badge: "Поиск",
            action: PowerAction::OpenSearch(raw_query.to_string()),
        });

        items
    }

    pub(super) fn execute_power_action(&mut self, action: PowerAction, cx: &mut Context<Self>) {
        self.power_bar_open = false;
        self.power_bar_query.clear();
        self.power_bar_selected = 0;
        self.active_field = ActiveField::None;

        match action {
            PowerAction::Navigate(page) => {
                self.navigate(page, cx);
            }
            PowerAction::PlayTrack(track) => {
                self.play_list(vec![track], 0, cx);
            }
            PowerAction::StartWaveStation { seed, title } => {
                self.start_wave(vec![seed], title, cx);
            }
            PowerAction::TogglePlayPause => {
                self.core.toggle_play_pause();
                cx.notify();
            }
            PowerAction::NextTrack => {
                let c = self.core.clone();
                self.rt.spawn(async move { c.next_track().await });
                cx.notify();
            }
            PowerAction::ToggleShuffle => {
                let c = self.core.clone();
                self.rt.spawn(async move { c.cycle_shuffle_mode(None).await });
                cx.notify();
            }
            PowerAction::ToggleFullscreen => {
                self.fullscreen = !self.fullscreen;
                if self.fullscreen {
                    self.ensure_lyrics_for_current();
                }
                cx.notify();
            }
            PowerAction::TogglePipLyrics => {
                self.toggle_pip_lyrics(cx);
            }
            PowerAction::ToggleCycleAbLoop => {
                self.core.cycle_ab_loop();
                let (a, b) = {
                    let st = self.core.state.read();
                    (st.ab_loop_a, st.ab_loop_b)
                };
                self.ui.ab_loop_a = a;
                self.ui.ab_loop_b = b;
                match (a, b) {
                    (Some(a), Some(b)) => self.show_toast(format!(
                        "A–B петля: {} – {}",
                        theme::format_mmss(a),
                        theme::format_mmss(b)
                    )),
                    (Some(a), None) => {
                        self.show_toast(format!("A–B петля: точка A ({})", theme::format_mmss(a)))
                    }
                    _ => self.show_toast("A–B петля сброшена"),
                }
                cx.notify();
            }
            PowerAction::ExportBackup => {
                let c = self.core.clone();
                self.rt.spawn(async move {
                    if let Err(e) = c.export_backup_to_downloads() {
                        c.emit(CoreNotification::Toast(format!("Ошибка бэкапа: {e}")));
                    }
                });
                cx.notify();
            }
            PowerAction::StartJamHost => {
                self.core.start_jam_host();
                cx.notify();
            }
            PowerAction::OpenSearch(query) => {
                self.search_query = query;
                self.submit_search(cx);
            }
        }
    }

    pub(super) fn power_bar_move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.power_bar_items().len();
        if count == 0 {
            self.power_bar_selected = 0;
            cx.notify();
            return;
        }
        let cur = self.power_bar_selected.min(count - 1) as isize;
        self.power_bar_selected = (cur + delta).rem_euclid(count as isize) as usize;
        cx.notify();
    }

    pub(super) fn power_bar_confirm(&mut self, cx: &mut Context<Self>) {
        let items = self.power_bar_items();
        if items.is_empty() {
            self.power_bar_open = false;
            self.power_bar_query.clear();
            self.power_bar_selected = 0;
            self.active_field = ActiveField::None;
            cx.notify();
            return;
        }
        let idx = self.power_bar_selected.min(items.len() - 1);
        if let Some(item) = items.into_iter().nth(idx) {
            self.execute_power_action(item.action, cx);
        }
    }

    pub(super) fn render_power_bar(&self, cx: &mut Context<Self>) -> gpui::Div {
        let items = self.power_bar_items();
        let total = items.len();
        let selected_idx = if total == 0 {
            0
        } else {
            self.power_bar_selected.min(total - 1)
        };
        let query_empty = self.power_bar_query.is_empty();
        let accent = theme::accent_gold();
        let max_modal_w = (self.viewport_w - 32.0).max(320.0);

        // Search input header
        let search_header = div()
            .id("power_bar_input")
            .w_full()
            .px_4()
            .py(px(14.))
            .flex()
            .items_center()
            .gap_3()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.focus_handle.focus(window, cx);
                    this.active_field = ActiveField::PowerBar;
                    cx.notify();
                }),
            )
            .child(icon(
                Icon::Search,
                17.0,
                if query_empty {
                    theme::text_secondary()
                } else {
                    accent
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(1.))
                    .when(query_empty, |d| {
                        d.child(
                            div()
                                .w(px(1.5))
                                .h(px(18.))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(accent),
                        )
                        .child(
                            div()
                                .ml(px(4.))
                                .truncate()
                                .text_base()
                                .text_color(theme::text_muted())
                                .child("Команды, треки, теги, плейлисты и станции..."),
                        )
                    })
                    .when(!query_empty, |d| {
                        d.child(
                            div()
                                .truncate()
                                .text_base()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::white())
                                .child(self.power_bar_query.clone()),
                        )
                        .child(
                            div()
                                .w(px(1.5))
                                .h(px(18.))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(accent),
                        )
                    }),
            )
            .when(!query_empty, |d| {
                d.child(
                    div()
                        .id("power_bar_clear")
                        .p_1()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff14)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.power_bar_query.clear();
                            this.power_bar_selected = 0;
                            cx.notify();
                        }))
                        .child(icon(Icon::Close, 13.0, theme::text_muted())),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .px_2()
                    .py_0p5()
                    .rounded(px(5.))
                    .bg(rgba(0xffffff0a))
                    .border_1()
                    .border_color(theme::hairline())
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_muted())
                    .whitespace_nowrap()
                    .child("Esc"),
            );

        // Results list
        let mut list = div()
            .id("power_bar_list")
            .w_full()
            .max_h(px(440.))
            .overflow_y_scroll()
            .p_1p5()
            .flex()
            .flex_col()
            .gap_0p5();

        for (idx, item) in items.into_iter().enumerate() {
            let is_selected = idx == selected_idx;
            let action = item.action.clone();
            let has_sub = !item.subtitle.is_empty();

            list = list.child(
                div()
                    .id(SharedString::from(format!("power_bar_row_{idx}")))
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .bg(if is_selected {
                        rgba(0xffffff14)
                    } else {
                        rgba(0x00000000)
                    })
                    .when(!is_selected, |d| d.hover(|s| s.bg(rgba(0xffffff0c))))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_3()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.execute_power_action(action.clone(), cx);
                    }))
                    .child(
                        div()
                            .size(px(28.))
                            .flex_shrink_0()
                            .rounded(px(6.))
                            .bg(if is_selected {
                                rgba(0xffffff12)
                            } else {
                                rgba(0xffffff08)
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(
                                item.icon,
                                14.0,
                                if is_selected {
                                    accent
                                } else {
                                    theme::text_secondary()
                                },
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(if is_selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if is_selected {
                                        theme::white()
                                    } else {
                                        theme::text_primary()
                                    })
                                    .child(item.title),
                            )
                            .when(has_sub, |d| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(item.subtitle),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px_2()
                            .py_0p5()
                            .rounded(px(5.))
                            .bg(if is_selected {
                                rgba(0xffffff14)
                            } else {
                                rgba(0xffffff08)
                            })
                            .border_1()
                            .border_color(theme::hairline())
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if is_selected {
                                accent
                            } else {
                                theme::text_muted()
                            })
                            .whitespace_nowrap()
                            .child(item.badge),
                    ),
            );
        }

        // Footer legend
        let footer = div()
            .w_full()
            .px_4()
            .py_2()
            .bg(rgb(0x121216))
            .border_t_1()
            .border_color(theme::hairline())
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .whitespace_nowrap()
                    .child("↑↓ выбор · Enter открыть · Esc закрыть"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .whitespace_nowrap()
                    .child("Ctrl+K"),
            );

        let modal_card = div()
            .w(px(580.))
            .max_w(px(max_modal_w))
            .mt(px(88.))
            .rounded(px(14.))
            .bg(rgb(0x16161a))
            .border_1()
            .border_color(theme::hairline())
            .shadow(soft_card_shadow())
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(search_header)
            .child(div().w_full().h(px(1.)).bg(theme::hairline()))
            .child(list)
            .child(footer);

        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .id("power_bar_backdrop")
                    .size_full()
                    .occlude()
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .bg(rgba(0x0000008c))
                    .flex()
                    .items_start()
                    .justify_center()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.power_bar_open = false;
                            this.power_bar_query.clear();
                            this.power_bar_selected = 0;
                            this.active_field = ActiveField::None;
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _, _, cx| {
                            this.power_bar_open = false;
                            this.power_bar_query.clear();
                            this.power_bar_selected = 0;
                            this.active_field = ActiveField::None;
                            cx.notify();
                        }),
                    )
                    .child(modal_card),
            )
    }
}
