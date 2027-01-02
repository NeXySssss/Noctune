use super::types::*;
use super::NoctuneApp;
use crate::icons::{Icon, icon};
use crate::theme;
use crate::widgets::soft_card_shadow;
use gpui::{Context, FontWeight, MouseButton, SharedString, div, prelude::*, px, rgba};
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use noctune_core::{CoreNotification, TrackPlaceholderExt};

struct PowerBarCache {
    key: u64,
    query: String,
    items: Vec<PowerBarItem>,
}

thread_local! {
    static POWER_BAR_CACHE: RefCell<Option<PowerBarCache>> = const { RefCell::new(None) };
}

#[derive(Debug, Clone)]
pub(super) enum PowerAction {
    Navigate(Page),
    PlayTrack(Box<noctune_api::Track>),
    StartWaveStation { seed: String, title: String },
    TogglePlayPause,
    StartDefaultWave,
    NextTrack,
    ToggleShuffle,
    ToggleFullscreen,
    TogglePipLyrics,
    ToggleCycleAbLoop,
    SetSleepTimerMins(u64),
    SetSleepAfterCurrent,
    CancelSleepTimer,
    SaveBookmark,
    ResetSpeedPitch,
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

impl PowerBarItem {
    fn new(
        icon: Icon,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        badge: &'static str,
        action: PowerAction,
    ) -> Self {
        Self {
            icon,
            title: title.into(),
            subtitle: subtitle.into(),
            badge,
            action,
        }
    }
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

fn push_lowercase(buf: &mut String, s: &str) {
    for ch in s.chars() {
        for lc in ch.to_lowercase() {
            buf.push(lc);
        }
    }
}

fn score_str_buf(haystack: &str, query_lower: &str, allow_subseq: bool, buf: &mut String) -> u8 {
    if haystack.is_empty() {
        return 0;
    }
    buf.clear();
    push_lowercase(buf, haystack);
    fuzzy_match_score(buf, query_lower, allow_subseq).unwrap_or(0)
}

fn push_top(out: &mut Vec<PowerBarItem>, mut matched: Vec<(u8, PowerBarItem)>, limit: usize) {
    matched.sort_by_key(|a| std::cmp::Reverse(a.0));
    out.extend(matched.into_iter().take(limit).map(|(_, item)| item));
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

impl NoctuneApp {
    pub(super) fn close_power_bar(&mut self) {
        self.power_bar_open = false;
        self.power_bar_query.clear();
        self.power_bar_selected = 0;
        self.active_field = ActiveField::None;
        self.input_select_all = false;
        POWER_BAR_CACHE.with(|cell| {
            cell.borrow_mut().take();
        });
    }

    fn power_bar_cache_key(&self, raw_query: &str) -> u64 {
        let mut h = DefaultHasher::new();
        raw_query.hash(&mut h);
        (self.provider_mode() as u8).hash(&mut h);
        self.ui.is_playing.hash(&mut h);
        self.ui
            .current_track
            .as_ref()
            .map(|t| (t.id.as_str(), t.title.as_str(), t.is_placeholder()))
            .hash(&mut h);
        self.ui.ab_loop_a.map(f64::to_bits).hash(&mut h);
        self.ui.ab_loop_b.map(f64::to_bits).hash(&mut h);
        self.ui.shuffle.hash(&mut h);
        self.ui.smart_shuffle.hash(&mut h);
        let m = &self.ui.settings.modules;
        (
            m.listening_stats,
            m.pip_lyrics,
            m.ab_loop,
            m.sleep_timer,
            m.bookmarks_enabled,
            m.speed_pitch,
            m.jam_enabled,
        )
            .hash(&mut h);
        self.ui.sleep_timer_end_ts.is_some().hash(&mut h);
        self.ui.sleep_after_current.hash(&mut h);
        self.ui.playback_speed.to_bits().hash(&mut h);
        self.ui.pitch_semitones.to_bits().hash(&mut h);
        if m.bookmarks_enabled && self.ui.current_track.is_some() {
            let secs = if self.live_pos_secs.is_finite() {
                self.live_pos_secs as i64
            } else {
                0
            };
            secs.hash(&mut h);
        }
        if raw_query.is_empty() {
            return h.finish();
        }
        self.ui.queue_revision.hash(&mut h);
        self.ui.liked_tracks.len().hash(&mut h);
        for t in &self.ui.liked_tracks {
            t.id.hash(&mut h);
            t.title.hash(&mut h);
        }
        self.ui.history_tracks.len().hash(&mut h);
        for t in &self.ui.history_tracks {
            t.id.hash(&mut h);
            t.title.hash(&mut h);
        }
        self.ui.queue.len().hash(&mut h);
        for t in &self.ui.queue {
            t.id.hash(&mut h);
            t.title.hash(&mut h);
            t.duration_ms.hash(&mut h);
            t.artists.len().hash(&mut h);
        }
        self.ui.playlists.len().hash(&mut h);
        for pl in &self.ui.playlists {
            pl.owner_uid().hash(&mut h);
            pl.kind.hash(&mut h);
            pl.title.hash(&mut h);
            pl.track_count.hash(&mut h);
        }
        self.ui.liked_albums.len().hash(&mut h);
        for alb in &self.ui.liked_albums {
            alb.id.hash(&mut h);
            alb.title.hash(&mut h);
        }
        self.ui.liked_artists.len().hash(&mut h);
        for art in &self.ui.liked_artists {
            art.id.hash(&mut h);
            art.name.hash(&mut h);
        }
        self.rotor_stations.len().hash(&mut h);
        for st in &self.rotor_stations {
            st.station.id.item_type.hash(&mut h);
            st.station.id.tag.hash(&mut h);
            st.station.name.hash(&mut h);
        }
        self.ui.track_tags.len().hash(&mut h);
        let mut tags_acc = 0u64;
        for (k, v) in &self.ui.track_tags {
            let mut eh = DefaultHasher::new();
            k.hash(&mut eh);
            v.hash(&mut eh);
            tags_acc ^= eh.finish();
        }
        tags_acc.hash(&mut h);
        self.ui.settings.custom_names.len().hash(&mut h);
        let mut names_acc = 0u64;
        for (k, v) in &self.ui.settings.custom_names {
            let mut eh = DefaultHasher::new();
            k.hash(&mut eh);
            v.hash(&mut eh);
            names_acc ^= eh.finish();
        }
        names_acc.hash(&mut h);
        h.finish()
    }

    fn with_power_bar_items<R>(&self, f: impl FnOnce(&[PowerBarItem]) -> R) -> R {
        let raw_query = self.power_bar_query.trim();
        let key = self.power_bar_cache_key(raw_query);
        POWER_BAR_CACHE.with(|cell| {
            {
                let cache = cell.borrow();
                if let Some(ref entry) = *cache
                    && entry.key == key
                    && entry.query == raw_query
                {
                    return f(&entry.items);
                }
            }
            let items = self.compute_power_bar_items(raw_query);
            let result = f(&items);
            *cell.borrow_mut() = Some(PowerBarCache {
                key,
                query: raw_query.to_string(),
                items,
            });
            result
        })
    }

    pub(super) fn power_bar_items(&self) -> Vec<PowerBarItem> {
        self.with_power_bar_items(|items| items.to_vec())
    }

    fn compute_power_bar_items(&self, raw_query: &str) -> Vec<PowerBarItem> {
        let query = raw_query.to_lowercase();

        let (play_title, play_icon) = if self.ui.is_playing { ("Пауза", Icon::Pause) } else { ("Воспроизвести", Icon::Play) };
        let play_sub = self.ui.current_track.as_ref()
            .map(|t| format!("{} · {}", t.display_title(), t.artist_names()))
            .unwrap_or_else(|| "Переключить воспроизведение".into());
        let ab_sub = match (self.ui.ab_loop_a, self.ui.ab_loop_b) {
            (Some(a), Some(b)) => format!("Активна ({} – {}) · нажми для сброса", theme::format_mmss(a), theme::format_mmss(b)),
            (Some(a), None) => format!("Точка A: {} · задать точку B", theme::format_mmss(a)),
            _ => "Задать точку A для зацикливания отрезка".into(),
        };
        let shuffle_sub = if self.ui.smart_shuffle {
            "Сейчас: Умное перемешивание"
        } else if self.ui.shuffle {
            "Сейчас: Случайный порядок"
        } else {
            "Переключить случайный / умный порядок"
        };

        let m = &self.ui.settings.modules;
        let sleep_active = self.ui.sleep_timer_end_ts.is_some() || self.ui.sleep_after_current;
        let speed_pitch_modified = (self.ui.playback_speed - 1.0).abs() > 0.01
            || self.ui.pitch_semitones.abs() > 0.05;
        let bookmark_sub = self
            .ui
            .current_track
            .as_ref()
            .map(|t| format!("{} · {}", t.display_title(), theme::format_mmss(self.live_pos_secs)))
            .unwrap_or_else(|| "Сохранить текущий момент трека".into());
        let speed_pitch_sub = format!(
            "Сейчас: {:.2}× · {:+.1} ст.",
            self.ui.playback_speed, self.ui.pitch_semitones
        );
        let is_yt_only = self.is_youtube_only();
        let wave_title = self.wave_label();
        let wave_def_title = if is_yt_only {
            "Запустить YouTube-волну"
        } else {
            "Запустить Мою волну"
        };
        let wave_sub = if is_yt_only {
            "Сразу включить чистую YouTube-волну без фильтров"
        } else {
            "Сразу включить чистую Мою волну без фильтров"
        };
        let wave_cfg_def_title = if is_yt_only {
            "Настройки YouTube-волны"
        } else {
            "Настройки Моей волны"
        };
        let wave_cfg_sub = if is_yt_only {
            "Радио, настроение и станции"
        } else {
            "Конструктор, пресеты и 700+ станций"
        };
        let profile_def_title = if is_yt_only {
            "Профиль и YouTube Music"
        } else {
            "Профиль и Яндекс Плюс"
        };
        let profile_kw = if is_yt_only {
            "профиль аккаунт youtube music yt подписка premium profile subscription аватар"
        } else {
            "профиль аккаунт плюс подписка profile plus subscription аватар"
        };
        let profile_sub = if is_yt_only {
            "Аккаунт YouTube Music, статус и медиатека"
        } else {
            "Статус Яндекс Плюса, срок действия, опции и медиатека"
        };
        let commands = [
            (true, None, "Главная", "Главная", "главная home main старт рекомендации витрина", "Рекомендации, чарты и новые релизы".into(), Icon::Home, PowerAction::Navigate(Page::Home)),
            (true, Some(0), wave_title, wave_def_title, "моя волна youtube wave поток запустить слушать без настроек чистая", wave_sub.into(), Icon::Play, PowerAction::StartDefaultWave),
            (true, None, "Настройки волны", wave_cfg_def_title, "моя волна youtube настройки конструктор радио станции rotor", wave_cfg_sub.into(), Icon::Wave, PowerAction::Navigate(Page::Wave)),
            (true, Some(3), "AI-плейлист", "AI-плейлист", "ai-плейлист ai playlist ии генерация плейлист студия", "Генерация плейлиста по текстовому описанию".into(), Icon::Sparkles, PowerAction::Navigate(Page::AiPlaylist)),
            (true, None, "Мне нравится", "Мне нравится", "мне нравится лайки любимые треки коллекция likes favorites heart", "Твои любимые треки".into(), Icon::HeartFilled, PowerAction::Navigate(Page::Collection(CollectionTab::Likes))),
            (true, None, "Плейлисты", "Плейлисты", "плейлисты playlists коллекция списки медиатека", "Свои и сохранённые плейлисты".into(), Icon::Playlist, PowerAction::Navigate(Page::Collection(CollectionTab::Playlists))),
            (true, None, "Альбомы", "Альбомы", "альбомы albums релизы коллекция медиатека", "Сохранённые альбомы в медиатеке".into(), Icon::Disc, PowerAction::Navigate(Page::Collection(CollectionTab::Albums))),
            (true, None, "Артисты", "Артисты", "артисты исполнители artists коллекция медиатека", "Любимые исполнители".into(), Icon::Artist, PowerAction::Navigate(Page::Collection(CollectionTab::Artists))),
            (true, None, "История", "История", "история history недавние прослушанные", "Недавно прослушанные треки".into(), Icon::History, PowerAction::Navigate(Page::Collection(CollectionTab::History))),
            (true, None, "Офлайн", "Офлайн", "офлайн скачанные загрузки offline downloads cache", "Треки, сохранённые на устройстве".into(), Icon::Offline, PowerAction::Navigate(Page::Collection(CollectionTab::Offline))),
            (true, Some(1), "Модули", "Модули", "модули modules плагины расширения spicetify", "Настройка расширений и функций Noctune".into(), Icon::Sliders, PowerAction::Navigate(Page::Modules)),
            (m.listening_stats, Some(2), "Статистика", "Статистика", "статистика stats аналитика история топ прослушивания", "История и аналитика прослушиваний".into(), Icon::ChartBar, PowerAction::Navigate(Page::Stats)),
            (true, None, "Профиль", profile_def_title, profile_kw, profile_sub.into(), Icon::Artist, PowerAction::Navigate(Page::Profile)),
            (true, Some(5), "Настройки", "Настройки", "настройки settings параметры тема кэш качество звук", "Звук, тема оформления, кэш и аккаунт".into(), Icon::Settings, PowerAction::Navigate(Page::Settings)),
            (true, Some(4), "Эквалайзер", "Эквалайзер", "эквалайзер eq equalizer звук частоты бас пресеты", "32-полосный эквалайзер и пресеты".into(), Icon::Eq, PowerAction::Navigate(Page::Eq)),
            (true, Some(6), play_title, play_title, "пауза воспроизвести играть стоп play pause toggle", play_sub, play_icon, PowerAction::TogglePlayPause),
            (true, None, "Следующий трек", "Следующий трек", "следующий трек пропустить скип next skip track", "Переключить на следующий трек в очереди".into(), Icon::Next, PowerAction::NextTrack),
            (true, None, "Случайный порядок", "Случайный порядок", "случайный порядок перемешать шафл shuffle smart", shuffle_sub.into(), Icon::Shuffle, PowerAction::ToggleShuffle),
            (true, Some(7), "Полный экран", "Полноэкранный режим", "полный экран полноэкранный режим fullscreen f11 караоке", "Обложка и синхронный текст во всё окно".into(), Icon::Fullscreen, PowerAction::ToggleFullscreen),
            (m.pip_lyrics, Some(8), "PiP текст", "PiP текст", "pip текст лирика мини окно плавающий текст lyrics", "Плавающее мини-окно с текстом песни".into(), Icon::Lyrics, PowerAction::TogglePipLyrics),
            (m.ab_loop, None, "A–B петля", "A–B петля", "a–b петля a-b ab loop повтор отрезок цикл фрагмент", ab_sub, Icon::Repeat, PowerAction::ToggleCycleAbLoop),
            (m.sleep_timer, None, "Таймер сна — 30 мин", "Таймер сна — 30 мин", "таймер сна sleep timer 30 мин пауза выключить", "Остановить воспроизведение через 30 минут".into(), Icon::History, PowerAction::SetSleepTimerMins(30)),
            (m.sleep_timer, None, "Таймер сна — после трека", "Таймер сна — после трека", "таймер сна после трека sleep after track конец", "Поставить на паузу после текущего трека".into(), Icon::History, PowerAction::SetSleepAfterCurrent),
            (m.sleep_timer && sleep_active, None, "Отменить таймер сна", "Отменить таймер сна", "отменить сбросить таймер сна cancel sleep timer", "Отключить активный таймер сна".into(), Icon::Close, PowerAction::CancelSleepTimer),
            (m.bookmarks_enabled && self.ui.current_track.is_some(), None, "Сохранить закладку таймкода", "Сохранить закладку таймкода", "закладка таймкод bookmark момент сохранить", bookmark_sub, Icon::Bookmark, PowerAction::SaveBookmark),
            (m.speed_pitch && speed_pitch_modified, None, "Сбросить скорость и тон (1.0×)", "Сбросить скорость и тон (1.0×)", "сбросить скорость тон speed pitch reset 1.0", speed_pitch_sub, Icon::Sliders, PowerAction::ResetSpeedPitch),
            (true, Some(9), "Бэкап", "Сохранить бэкап", "бэкап backup экспорт сохранить резервная копия json", "Экспорт настроек, тегов и оценок в JSON".into(), Icon::Offline, PowerAction::ExportBackup),
            (m.jam_enabled, Some(10), "Jam комната", "Создать Jam-комнату", "jam комната джем совместное прослушивание хост сеть", "Совместное прослушивание в реальном времени".into(), Icon::Link, PowerAction::StartJamHost),
        ];

        if query.is_empty() {
            let mut defaults: Vec<_> = commands.into_iter()
                .filter(|(enabled, ..)| *enabled)
                .filter_map(|(_, slot, _, def_title, _, sub, ic, act)| {
                    slot.map(|s| (s, PowerBarItem::new(ic, def_title, sub, "Команда", act)))
                })
                .collect();
            defaults.sort_by_key(|(s, _)| *s);
            return defaults.into_iter().map(|(_, item)| item).collect();
        }

        let mut items = Vec::with_capacity(14);
        let mut lc_buf = String::with_capacity(128);

        let mut matched_cmds = Vec::new();
        for (enabled, _, title, _, kw, sub, ic, act) in commands {
            if !enabled {
                continue;
            }
            let best = score_str_buf(title, &query, true, &mut lc_buf)
                .max(fuzzy_match_score(kw, &query, false).unwrap_or(0));
            if best > 0 {
                matched_cmds.push((best, PowerBarItem::new(ic, title, sub, "Команда", act)));
            }
        }
        push_top(&mut items, matched_cmds, 5);

        let tag_query = query.strip_prefix('#').unwrap_or(&query);
        let mut seen_tracks = HashSet::new();
        let mut matched_tracks = Vec::new();
        for track in self.ui.liked_tracks.iter().chain(&self.ui.history_tracks).chain(&self.ui.queue) {
            if track.id.is_empty()
                || track.is_placeholder()
                || !seen_tracks.insert(track.id.as_str())
            {
                continue;
            }
            let (title, artists, album) = (track.display_title(), track.artist_names(), track.album_title());
            let tags = self.ui.track_tags.get(&track.id);
            let mut best = score_str_buf(&title, &query, false, &mut lc_buf)
                .max(score_str_buf(&artists, &query, false, &mut lc_buf));
            if !album.is_empty() {
                let s = score_str_buf(&album, &query, false, &mut lc_buf);
                if s > 0 {
                    best = best.max(s.saturating_sub(1).max(1));
                }
            }
            if let Some(tag_list) = tags {
                for tg in tag_list {
                    best = best.max(score_str_buf(tg, tag_query, false, &mut lc_buf));
                }
            }
            if best == 0 {
                lc_buf.clear();
                push_lowercase(&mut lc_buf, &title);
                lc_buf.push(' ');
                push_lowercase(&mut lc_buf, &artists);
                lc_buf.push(' ');
                push_lowercase(&mut lc_buf, &album);
                best = fuzzy_match_score(&lc_buf, &query, false).unwrap_or(0);
            }
            if best > 0 {
                let sub = if let Some(tag_list) = tags.filter(|t| !t.is_empty()) {
                    let tag_str = tag_list.iter().take(3).map(|t| format!("#{t}")).collect::<Vec<_>>().join(" ");
                    format!("{artists} · {tag_str}")
                } else if !album.is_empty() {
                    format!("{artists} · {album}")
                } else {
                    artists
                };
                matched_tracks.push((best, PowerBarItem::new(Icon::Note, title, sub, "Трек", PowerAction::PlayTrack(Box::new(track.clone())))));
            }
        }
        push_top(&mut items, matched_tracks, 6);

        let mut matched_playlists = Vec::new();
        for pl in &self.ui.playlists {
            let owner = pl.owner_uid();
            let display = self.item_display_name(&playlist_key(owner, pl.kind), &pl.title);
            let mut best = score_str_buf(&display, &query, false, &mut lc_buf);
            if pl.title != display {
                best = best.max(score_str_buf(&pl.title, &query, false, &mut lc_buf));
            }
            if best == 0
                && pl
                    .description
                    .as_deref()
                    .is_some_and(|d| score_str_buf(d, &query, false, &mut lc_buf) > 0)
            {
                best = 1;
            }
            if best > 0 {
                let count = if pl.track_count > 0 { pl.track_count as usize } else { pl.tracks.len() };
                let sub = if owner == 0 && count == 0 {
                    "YouTube Music".to_string()
                } else {
                    format!(
                        "{count} {}",
                        theme::plural_ru(count as i64, "трек", "трека", "треков")
                    )
                };
                let act = PowerAction::Navigate(Page::Playlist { owner_uid: owner, kind: pl.kind });
                matched_playlists.push((best, PowerBarItem::new(Icon::Playlist, display, sub, "Плейлист", act)));
            }
        }
        push_top(&mut items, matched_playlists, 3);

        let mut matched_albums = Vec::new();
        for alb in &self.ui.liked_albums {
            let display = self.item_display_name(&album_key(&alb.id), &alb.title);
            let artists = alb.artist_names();
            let mut best = score_str_buf(&display, &query, false, &mut lc_buf)
                .max(score_str_buf(&artists, &query, false, &mut lc_buf));
            if alb.title != display {
                best = best.max(score_str_buf(&alb.title, &query, false, &mut lc_buf));
            }
            if best == 0 {
                lc_buf.clear();
                push_lowercase(&mut lc_buf, &display);
                lc_buf.push(' ');
                push_lowercase(&mut lc_buf, &artists);
                best = fuzzy_match_score(&lc_buf, &query, false).unwrap_or(0);
            }
            if best > 0 {
                let sub = match (artists.is_empty(), alb.year) {
                    (false, Some(y)) => format!("{artists} · {y}"),
                    (false, None) => artists,
                    (true, Some(y)) => format!("Альбом · {y}"),
                    (true, None) => "Альбом".into(),
                };
                matched_albums.push((best, PowerBarItem::new(Icon::Disc, display, sub, "Альбом", PowerAction::Navigate(Page::Album(alb.id.clone())))));
            }
        }
        push_top(&mut items, matched_albums, 2);

        let mut matched_artists = Vec::new();
        for art in &self.ui.liked_artists {
            let mut best = score_str_buf(&art.name, &query, false, &mut lc_buf);
            if best == 0 && !art.genres.is_empty() {
                lc_buf.clear();
                for (i, g) in art.genres.iter().enumerate() {
                    if i > 0 {
                        lc_buf.push(' ');
                    }
                    push_lowercase(&mut lc_buf, g);
                }
                if fuzzy_match_score(&lc_buf, &query, false).is_some() {
                    best = 1;
                }
            }
            if best > 0 {
                let sub = if art.genres.is_empty() {
                    "Артист".into()
                } else {
                    art.genres.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
                };
                matched_artists.push((best, PowerBarItem::new(Icon::Artist, art.name.clone(), sub, "Артист", PowerAction::Navigate(Page::Artist(art.id.clone())))));
            }
        }
        push_top(&mut items, matched_artists, 2);

        let mut seen_seeds = HashSet::new();
        let mut matched_stations = Vec::new();
        for st in &self.rotor_stations {
            let seed = st.seed();
            if seed.is_empty() || !seen_seeds.insert(seed.clone()) {
                continue;
            }
            let mut best = score_str_buf(&st.station.name, &query, false, &mut lc_buf)
                .max(score_str_buf(&st.station.id.tag, &query, false, &mut lc_buf));
            if best == 0
                && let Some(ref rup) = st.rup_title
            {
                best = score_str_buf(rup, &query, false, &mut lc_buf);
            }
            if best == 0
                && st
                    .rup_description
                    .as_deref()
                    .is_some_and(|d| score_str_buf(d, &query, false, &mut lc_buf) > 0)
            {
                best = 1;
            }
            if best > 0 {
                let kind_lbl = station_kind_label(&st.station.id.item_type);
                let sub = st.rup_description.as_deref().map(str::trim).filter(|s| !s.is_empty())
                    .map(str::to_string).unwrap_or_else(|| format!("{kind_lbl} · {}", st.station.id.tag));
                let act = PowerAction::StartWaveStation { seed, title: st.station.name.clone() };
                matched_stations.push((best, PowerBarItem::new(Icon::Wave, st.station.name.clone(), sub, "Станция", act)));
            }
        }
        push_top(&mut items, matched_stations, 3);

        items.truncate(13);
        let search_scope = match self.provider_mode() {
            noctune_core::MusicProviderMode::YoutubeOnly => "в YouTube Music",
            noctune_core::MusicProviderMode::Hybrid => "в ЯМ + YT Music",
            noctune_core::MusicProviderMode::YandexOnly => "в Яндекс Музыке",
        };
        items.push(PowerBarItem::new(
            Icon::Search,
            format!("Искать «{raw_query}» {search_scope}"),
            "Открыть полный поиск по каталогу",
            "Поиск",
            PowerAction::OpenSearch(raw_query.to_string()),
        ));
        items
    }

    pub(super) fn execute_power_action(&mut self, action: PowerAction, cx: &mut Context<Self>) {
        self.close_power_bar();

        match action {
            PowerAction::Navigate(page) => self.navigate(page, cx),
            PowerAction::PlayTrack(track) => {
                let track = *track;
                if self.ui.jam.role == noctune_core::JamRole::Guest {
                    let c = self.core.clone();
                    self.rt.spawn(async move {
                        c.enqueue_next(track).await;
                    });
                    cx.notify();
                } else if self.ui.queue.is_empty() {
                    self.play_list(vec![track], 0, cx);
                } else if self
                    .ui
                    .current_track
                    .as_ref()
                    .is_some_and(|cur| cur.id == track.id)
                {
                    if !self.ui.is_playing {
                        self.core.toggle_play_pause();
                    }
                    cx.notify();
                } else {
                    let c = self.core.clone();
                    self.rt.spawn(async move {
                        c.enqueue_next(track).await;
                        c.next_track().await;
                    });
                    cx.notify();
                }
            }
            PowerAction::StartWaveStation { seed, title } => self.start_wave(vec![seed], title, cx),
            PowerAction::TogglePlayPause => { self.core.toggle_play_pause(); cx.notify(); }
            PowerAction::StartDefaultWave => { self.start_default_wave(cx); }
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
                if self.fullscreen { self.ensure_lyrics_for_current(); }
                cx.notify();
            }
            PowerAction::TogglePipLyrics => self.toggle_pip_lyrics(cx),
            PowerAction::ToggleCycleAbLoop => {
                self.core.cycle_ab_loop();
                let (a, b) = { let st = self.core.state.read(); (st.ab_loop_a, st.ab_loop_b) };
                self.ui.ab_loop_a = a;
                self.ui.ab_loop_b = b;
                match (a, b) {
                    (Some(a), Some(b)) => self.show_toast(format!("A–B петля: {} – {}", theme::format_mmss(a), theme::format_mmss(b))),
                    (Some(a), None) => self.show_toast(format!("A–B петля: точка A ({})", theme::format_mmss(a))),
                    _ => self.show_toast("A–B петля сброшена"),
                }
                cx.notify();
            }
            PowerAction::SetSleepTimerMins(mins) => {
                self.core.set_sleep_timer_mins(Some(mins));
                self.ui.sleep_timer_end_ts = self.core.state.read().sleep_timer_end_ts;
                self.ui.sleep_after_current = false;
                self.show_toast(format!("Таймер сна: {mins} мин"));
                cx.notify();
            }
            PowerAction::SetSleepAfterCurrent => {
                self.core.set_sleep_after_current(true);
                self.ui.sleep_after_current = true;
                self.ui.sleep_timer_end_ts = None;
                self.show_toast("Пауза после текущего трека");
                cx.notify();
            }
            PowerAction::CancelSleepTimer => {
                self.core.set_sleep_timer_mins(None);
                self.ui.sleep_timer_end_ts = None;
                self.ui.sleep_after_current = false;
                self.show_toast("Таймер сна отменён");
                cx.notify();
            }
            PowerAction::SaveBookmark => {
                self.core.add_current_bookmark(String::new());
                cx.notify();
            }
            PowerAction::ResetSpeedPitch => {
                self.core.set_speed_pitch(1.0, 0.0);
                self.ui.playback_speed = 1.0;
                self.ui.pitch_semitones = 0.0;
                self.show_toast("Скорость и тон сброшены (1.0×)");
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
                if let Some(code) = self.core.start_jam_host() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(code.clone()));
                    self.show_toast(format!("Jam-комната {code} создана и скопирована"));
                }
                cx.notify();
            }
            PowerAction::OpenSearch(query) => { self.search_query = query; self.submit_search(cx); }
        }
    }

    pub(super) fn power_bar_move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.with_power_bar_items(|items| items.len());
        self.power_bar_selected = if count == 0 {
            0
        } else {
            (self.power_bar_selected.min(count - 1) as isize + delta).rem_euclid(count as isize) as usize
        };
        if count > 0 {
            self.power_bar_scroll.scroll_to_item(self.power_bar_selected);
        }
        cx.notify();
    }

    pub(super) fn power_bar_confirm(&mut self, cx: &mut Context<Self>) {
        let action = self.with_power_bar_items(|items| {
            if items.is_empty() {
                None
            } else {
                let idx = self.power_bar_selected.min(items.len() - 1);
                items.get(idx).map(|item| item.action.clone())
            }
        });
        let Some(action) = action else {
            self.close_power_bar();
            cx.notify();
            return;
        };
        self.execute_power_action(action, cx);
    }

    pub(super) fn render_power_bar(&self, cx: &mut Context<Self>) -> gpui::Div {
        let items = self.power_bar_items();
        let selected_idx = if items.is_empty() { 0 } else { self.power_bar_selected.min(items.len() - 1) };
        let query_empty = self.power_bar_query.is_empty();
        let focused = self.active_field == ActiveField::PowerBar;
        let selected_all = focused && self.input_select_all && !query_empty;
        let is_lg = self.is_liquid_glass();
        let muted_ink = if is_lg {
            theme::lg_muted_ink()
        } else {
            theme::text_muted()
        };
        let accent = theme::accent_gold();
        let max_modal_w = (self.viewport_w - 32.0).max(320.0);
        let top_margin = self.top_inset() + 56.0;
        let list_max_h = (self.viewport_h - top_margin - 130.0).clamp(160.0, 440.0);
        let caret = || div().w(px(1.5)).h(px(18.)).flex_shrink_0().rounded_full().bg(accent);

        let input_content = if query_empty {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(1.))
                .when(focused, |d| d.child(caret()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(focused, |d| d.ml(px(4.)))
                        .truncate()
                        .text_base()
                        .text_color(muted_ink)
                        .child("Команды, треки, теги, плейлисты и станции..."),
                )
        } else if focused {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_end()
                .child(
                    div()
                        .flex_shrink_0()
                        .min_w_full()
                        .flex()
                        .items_center()
                        .gap(px(1.))
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_base()
                                .font_weight(FontWeight::MEDIUM)
                                .when(selected_all, |d| {
                                    d.px_1()
                                        .rounded(px(3.))
                                        .bg(theme::with_alpha(accent, 0.28))
                                })
                                .text_color(theme::white())
                                .child(self.power_bar_query.clone()),
                        )
                        .child(caret()),
                )
        } else {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .items_center()
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .text_base()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::white())
                        .child(self.power_bar_query.clone()),
                )
        };

        let search_header = div().id("power_bar_input").w_full().px_4().py(px(14.))
            .flex().items_center().gap_3().cursor_text()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.focus_handle.focus(window, cx);
                this.active_field = ActiveField::PowerBar;
                this.input_select_all = false;
                cx.notify();
            }))
            .child(icon(Icon::Search, 17.0, if query_empty { theme::text_secondary() } else { accent }))
            .child(input_content)
            .when(!query_empty, |d| {
                d.child(
                    div().id("power_bar_clear").p_1().rounded(px(6.)).cursor_pointer().hover(|s| s.bg(rgba(0xffffff14)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.focus_handle.focus(window, cx);
                            this.power_bar_query.clear();
                            this.power_bar_selected = 0;
                            this.power_bar_scroll.scroll_to_item(0);
                            this.active_field = ActiveField::PowerBar;
                            this.input_select_all = false;
                            cx.notify();
                        }))
                        .child(icon(Icon::Close, 13.0, muted_ink)),
                )
            })
            .child(div().flex_shrink_0().text_xs().font_weight(FontWeight::MEDIUM).text_color(muted_ink).whitespace_nowrap().child("Esc"));

        let mut list = div().id("power_bar_list").track_scroll(&self.power_bar_scroll).w_full().max_h(px(list_max_h)).overflow_y_scroll()
            .p_1p5().flex().flex_col().gap_0p5();

        for (idx, item) in items.into_iter().enumerate() {
            let is_selected = idx == selected_idx;
            let action = item.action.clone();
            let has_sub = !item.subtitle.is_empty();

            list = list.child(
                div().id(SharedString::from(format!("power_bar_row_{idx}")))
                    .w_full().px_3().py_2().rounded(px(8.))
                    .bg(if is_selected { rgba(0xffffff14) } else { rgba(0x00000000) })
                    .when(!is_selected, |d| d.hover(|s| s.bg(rgba(0xffffff0c))))
                    .cursor_pointer().flex().items_center().gap_3()
                    .on_click(cx.listener(move |this, _, _, cx| this.execute_power_action(action.clone(), cx)))
                    .child(icon(item.icon, 15.0, if is_selected { accent } else { theme::text_secondary() }).flex_shrink_0())
                    .child(
                        div().flex_1().min_w_0().overflow_hidden().flex().flex_col().gap(px(1.))
                            .child(
                                div().truncate().text_sm()
                                    .font_weight(if is_selected { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                    .text_color(if is_selected { theme::white() } else { theme::text_primary() })
                                    .child(item.title),
                            )
                            .when(has_sub, |d| d.child(div().truncate().text_xs().text_color(theme::text_secondary()).child(item.subtitle))),
                    )
                    .child(
                        div().flex_shrink_0().text_xs().font_weight(FontWeight::MEDIUM)
                            .text_color(if is_selected { accent } else { muted_ink })
                            .whitespace_nowrap().child(item.badge),
                    ),
            );
        }

        let footer = div().w_full().px_4().py_2().rounded_b(px(13.)).bg(theme::bg_recessed())
            .border_t_1().border_color(theme::hairline())
            .flex().items_center().justify_between().gap_3()
            .child(div().text_xs().text_color(muted_ink).whitespace_nowrap().child("↑↓ выбор · Enter открыть · Esc закрыть"))
            .child(
                div()
                    .text_xs()
                    .text_color(muted_ink)
                    .whitespace_nowrap()
                    .child(if cfg!(target_os = "macos") { "⌘K" } else { "Ctrl+K" }),
            );

        let modal_card = div()
            .w_full()
            .when(is_lg, |d| d.rounded(px(18.0)))
            .when(!is_lg, |d| {
                d.rounded(px(14.))
                    .bg(theme::bg_popover())
                    .border_1()
                    .border_color(theme::hairline())
                    .shadow(soft_card_shadow())
            })
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(search_header)
            .child(div().w_full().h(px(1.)).bg(theme::hairline()))
            .child(list)
            .child(footer);

        div().absolute().inset_0().child(
            div().id("power_bar_backdrop").size_full().occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .bg(rgba(0x0000008c)).flex().items_start().justify_center()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { this.close_power_bar(); cx.notify(); }))
                .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| { this.close_power_bar(); cx.notify(); }))
                .child(
                    div()
                        .w(px(580.))
                        .max_w(px(max_modal_w))
                        .mt(px(top_margin))
                        .child(self.wrap_glass_overlay("lg_power_bar_glass", 18.0, modal_card)),
                ),
        )
    }
}
