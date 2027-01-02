use super::types::*;
use super::NoctuneApp;
use crate::icons::{icon, Icon};
use crate::theme::{self};
use crate::widgets::soft_card_shadow;
use gpui::{
    div, prelude::*, px, rgba,
    Context, FontWeight, Hsla, MouseButton, PathPromptOptions, SharedString, Window,
};
use noctune_api::{Album, Artist, Playlist, Track};
use noctune_cache::CanonicalLinkKind;
use noctune_core::YtTrackCategory;
use std::cell::RefCell;
use std::time::{Duration, Instant};

const OVERLAY_CACHE_TTL: Duration = Duration::from_secs(2);

struct HybridMenuMetaCache {
    core_ptr: usize,
    kind: u64,
    x_bits: u32,
    y_bits: u32,
    fetched_at: Instant,
    is_editable: bool,
    source_yt_playlist_id: Option<String>,
}

struct YtPinnedVidCache {
    core_ptr: usize,
    ym_track_id: String,
    fetched_at: Instant,
    pinned_vid: Option<String>,
}

thread_local! {
    static HYBRID_MENU_META_CACHE: RefCell<Option<HybridMenuMetaCache>> =
        const { RefCell::new(None) };
    static YT_PINNED_VID_CACHE: RefCell<Option<YtPinnedVidCache>> =
        const { RefCell::new(None) };
}

fn invalidate_hybrid_menu_meta_cache() {
    HYBRID_MENU_META_CACHE.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

fn set_cached_yt_pinned_vid(core_ptr: usize, ym_track_id: String, pinned_vid: Option<String>) {
    YT_PINNED_VID_CACHE.with(|slot| {
        *slot.borrow_mut() = Some(YtPinnedVidCache {
            core_ptr,
            ym_track_id,
            fetched_at: Instant::now(),
            pinned_vid,
        });
    });
}

fn invalidate_yt_pinned_vid_cache() {
    YT_PINNED_VID_CACHE.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

fn is_single_http_url(s: &str) -> bool {
    (s.starts_with("http://") || s.starts_with("https://"))
        && !s.chars().any(char::is_whitespace)
}

fn is_yt_playlist_id_token(s: &str) -> bool {
    let has_prefix = s.starts_with("VL")
        || s.starts_with("PL")
        || s.starts_with("RD")
        || s.starts_with("OLAK");
    has_prefix
        && s.len() >= 12
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn yt_playlist_url_from_source(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_single_http_url(trimmed) {
        return Some(trimmed.to_string());
    }
    let pid = trimmed.strip_prefix("VL").unwrap_or(trimmed);
    if !pid.is_empty()
        && pid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        Some(format!("https://music.youtube.com/playlist?list={pid}"))
    } else {
        None
    }
}

fn yt_playlist_url_from_description(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if is_single_http_url(trimmed) {
        return Some(trimmed.to_string());
    }
    if is_yt_playlist_id_token(trimmed) {
        let pid = trimmed.strip_prefix("VL").unwrap_or(trimmed);
        return (!pid.is_empty())
            .then(|| format!("https://music.youtube.com/playlist?list={pid}"));
    }
    None
}

impl NoctuneApp {
    fn cached_hybrid_menu_meta(&self, kind: u64, x: f32, y: f32) -> (bool, Option<String>) {
        let core_ptr = std::sync::Arc::as_ptr(&self.core) as usize;
        let x_bits = x.to_bits();
        let y_bits = y.to_bits();
        let now = Instant::now();
        if let Some(hit) = HYBRID_MENU_META_CACHE.with(|slot| {
            let guard = slot.borrow();
            guard.as_ref().and_then(|c| {
                (c.core_ptr == core_ptr
                    && c.kind == kind
                    && c.x_bits == x_bits
                    && c.y_bits == y_bits
                    && now.duration_since(c.fetched_at) < OVERLAY_CACHE_TTL)
                    .then(|| (c.is_editable, c.source_yt_playlist_id.clone()))
            })
        }) {
            return hit;
        }
        let rec = self.core.cache().get_hybrid_playlist_by_kind(kind);
        let is_editable = rec.is_some();
        let source_yt_playlist_id = rec.and_then(|r| r.source_yt_playlist_id);
        HYBRID_MENU_META_CACHE.with(|slot| {
            *slot.borrow_mut() = Some(HybridMenuMetaCache {
                core_ptr,
                kind,
                x_bits,
                y_bits,
                fetched_at: now,
                is_editable,
                source_yt_playlist_id: source_yt_playlist_id.clone(),
            });
        });
        (is_editable, source_yt_playlist_id)
    }

    fn cached_yt_pinned_vid(&self, ym_track_id: &str) -> Option<String> {
        let core_ptr = std::sync::Arc::as_ptr(&self.core) as usize;
        let now = Instant::now();
        if let Some(hit) = YT_PINNED_VID_CACHE.with(|slot| {
            let guard = slot.borrow();
            guard.as_ref().and_then(|c| {
                (c.core_ptr == core_ptr
                    && c.ym_track_id == ym_track_id
                    && now.duration_since(c.fetched_at) < OVERLAY_CACHE_TTL)
                    .then(|| c.pinned_vid.clone())
            })
        }) {
            return hit;
        }
        let pinned_vid = self
            .core
            .cache()
            .get_canonical_link_for_ym(ym_track_id, Some(CanonicalLinkKind::Manual))
            .map(|l| l.yt_video_id);
        set_cached_yt_pinned_vid(core_ptr, ym_track_id.to_string(), pinned_vid.clone());
        pinned_vid
    }

    fn render_folder_remove_btn(
        &self,
        idx: usize,
        key_rm: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(format!("fpop_rm_{idx}")))
            .p_1()
            .rounded_full()
            .cursor_pointer()
            .hover(|s| s.bg(rgba(0xffffff22)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.ui.settings.remove_item_from_folders(&key_rm);
                this.core.mutate_settings(|s| {
                    s.remove_item_from_folders(&key_rm);
                });
                this.show_toast("Убрано из папки");
                cx.notify();
            }))
            .child(icon(Icon::Close, self.s(12.0), theme::text_muted()))
    }
    fn resolve_album_for_menu(
        &self,
        album_id: &str,
        original_title: &str,
        cover_url: Option<&str>,
    ) -> Album {
        if let Some(alb) = self.ui.liked_albums.iter().find(|a| a.id == album_id) {
            return alb.clone();
        }
        if let Some(ref d) = self.album_detail
            && d.id == album_id
        {
            return d.to_album();
        }
        if let Some(ref a) = self.artist_detail
            && let Some(alb) = a
                .albums
                .iter()
                .chain(a.last_releases.iter())
                .chain(a.also_albums.iter())
                .chain(self.artist_popular_albums.iter())
                .find(|alb| alb.id == album_id)
        {
            return alb.clone();
        }
        for block in &self.landing_blocks {
            if let HomeBlock::Albums { items, .. } = block
                && let Some(alb) = items.iter().find(|a| a.id == album_id)
            {
                return alb.clone();
            }
        }
        if let Some(ref sr) = self.search_result
            && let Some(ref ab) = sr.albums
            && let Some(alb) = ab.results.iter().find(|a| a.id == album_id)
        {
            return alb.clone();
        }
        if let Some(ref us) = self.unified_search
            && let Some(alb) = us.albums.iter().find(|a| a.id == album_id)
        {
            return alb.clone();
        }
        Album {
            id: album_id.to_string(),
            title: original_title.to_string(),
            og_image: cover_url.map(str::to_string),
            ..Default::default()
        }
    }

    fn resolve_playlist_for_menu(
        &self,
        owner_uid: u64,
        kind: u64,
        original_title: &str,
        cover_url: Option<&str>,
    ) -> Playlist {
        if let Some(pl) = self
            .ui
            .playlists
            .iter()
            .find(|p| p.owner_uid() == owner_uid && p.kind == kind)
        {
            return pl.clone();
        }
        if let Some(ref pl) = self.playlist_detail
            && pl.owner_uid() == owner_uid
            && pl.kind == kind
        {
            return pl.clone();
        }
        for block in &self.landing_blocks {
            if let HomeBlock::Playlists { items, .. } = block
                && let Some(pl) = items
                    .iter()
                    .find(|p| p.owner_uid() == owner_uid && p.kind == kind)
            {
                return pl.clone();
            }
        }
        if let Some(ref sr) = self.search_result
            && let Some(ref pb) = sr.playlists
            && let Some(pl) = pb
                .results
                .iter()
                .find(|p| p.owner_uid() == owner_uid && p.kind == kind)
        {
            return pl.clone();
        }
        if let Some(ref us) = self.unified_search
            && let Some(pl) = us
                .playlists
                .iter()
                .find(|p| p.owner_uid() == owner_uid && p.kind == kind)
        {
            return pl.clone();
        }
        Playlist {
            uid: owner_uid,
            kind,
            title: original_title.to_string(),
            og_image: cover_url.map(str::to_string),
            ..Default::default()
        }
    }

    fn resolve_artist_for_menu(
        &self,
        artist_id: &str,
        artist_name: &str,
        cover_url: Option<&str>,
    ) -> Artist {
        if let Some(art) = self.ui.liked_artists.iter().find(|a| a.id == artist_id) {
            return art.clone();
        }
        if let Some(ref d) = self.artist_detail {
            if d.artist.id == artist_id {
                return d.artist.clone();
            }
            if let Some(sim) = d.similar_artists.iter().find(|a| a.id == artist_id) {
                return sim.clone();
            }
        }
        if let Some(ref sr) = self.search_result
            && let Some(ref ab) = sr.artists
            && let Some(art) = ab.results.iter().find(|a| a.id == artist_id)
        {
            return art.clone();
        }
        if let Some(ref us) = self.unified_search
            && let Some(art) = us.artists.iter().find(|a| a.id == artist_id)
        {
            return art.clone();
        }
        Artist {
            id: artist_id.to_string(),
            name: artist_name.to_string(),
            og_image: cover_url.map(str::to_string),
            ..Default::default()
        }
    }

    fn ensure_library_item_saved(&self, key: &str, original_title: &str, cover_url: Option<&str>) {
        if let Some(alb_id) = key.strip_prefix("alb:") {
            if !self.ui.liked_albums.iter().any(|a| a.id == alb_id) {
                let alb = self.resolve_album_for_menu(alb_id, original_title, cover_url);
                let c = self.core.clone();
                self.rt.spawn(async move {
                    c.ensure_album_liked(alb).await;
                });
            }
        } else if let Some(rest) = key.strip_prefix("pl:")
            && let Some((o_str, k_str)) = rest.split_once(':')
            && let (Ok(owner), Ok(kind)) = (o_str.parse::<u64>(), k_str.parse::<u64>())
        {
            let my_uid = self.ui.account.as_ref().map(|a| a.account.uid);
            if my_uid != Some(owner)
                && !self
                    .ui
                    .playlists
                    .iter()
                    .any(|p| p.owner_uid() == owner && p.kind == kind)
            {
                let pl = self.resolve_playlist_for_menu(owner, kind, original_title, cover_url);
                let c = self.core.clone();
                self.rt.spawn(async move {
                    c.ensure_playlist_liked(pl).await;
                });
            }
        }
    }

    pub(super) fn render_context_menu(
        &self,
        menu: &TrackContextMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let track = &menu.track;
        let idx = menu.index;
        let removable_playlist_kind = menu.removable_playlist_kind;
        let removable_queue_item = menu
            .queue_index
            .zip(menu.queue_revision)
            .filter(|&(qi, _)| qi != self.ui.queue_index);
        let liked = self.ui.liked_ids.contains(&track.id);
        let disliked = self.ui.disliked_ids.contains(&track.id);
        let offline = self.ui.offline_ids.contains(&track.id);
        let mods = &self.ui.settings.modules;
        let is_current_track = self
            .ui
            .current_track
            .as_ref()
            .map(|t| t.id == track.id)
            .unwrap_or(false);
        let first_artist_id = track
            .artists
            .first()
            .map(|a| a.id.clone())
            .filter(|s| !s.is_empty());
        let first_artist_name = track
            .artists
            .first()
            .map(|a| a.name.trim().to_string())
            .filter(|s| !s.is_empty());
        let first_album_id = track.album_id().map(str::to_string);
        let cur_rating = self.ui.track_ratings.get(&track.id).copied().unwrap_or(0);
        let existing_tags: Vec<String> = self
            .ui
            .track_tags
            .get(&track.id)
            .cloned()
            .unwrap_or_default();
        let existing_override = mods
            .local_audio_overrides
            .get(&track.id)
            .cloned()
            .unwrap_or_default();
        let has_override = !existing_override.is_empty();
        let track_blocked = mods.blocked_tracks.iter().any(|id| id == &track.id);
        let artist_blocked = first_artist_name.as_ref().is_some_and(|art| {
            let lower = art.trim().to_lowercase();
            mods.blocked_artists
                .iter()
                .any(|b| b.trim().to_lowercase() == lower)
        });

        let menu_w = self.s(268.0);
        let mut base_h = 342.0;
        if first_artist_id.is_some() {
            base_h += 32.0;
        }
        if first_album_id.is_some() {
            base_h += 32.0;
        }
        if mods.tagify {
            base_h += 34.0;
            if !existing_tags.is_empty() {
                base_h += 30.0;
            }
        }
        if mods.bookmarks_enabled && is_current_track {
            base_h += 32.0;
        }
        if mods.prefer_original_tracks {
            base_h += 32.0;
        }
        if mods.trashbin {
            base_h += 32.0;
            if first_artist_name.is_some() {
                base_h += 32.0;
            }
        }
        if removable_queue_item.is_some() {
            base_h += 32.0;
        }
        if removable_playlist_kind.is_some() {
            base_h += 32.0;
        }
        let is_jam_guest = self.ui.jam.role == noctune_core::JamRole::Guest;
        if is_jam_guest {
            base_h -= 32.0;
        }
        let min_top = self.top_inset() + 8.0;
        let est_h = base_h;
        let left_x = menu
            .x
            .min((self.viewport_w - menu_w - 12.0).max(8.0))
            .max(8.0);
        let top_y = menu
            .y
            .min((self.viewport_h - est_h - 12.0).max(min_top))
            .max(min_top);

        type MenuClick = Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static>;
        let item_row_styled = |id: &'static str,
                               ic: Icon,
                               ic_col: Hsla,
                               fg: Hsla,
                               label: &'static str,
                               hover_bg: u32,
                               on_click: MenuClick| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_2p5()
                .px_2p5()
                .py_1p5()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |s| s.bg(rgba(hover_bg)))
                .active(|s| s.opacity(0.75))
                .on_click(move |ev, win, app| on_click(ev, win, app))
                .child(icon(ic, self.s(14.0), ic_col))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fg)
                        .child(label),
                )
        };
        let is_lg = self.is_liquid_glass();
        let danger_col = if is_lg {
            theme::lg_danger_ink()
        } else {
            theme::danger_red()
        };
        let heart_col = if is_lg {
            theme::lg_heart_ink()
        } else {
            theme::heart_red()
        };
        let item_row = |id: &'static str,
                        ic: Icon,
                        label: &'static str,
                        danger: bool,
                        on_click: MenuClick| {
            let fg = if danger { danger_col } else { theme::white() };
            let ic_col = if danger {
                danger_col
            } else {
                theme::text_secondary()
            };
            let hover_bg = if danger { 0xff4d4f18 } else { 0xffffff16 };
            item_row_styled(id, ic, ic_col, fg, label, hover_bg, on_click)
        };

        let tr_like = track.clone();
        let tr_promote = track.clone();
        let tr1 = track.clone();
        let tr_tail = track.clone();
        let tr_jam = track.clone();
        let tr2 = track.clone();
        let tr2_mix = track.clone();
        let tr3 = track.clone();
        let tr4 = track.clone();
        let tr5 = track.clone();
        let tr6 = track.clone();
        let tr_yt_ver = track.clone();
        let menu_max_h = (self.viewport_h - top_y - 12.0).max(160.0);

        let mut card = div()
            .id("ctx_menu_card")
            .when(!is_lg, |d| {
                d.absolute()
                    .left(px(left_x))
                    .top(px(top_y))
                    .w(px(menu_w))
                    .rounded(px(8.))
                    .bg(theme::bg_popover())
                    .border_1()
                    .border_color(rgba(0xffffff1c))
                    .shadow(soft_card_shadow())
            })
            .when(is_lg, |d| d.w_full())
            .max_h(px(menu_max_h))
            .overflow_y_scroll()
            .p_1()
            .flex()
            .flex_col()
            .gap_0p5()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_down(MouseButton::Right, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(item_row_styled(
                "ctx_like",
                if liked {
                    Icon::HeartFilled
                } else {
                    Icon::HeartOutline
                },
                if liked {
                    heart_col
                } else {
                    theme::text_secondary()
                },
                theme::white(),
                if liked {
                    "Убрать из любимых"
                } else {
                    "Лайкнуть"
                },
                0xffffff16,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    let c = this.core.clone();
                    let t = tr_like.clone();
                    this.rt.spawn(async move {
                        c.toggle_like_track(t).await;
                    });
                    cx.notify();
                })),
            ))
            .when(
                track.is_youtube() && !self.ui.settings.effective_provider_mode().is_youtube_only(),
                |d| {
                    d.child(item_row(
                        "ctx_promote_ym",
                        Icon::Search,
                        "Найти и добавить в ЯМ",
                        false,
                        Box::new(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            let c = this.core.clone();
                            let t = tr_promote.clone();
                            this.rt.spawn(async move {
                                c.promote_yt_track_to_ym(t).await;
                            });
                            cx.notify();
                        })),
                    ))
                },
            )
            .when(!is_jam_guest, |d| {
                d.child(item_row(
                    "ctx_next",
                    Icon::Queue,
                    "Играть следующим",
                    false,
                    Box::new(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        let c = this.core.clone();
                        let t = tr1.clone();
                        this.rt.spawn(async move {
                            c.enqueue_next(t).await;
                        });
                        cx.notify();
                    })),
                ))
                .child(item_row(
                    "ctx_tail",
                    Icon::Queue,
                    "В конец очереди",
                    false,
                    Box::new(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.core.enqueue_tail(tr_tail.clone());
                        cx.notify();
                    })),
                ))
            })
            .when(is_jam_guest, |d| {
                d.child(item_row(
                    "ctx_jam_add",
                    Icon::Link,
                    "Добавить в комнату Jam",
                    false,
                    Box::new(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.core.jam_guest_add_track(tr_jam.clone());
                        this.show_toast("Отправлено в комнату Jam");
                        cx.notify();
                    })),
                ))
            })
            .child(item_row(
                "ctx_wave",
                Icon::Wave,
                "Волна по треку",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.start_wave_full(
                        vec![format!("track:{}", tr2.id)],
                        format!("Похоже на {}", tr2.title),
                        Some(format!("По треку • {}", tr2.artist_names())),
                        tr2.cover_url(300),
                        cx,
                    );
                })),
            ))
            .child(item_row(
                "ctx_wave_mix",
                Icon::Plus,
                "В конструктор волны",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.wave_base_seed = Some((
                        format!("track:{}", tr2_mix.id),
                        format!("Трек: {}", tr2_mix.title),
                    ));
                    this.navigate(Page::Wave, cx);
                    this.show_toast(format!(
                        "«{}» добавлен базой в конструктор Волны",
                        tr2_mix.title
                    ));
                })),
            ))
            .child(item_row(
                "ctx_pl",
                Icon::Plus,
                "Добавить в плейлист…",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.modal_scroll.reset();
                    this.playlist_picker_new_name.clear();
                    this.playlist_picker_track = Some(tr3.clone());
                    cx.notify();
                })),
            ))
            .child(item_row(
                "ctx_off",
                if offline { Icon::Trash } else { Icon::Offline },
                if offline {
                    "Удалить из офлайн"
                } else {
                    "Скачать офлайн"
                },
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    if offline {
                        this.ui.offline_ids.remove(&tr4.id);
                        this.core.remove_offline_track(&tr4.id);
                    } else {
                        this.show_toast(format!("Скачиваю «{}»...", tr4.title));
                        let c = this.core.clone();
                        let t = tr4.clone();
                        this.rt.spawn(async move { c.download_offline_track(t).await });
                    }
                    cx.notify();
                })),
            ))
            .when(self.is_yt_ui_enabled(), |d| {
                d.child(item_row(
                    "ctx_yt_versions",
                    Icon::Disc,
                    "Версии с YouTube",
                    false,
                    Box::new(cx.listener(move |this, _, _, cx| {
                        this.open_yt_versions(tr_yt_ver.clone(), cx);
                    })),
                ))
            })
            .child(item_row(
                "ctx_link",
                Icon::Link,
                "Скопировать ссылку",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(tr5.track_url()));
                    this.show_toast("Ссылка скопирована");
                    cx.notify();
                })),
            ));

        if let Some(aid) = first_artist_id {
            card = card.child(item_row(
                "ctx_art",
                Icon::Artist,
                "Перейти к артисту",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.navigate(Page::Artist(aid.clone()), cx);
                })),
            ));
        }

        if let Some(alb_id) = first_album_id {
            card = card.child(item_row(
                "ctx_alb",
                Icon::Disc,
                "Перейти к альбому",
                false,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.navigate(Page::Album(alb_id.clone()), cx);
                })),
            ));
        }

        let has_mid_section = mods.tagify
            || (mods.bookmarks_enabled && is_current_track)
            || mods.prefer_original_tracks;
        if has_mid_section {
            card = card.child(div().my_1().h(px(1.)).bg(theme::hairline()));
        }

        if mods.tagify {
            let tag_tid = track.id.clone();
            let tag_title = track.display_title();
            let mut stars = div().flex().items_center().gap_0p5();
            for star in 1u8..=5u8 {
                let filled = star <= cur_rating;
                let rate_tid = track.id.clone();
                stars = stars.child(
                    div()
                        .id(SharedString::from(format!("ctx_star_{star}")))
                        .p_0p5()
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff1a)))
                        .active(|s| s.opacity(0.75))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let next_r = if cur_rating == star { 0 } else { star };
                            this.core.set_track_rating(&rate_tid, next_r);
                            if next_r == 0 {
                                this.ui.track_ratings.remove(&rate_tid);
                                this.show_toast("Оценка снята");
                            } else {
                                this.ui.track_ratings.insert(rate_tid.clone(), next_r);
                                this.show_toast(format!("Оценка: ★{next_r}"));
                            }
                            this.context_menu = None;
                            cx.notify();
                        }))
                        .child(icon(
                            if filled { Icon::StarFilled } else { Icon::Star },
                            self.s(13.0),
                            if filled {
                                theme::accent_gold()
                            } else {
                                theme::text_muted()
                            },
                        )),
                );
            }
            card = card.child(
                div()
                    .px_2p5()
                    .py_1p5()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_muted())
                            .whitespace_nowrap()
                            .child("Оценка"),
                    )
                    .child(stars)
                    .child(
                        div()
                            .id("ctx_tagify_add")
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.))
                            .bg(rgba(0xffffff0e))
                            .hover(|s| s.bg(rgba(0xffffff1c)).text_color(theme::accent_gold()))
                            .active(|s| s.opacity(0.75))
                            .cursor_pointer()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_secondary())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_input_modal(
                                    InputModal::AddTrackTag {
                                        track_id: tag_tid.clone(),
                                        track_title: tag_title.clone(),
                                    },
                                    String::new(),
                                    window,
                                    cx,
                                );
                            }))
                            .child("+Тег"),
                    ),
            );
            if !existing_tags.is_empty() {
                let mut pills = div().px_2p5().pb_1p5().flex().flex_wrap().gap_1();
                for (ti, tag) in existing_tags.into_iter().enumerate() {
                    let rm_tid = track.id.clone();
                    let rm_tag = tag.clone();
                    pills = pills.child(
                        div()
                            .id(SharedString::from(format!("ctx_tag_rm_{ti}")))
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.))
                            .bg(rgba(0xffffff10))
                            .hover(|s| s.bg(rgba(0xff4d4f28)).text_color(theme::white()))
                            .active(|s| s.opacity(0.75))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(theme::text_secondary())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.core.remove_track_tag(&rm_tid, &rm_tag);
                                if let Some(entry) = this.ui.track_tags.get_mut(&rm_tid) {
                                    entry.retain(|t| t != &rm_tag);
                                    if entry.is_empty() {
                                        this.ui.track_tags.remove(&rm_tid);
                                    }
                                }
                                this.show_toast(format!("Тег «{rm_tag}» удалён"));
                                cx.notify();
                            }))
                            .child(format!("#{tag}"))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_muted())
                                    .child("×"),
                            ),
                    );
                }
                card = card.child(pills);
            }
        }

        if mods.bookmarks_enabled && is_current_track {
            card = card.child(item_row(
                "ctx_bookmark",
                Icon::Bookmark,
                "Сохранить закладку",
                false,
                Box::new(cx.listener(|this, _, window, cx| {
                    this.open_input_modal(InputModal::AddBookmark, String::new(), window, cx);
                })),
            ));
        }

        if mods.prefer_original_tracks {
            let ov_tid = track.id.clone();
            let ov_title = track.display_title();
            let ov_init = existing_override.clone();
            card = card.child(
                div()
                    .id("ctx_local_override")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_2p5()
                    .py_1p5()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .active(|s| s.opacity(0.75))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_input_modal(
                            InputModal::SetLocalAudioOverride {
                                track_id: ov_tid.clone(),
                                track_title: ov_title.clone(),
                            },
                            ov_init.clone(),
                            window,
                            cx,
                        );
                    }))
                    .child(icon(
                        Icon::Note,
                        self.s(14.0),
                        if has_override {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if has_override {
                                theme::accent_gold()
                            } else {
                                theme::white()
                            })
                            .child("Подменить локальным аудио…"),
                    ),
            );
        }

        card = card.child(div().my_1().h(px(1.)).bg(theme::hairline()));

        if mods.trashbin {
            let trash_danger_col = if is_lg {
                theme::lg_danger_ink()
            } else {
                theme::with_alpha(theme::danger_red(), 0.85)
            };
            let blk_tid = track.id.clone();
            let blk_label = Some(format!("{} — {}", track.artist_names(), track.display_title()));
            card = card.child(item_row_styled(
                "ctx_block_track",
                if track_blocked { Icon::Check } else { Icon::Trash },
                if track_blocked {
                    theme::accent_gold()
                } else {
                    trash_danger_col
                },
                if track_blocked {
                    theme::accent_gold()
                } else {
                    trash_danger_col
                },
                if track_blocked {
                    "Вернуть трек из Trashbin"
                } else {
                    "Скрыть трек"
                },
                if track_blocked { 0xffffff16 } else { 0xff4d4f18 },
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    if track_blocked {
                        this.core.unblock_track(&blk_tid);
                    } else {
                        this.core.block_track(blk_tid.clone(), blk_label.clone());
                    }
                    cx.notify();
                })),
            ));
            if let Some(artist_name) = first_artist_name {
                card = card.child(item_row_styled(
                    "ctx_block_artist",
                    if artist_blocked {
                        Icon::Check
                    } else {
                        Icon::Trash
                    },
                    if artist_blocked {
                        theme::accent_gold()
                    } else {
                        trash_danger_col
                    },
                    if artist_blocked {
                        theme::accent_gold()
                    } else {
                        trash_danger_col
                    },
                    if artist_blocked {
                        "Вернуть артиста из Trashbin"
                    } else {
                        "Скрыть артиста"
                    },
                    if artist_blocked { 0xffffff16 } else { 0xff4d4f18 },
                    Box::new(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        if artist_blocked {
                            this.core.unblock_artist(&artist_name);
                        } else {
                            this.core.block_artist(artist_name.clone());
                        }
                        cx.notify();
                    })),
                ));
            }
        }

        if let Some((qi, rev)) = removable_queue_item {
            card = card.child(item_row(
                "ctx_rem_queue",
                Icon::Close,
                "Удалить из очереди",
                true,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    if let Some(removed) = this.core.remove_at_revision(qi, rev) {
                        let title = removed.display_title();
                        this.show_toast_with_undo(
                            format!("«{title}» убран из очереди"),
                            ToastUndoAction::RemoveQueueTrack { track: removed },
                        );
                    }
                    cx.notify();
                })),
            ));
        }

        if let Some(kind) = removable_playlist_kind {
            let track_id_rem = track.id.clone();
            card = card.child(item_row(
                "ctx_rem",
                Icon::Close,
                "Удалить из плейлиста",
                true,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    let c = this.core.clone();
                    let tid = track_id_rem.clone();
                    this.rt
                        .spawn(async move { c.remove_track_from_playlist(kind, idx, Some(tid)).await });
                    cx.notify();
                })),
            ));
        }

        card = card.child(item_row(
            "ctx_dis",
            Icon::Dislike,
            if disliked {
                "Убрать дизлайк"
            } else {
                "Не нравится"
            },
            !disliked,
            Box::new(cx.listener(move |this, _, _, cx| {
                this.context_menu = None;
                let c = this.core.clone();
                let t = tr6.clone();
                this.rt.spawn(async move { c.dislike_track(t).await });
                cx.notify();
            })),
        ));

        div()
            .id("ctx_menu_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }),
            )
            .child(self.wrap_glass_overlay_at(
                "lg_ctx_menu_glass",
                14.0,
                left_x,
                top_y,
                menu_w,
                Some(menu_max_h),
                card,
            ))
    }

    pub(super) fn render_lib_context_menu(
        &self,
        menu: &LibraryContextMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pinned = self.ui.settings.is_pinned(&menu.key);
        let has_custom = self.ui.settings.custom_names.contains_key(&menu.key);
        let cur_folder_id = self.ui.settings.item_folder_id(&menu.key).map(|s| s.to_string());
        let display_name = self.item_display_name(&menu.key, &menu.original_title);
        let parsed_alb_id = menu.key.strip_prefix("alb:").map(str::to_string);
        let parsed_pl = menu.key.strip_prefix("pl:").and_then(|rest| {
            let (o, k) = rest.split_once(':')?;
            Some((o.parse::<u64>().ok()?, k.parse::<u64>().ok()?))
        });
        let my_uid = self.ui.account.as_ref().map(|a| a.account.uid);
        let hybrid_meta = parsed_pl
            .filter(|&(owner, _)| owner == 0)
            .map(|(_, kind)| self.cached_hybrid_menu_meta(kind, menu.x, menu.y));
        let own_deletable_pl = parsed_pl.filter(|&(owner, kind)| {
            (my_uid == Some(owner) && kind != 3)
                || (owner == 0 && hybrid_meta.as_ref().is_some_and(|(ed, _)| *ed))
        });
        let lib_toggle_saved: Option<bool> = if let Some(ref alb_id) = parsed_alb_id {
            Some(self.ui.liked_albums.iter().any(|a| a.id == *alb_id))
        } else if let Some((owner, kind)) = parsed_pl {
            if my_uid == Some(owner) || own_deletable_pl.is_some() {
                None
            } else {
                Some(
                    self.ui
                        .playlists
                        .iter()
                        .any(|p| p.owner_uid() == owner && p.kind == kind),
                )
            }
        } else {
            None
        };

        let min_top = self.top_inset() + 8.0;
        let menu_w = self.s(260.0);
        let item_url = if let Some(ref alb_id) = parsed_alb_id {
            if let Some(raw) = alb_id.strip_prefix(noctune_api::YT_ID_PREFIX) {
                Some(format!("https://music.youtube.com/browse/{raw}"))
            } else {
                Some(format!("https://music.yandex.ru/album/{alb_id}"))
            }
        } else if let Some((owner, kind)) = parsed_pl {
            if owner == 0 {
                hybrid_meta
                    .and_then(|(_, src)| src)
                    .and_then(|raw| yt_playlist_url_from_source(&raw))
                    .or_else(|| {
                        let pl = self.resolve_playlist_for_menu(
                            owner,
                            kind,
                            &menu.original_title,
                            menu.cover_url.as_deref(),
                        );
                        pl.description
                            .as_deref()
                            .and_then(yt_playlist_url_from_description)
                    })
            } else {
                Some(format!(
                    "https://music.yandex.ru/users/{owner}/playlists/{kind}"
                ))
            }
        } else {
            None
        };
        let mut base_h = 296.0 + (self.ui.settings.folders.len() as f32) * 34.0;
        if lib_toggle_saved.is_some() {
            base_h += 36.0;
        }
        if own_deletable_pl.is_some() {
            base_h += 44.0;
        }
        if has_custom {
            base_h += 36.0;
        }
        if cur_folder_id.is_some() {
            base_h += 34.0;
        }
        let est_h = self.s(base_h);
        let left_x = menu
            .x
            .min((self.viewport_w - menu_w - 12.0).max(8.0))
            .max(8.0);
        let top_y = menu
            .y
            .min((self.viewport_h - est_h - 12.0).max(min_top))
            .max(min_top);

        let key_pin = menu.key.clone();
        let orig_pin = menu.original_title.clone();
        let cov_pin = menu.cover_url.clone();
        let key_save = menu.key.clone();
        let orig_save = menu.original_title.clone();
        let cov_save = menu.cover_url.clone();
        let key_ren = menu.key.clone();
        let orig_ren = menu.original_title.clone();
        let disp_ren = display_name.clone();
        let key_rst = menu.key.clone();
        let key_rm_fld = menu.key.clone();
        let key_new_fld = menu.key.clone();
        let wave_seed = menu.wave_seed.clone();
        let wave_title = format!("Волна: {display_name}");
        let wave_sub = format!(
            "{} • {}",
            if menu.is_album { "По альбому" } else { "По плейлисту" },
            display_name
        );
        let wave_cover = menu.cover_url.clone();

        let lib_max_h = (self.viewport_h - top_y - 12.0).max(160.0);
        let is_lg = self.is_liquid_glass();
        let mut card = div()
            .id("lib_ctx_card")
            .when(!is_lg, |d| {
                d.absolute()
                    .left(px(left_x))
                    .top(px(top_y))
                    .w(px(menu_w))
                    .rounded(px(10.))
                    .bg(theme::bg_popover())
                    .border_1()
                    .border_color(rgba(0xffffff1c))
                    .shadow(soft_card_shadow())
            })
            .when(is_lg, |d| d.w_full())
            .max_h(px(lib_max_h))
            .overflow_y_scroll()
            .p_1p5()
            .flex()
            .flex_col()
            .gap_0p5()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .when_some(lib_toggle_saved, |d, is_saved| {
                d.child(
                    div()
                        .id("lctx_save_lib")
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff16)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.lib_context_menu = None;
                            this.confirm_delete_playlist = None;
                            if let Some(alb_id) = key_save.strip_prefix("alb:") {
                                let alb = this.resolve_album_for_menu(
                                    alb_id,
                                    &orig_save,
                                    cov_save.as_deref(),
                                );
                                let c = this.core.clone();
                                this.rt.spawn(async move {
                                    c.toggle_like_album(alb).await;
                                });
                            } else if let Some(rest) = key_save.strip_prefix("pl:")
                                && let Some((o_str, k_str)) = rest.split_once(':')
                                && let (Ok(owner), Ok(kind)) =
                                    (o_str.parse::<u64>(), k_str.parse::<u64>())
                            {
                                let pl = this.resolve_playlist_for_menu(
                                    owner,
                                    kind,
                                    &orig_save,
                                    cov_save.as_deref(),
                                );
                                let c = this.core.clone();
                                this.rt.spawn(async move {
                                    c.toggle_like_playlist(pl).await;
                                });
                            }
                            cx.notify();
                        }))
                        .child(icon(
                            if is_saved {
                                Icon::HeartFilled
                            } else {
                                Icon::HeartOutline
                            },
                            self.s(15.0),
                            if is_saved {
                                theme::heart_red()
                            } else {
                                theme::text_secondary()
                            },
                        ))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::white())
                                .child(if is_saved {
                                    "Убрать из медиатеки"
                                } else {
                                    "Сохранить в медиатеку"
                                }),
                        ),
                )
            })
            .child(
                div()
                    .id("lctx_pin")
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.lib_context_menu = None;
                        this.confirm_delete_playlist = None;
                        let k = key_pin.clone();
                        let mut now_pinned = false;
                        this.core.mutate_settings(|s| {
                            now_pinned = s.toggle_pin(&k);
                        });
                        if now_pinned {
                            this.ensure_library_item_saved(&k, &orig_pin, cov_pin.as_deref());
                        }
                        this.show_toast(if now_pinned { "Закреплено" } else { "Откреплено" });
                        cx.notify();
                    }))
                    .child(icon(
                        Icon::Pin,
                        self.s(15.0),
                        if pinned { theme::accent_gold() } else { theme::text_secondary() },
                    ))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child(if pinned { "Открепить" } else { "Закрепить" }),
                    ),
            )
            .child(
                div()
                    .id("lctx_rename")
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.confirm_delete_playlist = None;
                        this.open_input_modal(
                            InputModal::RenameLibraryItem {
                                key: key_ren.clone(),
                                original_title: orig_ren.clone(),
                            },
                            disp_ren.clone(),
                            window,
                            cx,
                        );
                    }))
                    .child(icon(Icon::Edit, self.s(15.0), theme::text_secondary()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child("Переименовать"),
                    ),
            )
            .when(has_custom, |d| {
                d.child(
                    div()
                        .id("lctx_reset_name")
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff16)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.lib_context_menu = None;
                            this.confirm_delete_playlist = None;
                            let k = key_rst.clone();
                            this.core.mutate_settings(|s| {
                                s.custom_names.remove(&k);
                            });
                            this.show_toast("Оригинальное название восстановлено");
                            cx.notify();
                        }))
                        .child(icon(Icon::Close, self.s(14.0), theme::text_secondary()))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme::text_secondary())
                                .child("Сбросить название"),
                        ),
                )
            })
            .child(
                div()
                    .id("lctx_wave")
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.confirm_delete_playlist = None;
                        this.start_wave_full(
                            vec![wave_seed.clone()],
                            wave_title.clone(),
                            Some(wave_sub.clone()),
                            wave_cover.clone(),
                            cx,
                        );
                    }))
                    .child(icon(Icon::Wave, self.s(15.0), theme::accent_gold()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child(if menu.is_album {
                                "Волна по альбому"
                            } else {
                                "Волна по плейлисту"
                            }),
                    ),
            )
            .when_some(item_url, |d, url| {
                d.child(
                    div()
                        .id("lctx_copy_link")
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffffff16)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.lib_context_menu = None;
                            this.confirm_delete_playlist = None;
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()));
                            this.show_toast("Ссылка скопирована");
                            cx.notify();
                        }))
                        .child(icon(Icon::Link, self.s(15.0), theme::text_secondary()))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::white())
                                .child("Скопировать ссылку"),
                        ),
                )
            })
            .child(div().h(px(1.)).my_1().bg(rgba(0xffffff14)))
            .child(
                div()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::text_muted())
                    .child("В ПАПКУ"),
            );

        for (fi, folder) in self.ui.settings.folders.iter().enumerate() {
            let in_this = cur_folder_id.as_deref() == Some(folder.id.as_str());
            let fid = folder.id.clone();
            let fname = folder.name.clone();
            let k = menu.key.clone();
            let orig_fld = menu.original_title.clone();
            let cov_fld = menu.cover_url.clone();
            card = card.child(
                div()
                    .id(SharedString::from(format!("lctx_fld_{fi}")))
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_1p5()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.lib_context_menu = None;
                        this.confirm_delete_playlist = None;
                        let key_m = k.clone();
                        let fid_m = fid.clone();
                        if in_this {
                            this.core.mutate_settings(|s| {
                                s.remove_item_from_folders(&key_m);
                            });
                            this.show_toast(format!("Убрано из папки «{fname}»"));
                        } else {
                            this.core.mutate_settings(|s| {
                                s.move_item_to_folder(&key_m, &fid_m);
                            });
                            this.ensure_library_item_saved(
                                &key_m,
                                &orig_fld,
                                cov_fld.as_deref(),
                            );
                            this.show_toast(format!("Перенесено в папку «{fname}»"));
                        }
                        cx.notify();
                    }))
                    .child(icon(
                        if in_this { Icon::Check } else { Icon::Folder },
                        self.s(14.0),
                        if in_this {
                            theme::accent_gold()
                        } else {
                            theme::text_secondary()
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .text_color(if in_this {
                                theme::accent_gold()
                            } else {
                                theme::white()
                            })
                            .child(folder.name.clone()),
                    ),
            );
        }

        if cur_folder_id.is_some() {
            card = card.child(
                div()
                    .id("lctx_rm_fld")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_1p5()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.lib_context_menu = None;
                        this.confirm_delete_playlist = None;
                        let k = key_rm_fld.clone();
                        this.core.mutate_settings(|s| {
                            s.remove_item_from_folders(&k);
                        });
                        this.show_toast("Убрано из папки");
                        cx.notify();
                    }))
                    .child(icon(Icon::Close, self.s(14.0), theme::danger_red()))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme::danger_red())
                            .child("Убрать из папки"),
                    ),
            );
        }

        card = card.child(
            div()
                .id("lctx_new_fld")
                .flex()
                .items_center()
                .gap_2p5()
                .px_3()
                .py_1p5()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(rgba(0xffffff16)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.confirm_delete_playlist = None;
                    this.open_input_modal(
                        InputModal::CreateFolder {
                            initial_item: Some(key_new_fld.clone()),
                        },
                        String::new(),
                        window,
                        cx,
                    );
                }))
                .child(icon(Icon::FolderPlus, self.s(14.0), theme::accent_gold()))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::accent_gold())
                        .child("Создать новую папку…"),
                ),
        );

        if let Some((owner, kind)) = own_deletable_pl {
            let confirming_del = self.confirm_delete_playlist == Some((owner, kind));
            card = card
                .child(div().h(px(1.)).my_1().bg(rgba(0xffffff14)))
                .child(
                    div()
                        .id("lctx_del_pl")
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .px_3()
                        .py_2()
                        .rounded(px(6.))
                        .bg(if confirming_del {
                            theme::danger_red()
                        } else {
                            rgba(0x00000000).into()
                        })
                        .hover(move |s| {
                            if confirming_del {
                                s.bg(theme::danger_red())
                            } else {
                                s.bg(rgba(0xff4d4f18))
                            }
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.confirm_delete_playlist == Some((owner, kind)) {
                                this.confirm_delete_playlist = None;
                                this.lib_context_menu = None;
                                invalidate_hybrid_menu_meta_cache();
                                let c = this.core.clone();
                                this.rt.spawn(async move {
                                    c.delete_playlist(kind).await;
                                });
                            } else {
                                this.confirm_delete_playlist = Some((owner, kind));
                                this.show_toast(
                                    "Нажми «Точно удалить?» ещё раз для удаления плейлиста",
                                );
                            }
                            cx.notify();
                        }))
                        .child(icon(
                            Icon::Trash,
                            self.s(14.0),
                            if confirming_del {
                                theme::white()
                            } else {
                                theme::danger_red()
                            },
                        ))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if confirming_del {
                                    theme::white()
                                } else {
                                    theme::danger_red()
                                })
                                .child(if confirming_del {
                                    "Точно удалить?"
                                } else {
                                    "Удалить плейлист"
                                }),
                        ),
                );
        }

        div()
            .id("lib_ctx_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.lib_context_menu = None;
                    this.confirm_delete_playlist = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.lib_context_menu = None;
                    this.confirm_delete_playlist = None;
                    cx.notify();
                }),
            )
            .child(self.wrap_glass_overlay_at(
                "lg_lib_ctx_glass",
                14.0,
                left_x,
                top_y,
                menu_w,
                Some(lib_max_h),
                card,
            ))
    }

    pub(super) fn render_folder_popover(
        &self,
        pop: &FolderPopover,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(folder) = self
            .ui
            .settings
            .folders
            .iter()
            .find(|f| f.id == pop.folder_id)
        else {
            return div().id("fld_pop_empty");
        };

        let fid_ren = folder.id.clone();
        let fname_ren = folder.name.clone();
        let fid_del = folder.id.clone();
        let fname_del = folder.name.clone();
        let confirming_del = self.confirm_delete_folder.as_deref() == Some(folder.id.as_str());

        let min_top = self.top_inset() + 8.0;
        let pop_w = self.s(300.0);
        let max_h = self.s(420.0);
        let left_x = pop
            .x
            .min((self.viewport_w - pop_w - 14.0).max(10.0))
            .max(10.0);
        let top_y = pop
            .y
            .min((self.viewport_h - max_h - 90.0).max(min_top))
            .max(min_top);

        let rows_max_h = (self.viewport_h - top_y - 110.0).clamp(80.0, self.s(340.0).max(80.0));
        let mut rows_inner = div()
            .w_full()
            .min_h_full()
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                cx.stop_propagation();
                if this.folder_scroll.on_wheel(ev) {
                    cx.notify();
                }
            }))
            .flex()
            .flex_col()
            .gap_1();

        let mut shown = 0usize;
        for (idx, item_key) in folder.items.iter().enumerate() {
            if let Some(alb_id) = item_key.strip_prefix("alb:") {
                shown += 1;
                let k = item_key.clone();
                let k_rm = k.clone();
                if let Some(alb) = self.ui.liked_albums.iter().find(|a| a.id == alb_id) {
                    let aid = alb.id.clone();
                    let disp = self.item_display_name(&k, &alb.title);
                    let sub = alb.artist_names();
                    let orig = alb.title.clone();
                    let cov = alb.cover_url(300);
                    let wave_seed = format!("album:{aid}");

                    rows_inner = rows_inner.child(
                        div()
                            .id(SharedString::from(format!("fpop_item_{idx}")))
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .p_1p5()
                            .rounded(px(7.))
                            .hover(|s| s.bg(rgba(0xffffff14)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.folder_popover = None;
                                this.navigate(Page::Album(aid.clone()), cx);
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.lib_context_menu = Some(LibraryContextMenu {
                                        key: k.clone(),
                                        original_title: orig.clone(),
                                        cover_url: cov.clone(),
                                        is_album: true,
                                        wave_seed: wave_seed.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(self.cover_img(alb.cover_url(100), 40.0, 6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::white())
                                            .child(disp),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child(format!("Альбом • {sub}")),
                                    ),
                            )
                            .child(self.render_folder_remove_btn(idx, k_rm, cx)),
                    );
                } else {
                    let aid = alb_id.to_string();
                    let disp = self.item_display_name(&k, &format!("Альбом {alb_id}"));
                    rows_inner = rows_inner.child(
                        div()
                            .id(SharedString::from(format!("fpop_item_{idx}")))
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .p_1p5()
                            .rounded(px(7.))
                            .hover(|s| s.bg(rgba(0xffffff14)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.folder_popover = None;
                                this.navigate(Page::Album(aid.clone()), cx);
                            }))
                            .child(self.cover_img(None, 40.0, 6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::text_secondary())
                                            .child(disp),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .child("Альбом • не в медиатеке"),
                                    ),
                            )
                            .child(self.render_folder_remove_btn(idx, k_rm, cx)),
                    );
                }
            } else if let Some(rest) = item_key.strip_prefix("pl:")
                && let Some((o_str, k_str)) = rest.split_once(':')
                && let (Ok(owner), Ok(kind)) = (o_str.parse::<u64>(), k_str.parse::<u64>())
            {
                shown += 1;
                let k = item_key.clone();
                let k_rm = k.clone();
                if let Some(pl) = self
                    .ui
                    .playlists
                    .iter()
                    .find(|p| p.owner_uid() == owner && p.kind == kind)
                {
                    let disp = self.item_display_name(&k, &pl.title);
                    let sub = if owner == 0 && pl.track_count == 0 {
                        "YouTube Music".to_string()
                    } else {
                        format!("Плейлист • {}", pl.track_count)
                    };
                    let orig = pl.title.clone();
                    let cov = pl.cover_url(300);
                    let wave_seed = format!("playlist:{owner}_{kind}");

                    rows_inner = rows_inner.child(
                        div()
                            .id(SharedString::from(format!("fpop_item_{idx}")))
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .p_1p5()
                            .rounded(px(7.))
                            .hover(|s| s.bg(rgba(0xffffff14)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.folder_popover = None;
                                this.navigate(
                                    Page::Playlist {
                                        owner_uid: owner,
                                        kind,
                                    },
                                    cx,
                                );
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.lib_context_menu = Some(LibraryContextMenu {
                                        key: k.clone(),
                                        original_title: orig.clone(),
                                        cover_url: cov.clone(),
                                        is_album: false,
                                        wave_seed: wave_seed.clone(),
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(self.cover_img(pl.cover_url(100), 40.0, 6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::white())
                                            .child(disp),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(theme::text_secondary())
                                            .child(sub),
                                    ),
                            )
                            .child(self.render_folder_remove_btn(idx, k_rm, cx)),
                    );
                } else {
                    let disp = self.item_display_name(&k, &format!("Плейлист #{kind}"));
                    rows_inner = rows_inner.child(
                        div()
                            .id(SharedString::from(format!("fpop_item_{idx}")))
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .p_1p5()
                            .rounded(px(7.))
                            .hover(|s| s.bg(rgba(0xffffff14)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.folder_popover = None;
                                this.navigate(
                                    Page::Playlist {
                                        owner_uid: owner,
                                        kind,
                                    },
                                    cx,
                                );
                            }))
                            .child(self.cover_img(None, 40.0, 6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::text_secondary())
                                            .child(disp),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(theme::text_muted())
                                            .child("Плейлист • не в медиатеке"),
                                    ),
                            )
                            .child(self.render_folder_remove_btn(idx, k_rm, cx)),
                    );
                }
            } else {
                shown += 1;
                let k_rm = item_key.clone();
                rows_inner = rows_inner.child(
                    div()
                        .id(SharedString::from(format!("fpop_item_{idx}")))
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .p_1p5()
                        .rounded(px(7.))
                        .child(self.cover_img(None, 40.0, 6.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::text_secondary())
                                        .child(item_key.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .child("Недоступный элемент"),
                                ),
                        )
                        .child(self.render_folder_remove_btn(idx, k_rm, cx)),
                );
            }
        }

        if shown == 0 {
            rows_inner = rows_inner.child(
                div()
                    .py_6()
                    .px_3()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .text_center()
                    .child("Папка пуста — перетащи альбом/плейлист на папку в медиатеке или добавь через ПКМ"),
            );
        }

        let rows = div()
            .id("fld_pop_scroll")
            .track_scroll(&self.folder_scroll)
            .max_h(px(rows_max_h))
            .overflow_y_scroll()
            .child(rows_inner);

        let is_lg = self.is_liquid_glass();
        let card = div()
            .id("fld_pop_card")
            .when(!is_lg, |d| {
                d.absolute()
                    .left(px(left_x))
                    .top(px(top_y))
                    .w(px(pop_w))
                    .rounded(px(12.))
                    .bg(theme::bg_popover())
                    .border_1()
                    .border_color(rgba(0xffffff20))
                    .shadow(soft_card_shadow())
            })
            .when(is_lg, |d| d.w_full())
            .p_3()
            .flex()
            .flex_col()
            .gap_2p5()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pb_1()
                    .border_b_1()
                    .border_color(rgba(0xffffff14))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(Icon::Folder, self.s(16.0), theme::accent_gold()))
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::white())
                                    .child(folder.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("fpop_ren")
                                    .p_1p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(0xffffff18)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.confirm_delete_folder = None;
                                        this.open_input_modal(
                                            InputModal::RenameFolder {
                                                folder_id: fid_ren.clone(),
                                            },
                                            fname_ren.clone(),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(icon(Icon::Edit, self.s(13.0), theme::text_secondary())),
                            )
                            .child(
                                div()
                                    .id("fpop_del")
                                    .when(confirming_del, |d| {
                                        d.px_2p5()
                                            .py_1()
                                            .rounded_full()
                                            .bg(theme::danger_red())
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::white())
                                            .whitespace_nowrap()
                                    })
                                    .when(!confirming_del, |d| {
                                        d.p_1p5()
                                            .rounded_full()
                                            .hover(|s| s.bg(rgba(0xff4d4f20)))
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.confirm_delete_folder.as_deref()
                                            == Some(fid_del.as_str())
                                        {
                                            this.confirm_delete_folder = None;
                                            this.folder_popover = None;
                                            let f = fid_del.clone();
                                            this.core.mutate_settings(|s| {
                                                s.folders.retain(|x| x.id != f);
                                            });
                                            this.show_toast(format!("Папка «{fname_del}» удалена"));
                                        } else {
                                            this.confirm_delete_folder = Some(fid_del.clone());
                                            this.show_toast(
                                                "Нажми «Точно удалить?» ещё раз для удаления папки",
                                            );
                                        }
                                        cx.notify();
                                    }))
                                    .when(confirming_del, |d| d.child("Точно удалить?"))
                                    .when(!confirming_del, |d| {
                                        d.child(icon(Icon::Trash, self.s(13.0), theme::danger_red()))
                                    }),
                            ),
                    ),
            )
            .child(rows);

        div()
            .id("fld_pop_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.folder_popover = None;
                    this.confirm_delete_folder = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.folder_popover = None;
                    this.confirm_delete_folder = None;
                    cx.notify();
                }),
            )
            .child(self.wrap_glass_overlay_at(
                "lg_fld_pop_glass",
                18.0,
                left_x,
                top_y,
                pop_w,
                None,
                card,
            ))
    }

    pub(super) fn render_artist_context_menu(
        &self,
        menu: &ArtistContextMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let min_top = self.top_inset() + 8.0;
        let menu_w = self.s(254.0);
        let trashbin_on = self.ui.settings.modules.trashbin;
        let artist_liked = self.ui.liked_artists.iter().any(|a| a.id == menu.artist_id);
        let artist_blocked = {
            let lower = menu.artist_name.trim().to_lowercase();
            self.ui
                .settings
                .modules
                .blocked_artists
                .iter()
                .any(|b| b.trim().to_lowercase() == lower)
        };
        let est_h = self.s(if trashbin_on { 256.0 } else { 212.0 });
        let left_x = menu
            .x
            .min((self.viewport_w - menu_w - 12.0).max(8.0))
            .max(8.0);
        let top_y = menu
            .y
            .min((self.viewport_h - est_h - 12.0).max(min_top))
            .max(min_top);

        let aid_open = menu.artist_id.clone();
        let aid_like = menu.artist_id.clone();
        let name_like = menu.artist_name.clone();
        let cov_like = menu.cover_url.clone();
        let aid_wave = menu.artist_id.clone();
        let name_wave = menu.artist_name.clone();
        let cov_wave = menu.cover_url.clone();
        let aid_mix = menu.artist_id.clone();
        let name_mix = menu.artist_name.clone();
        let artist_url = if let Some(raw) = menu.artist_id.strip_prefix(noctune_api::YT_ID_PREFIX) {
            format!("https://music.youtube.com/channel/{raw}")
        } else {
            format!("https://music.yandex.ru/artist/{}", menu.artist_id)
        };
        let name_block = menu.artist_name.clone();

        let is_lg = self.is_liquid_glass();
        let card = div()
            .id("actx_card")
            .when(!is_lg, |d| {
                d.absolute()
                    .left(px(left_x))
                    .top(px(top_y))
                    .w(px(menu_w))
                    .rounded(px(10.))
                    .bg(theme::bg_popover())
                    .border_1()
                    .border_color(rgba(0xffffff1c))
                    .shadow(soft_card_shadow())
            })
            .when(is_lg, |d| d.w_full())
            .p_1p5()
            .flex()
            .flex_col()
            .gap_0p5()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("actx_open")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.artist_context_menu = None;
                        this.navigate(Page::Artist(aid_open.clone()), cx);
                    }))
                    .child(icon(Icon::Artist, self.s(15.0), theme::text_secondary()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child("Открыть артиста"),
                    ),
            )
            .child(
                div()
                    .id("actx_like")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.artist_context_menu = None;
                        let art = this.resolve_artist_for_menu(
                            &aid_like,
                            &name_like,
                            cov_like.as_deref(),
                        );
                        let c = this.core.clone();
                        this.rt.spawn(async move {
                            c.toggle_like_artist(art).await;
                        });
                        cx.notify();
                    }))
                    .child(icon(
                        if artist_liked {
                            Icon::HeartFilled
                        } else {
                            Icon::HeartOutline
                        },
                        self.s(15.0),
                        if artist_liked {
                            theme::heart_red()
                        } else {
                            theme::text_secondary()
                        },
                    ))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child(if artist_liked {
                                "Убрать из любимых"
                            } else {
                                "В любимые артисты"
                            }),
                    ),
            )
            .child(
                div()
                    .id("actx_wave")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start_wave_full(
                            vec![format!("artist:{aid_wave}")],
                            format!("Похоже на {name_wave}"),
                            Some(format!("По артисту • {name_wave}")),
                            cov_wave.clone(),
                            cx,
                        );
                    }))
                    .child(icon(Icon::Wave, self.s(15.0), theme::accent_gold()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child("Волна по артисту"),
                    ),
            )
            .child(
                div()
                    .id("actx_wave_mix")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.artist_context_menu = None;
                        this.wave_base_seed = Some((
                            format!("artist:{aid_mix}"),
                            format!("Артист: {name_mix}"),
                        ));
                        this.navigate(Page::Wave, cx);
                        this.show_toast(format!("«{name_mix}» добавлен базой в конструктор Волны"));
                    }))
                    .child(icon(Icon::Plus, self.s(15.0), theme::text_secondary()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child("В конструктор волны"),
                    ),
            )
            .child(
                div()
                    .id("actx_link")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.artist_context_menu = None;
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(artist_url.clone()));
                        this.show_toast("Ссылка скопирована");
                        cx.notify();
                    }))
                    .child(icon(Icon::Link, self.s(15.0), theme::text_secondary()))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .child("Скопировать ссылку"),
                    ),
            )
            .when(trashbin_on, |d| {
                d.child(div().h(px(1.)).my_1().bg(rgba(0xffffff14)))
                    .child(
                        div()
                            .id("actx_block")
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .px_3()
                            .py_2()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |s| {
                                if artist_blocked {
                                    s.bg(rgba(0xffffff16))
                                } else {
                                    s.bg(rgba(0xff4d4f18))
                                }
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.artist_context_menu = None;
                                if artist_blocked {
                                    this.core.unblock_artist(&name_block);
                                } else {
                                    this.core.block_artist(name_block.clone());
                                }
                                cx.notify();
                            }))
                            .child(icon(
                                if artist_blocked {
                                    Icon::Check
                                } else {
                                    Icon::Trash
                                },
                                self.s(14.0),
                                if artist_blocked {
                                    theme::accent_gold()
                                } else {
                                    theme::danger_red()
                                },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if artist_blocked {
                                        theme::accent_gold()
                                    } else {
                                        theme::danger_red()
                                    })
                                    .child(if artist_blocked {
                                        "Вернуть артиста из Trashbin"
                                    } else {
                                        "Скрыть артиста"
                                    }),
                            ),
                    )
            });

        div()
            .id("actx_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.artist_context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.artist_context_menu = None;
                    cx.notify();
                }),
            )
            .child(self.wrap_glass_overlay_at(
                "lg_actx_glass",
                14.0,
                left_x,
                top_y,
                menu_w,
                None,
                card,
            ))
    }

    pub(super) fn render_folder_context_menu(
        &self,
        menu: &FolderContextMenu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(folder) = self
            .ui
            .settings
            .folders
            .iter()
            .find(|f| f.id == menu.folder_id)
        else {
            return div().id("fctx_empty");
        };
        let fid_ren = folder.id.clone();
        let fname_ren = folder.name.clone();
        let fid_del = folder.id.clone();
        let fname_del = folder.name.clone();
        let confirming_del = self.confirm_delete_folder.as_deref() == Some(folder.id.as_str());

        let min_top = self.top_inset() + 8.0;
        let menu_w = self.s(210.0);
        let left_x = menu
            .x
            .min((self.viewport_w - menu_w - 12.0).max(8.0))
            .max(8.0);
        let top_y = menu
            .y
            .min((self.viewport_h - self.s(110.0) - 12.0).max(min_top))
            .max(min_top);

        let is_lg = self.is_liquid_glass();
        let card = div()
            .id("fctx_card")
            .when(!is_lg, |d| {
                d.absolute()
                    .left(px(left_x))
                    .top(px(top_y))
                    .w(px(menu_w))
                    .rounded(px(10.))
                    .bg(theme::bg_popover())
                    .border_1()
                    .border_color(rgba(0xffffff1c))
                    .shadow(soft_card_shadow())
            })
            .when(is_lg, |d| d.w_full())
            .p_1p5()
            .flex()
            .flex_col()
            .gap_0p5()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("fctx_ren")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff16)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.confirm_delete_folder = None;
                        this.open_input_modal(
                            InputModal::RenameFolder {
                                folder_id: fid_ren.clone(),
                            },
                            fname_ren.clone(),
                            window,
                            cx,
                        );
                    }))
                    .child(icon(Icon::Edit, self.s(14.0), theme::text_secondary()))
                    .child(div().text_sm().text_color(theme::white()).child("Переименовать папку")),
            )
            .child(
                div()
                    .id("fctx_del")
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .bg(if confirming_del {
                        theme::danger_red()
                    } else {
                        rgba(0x00000000).into()
                    })
                    .cursor_pointer()
                    .hover(move |s| {
                        if confirming_del {
                            s.bg(theme::danger_red())
                        } else {
                            s.bg(rgba(0xff4d4f18))
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.confirm_delete_folder.as_deref() == Some(fid_del.as_str()) {
                            this.confirm_delete_folder = None;
                            this.folder_context_menu = None;
                            let f = fid_del.clone();
                            this.core.mutate_settings(|s| {
                                s.folders.retain(|x| x.id != f);
                            });
                            this.show_toast(format!("Папка «{fname_del}» удалена"));
                        } else {
                            this.confirm_delete_folder = Some(fid_del.clone());
                            this.show_toast(
                                "Нажми «Точно удалить?» ещё раз для удаления папки",
                            );
                        }
                        cx.notify();
                    }))
                    .child(icon(
                        Icon::Trash,
                        self.s(14.0),
                        if confirming_del {
                            theme::white()
                        } else {
                            theme::danger_red()
                        },
                    ))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(if confirming_del {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if confirming_del {
                                theme::white()
                            } else {
                                theme::danger_red()
                            })
                            .child(if confirming_del {
                                "Точно удалить?"
                            } else {
                                "Удалить папку"
                            }),
                    ),
            );

        div()
            .id("fctx_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.folder_context_menu = None;
                    this.confirm_delete_folder = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.folder_context_menu = None;
                    this.confirm_delete_folder = None;
                    cx.notify();
                }),
            )
            .child(self.wrap_glass_overlay_at(
                "lg_fctx_glass",
                14.0,
                left_x,
                top_y,
                menu_w,
                None,
                card,
            ))
    }

    pub(super) fn render_input_modal(&self, modal: &InputModal, cx: &mut Context<Self>) -> impl IntoElement {
        let override_track_id = match modal {
            InputModal::SetLocalAudioOverride { track_id, .. } => Some(track_id.clone()),
            _ => None,
        };
        let (title, subtitle, placeholder, action_label): (
            &'static str,
            Option<String>,
            &'static str,
            &'static str,
        ) = match modal {
            InputModal::RenameLibraryItem { .. } => (
                "Переименовать",
                None,
                "Новое название (пустое — сброс)...",
                "Сохранить",
            ),
            InputModal::CreateFolder { .. } => (
                "Новая папка",
                None,
                "Например: Качалка, Ночное, 2026...",
                "Создать",
            ),
            InputModal::RenameFolder { .. } => (
                "Переименовать папку",
                None,
                "Название папки...",
                "Сохранить",
            ),
            InputModal::SaveWavePreset { .. } => (
                "Сохранить пресет волны",
                None,
                "Название пресета...",
                "Сохранить",
            ),
            InputModal::RenameWavePreset { .. } => (
                "Переименовать пресет",
                None,
                "Название пресета...",
                "Сохранить",
            ),
            InputModal::RenameMultivibeRoom { .. } => (
                "Переименовать «Мою волну на двоих»",
                None,
                "Новое название комнаты...",
                "Сохранить",
            ),
            InputModal::SaveQueueAsPlaylist => (
                "Сохранить очередь в плейлист",
                None,
                "Название нового плейлиста...",
                "Создать плейлист",
            ),
            InputModal::AddTrackTag { track_title, .. } => (
                "Добавить тег к треку",
                Some(track_title.clone()),
                "Например: gym, ночной, дрифт",
                "Добавить",
            ),
            InputModal::SetLocalAudioOverride { track_title, .. } => (
                "Локальная подмена аудио (Uncensor)",
                Some(track_title.clone()),
                "/путь/к/оригиналу.flac или .mp3 (пусто — сбросить)",
                "Сохранить",
            ),
            InputModal::AddBookmark => (
                "Закладка на таймкод",
                self.ui.current_track.as_ref().map(|t| {
                    format!(
                        "{} · {}",
                        t.display_title(),
                        theme::format_mmss(self.live_pos_secs)
                    )
                }),
                "Заметка (например: крутой дроп)",
                "Сохранить",
            ),
        };

        let is_lg = self.is_liquid_glass();
        let modal_card = div()
            .w_full()
            .when(!is_lg, |d| {
                d.rounded(px(14.))
                    .bg(theme::bg_popover())
                    .border_1()
                    .border_color(rgba(0xffffff1e))
                    .shadow(soft_card_shadow())
            })
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::white())
                                            .child(title),
                                    )
                                    .when_some(subtitle, |d, sub| {
                                        d.child(
                                            div()
                                                .truncate()
                                                .text_xs()
                                                .text_color(theme::text_secondary())
                                                .child(sub),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .id("modal_close_x")
                                    .p_1()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(0xffffff16)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.input_modal = None;
                                        this.active_field = ActiveField::None;
                                        cx.notify();
                                    }))
                                    .child(icon(Icon::Close, self.s(14.0), theme::text_secondary())),
                            ),
                    )
                    .child(self.render_input_box(
                        "modal_text_input",
                        ActiveField::ModalInput,
                        &self.modal_input,
                        placeholder,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .when_some(override_track_id, |d, expected_tid| {
                                d.child(
                                    div()
                                        .id("modal_pick_file_btn")
                                        .mr_auto()
                                        .px_3()
                                        .py_2()
                                        .rounded_full()
                                        .bg(theme::bg_chip())
                                        .hover(|s| s.bg(theme::bg_chip_hover()))
                                        .active(|s| s.opacity(0.75))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::white())
                                        .whitespace_nowrap()
                                        .on_click(cx.listener(move |_this, _, _, cx| {
                                            let expected_tid = expected_tid.clone();
                                            let rx = cx.prompt_for_paths(PathPromptOptions {
                                                files: true,
                                                directories: false,
                                                multiple: false,
                                                prompt: Some(SharedString::from(
                                                    "Выбрать аудиофайл",
                                                )),
                                            });
                                            cx.spawn(async move |this, cx| {
                                                match rx.await {
                                                    Ok(Ok(Some(paths))) => {
                                                        if let Some(path) =
                                                            paths.into_iter().next()
                                                        {
                                                            let _ = this.update(cx, |this, cx| {
                                                                let still_matching = matches!(
                                                                    &this.input_modal,
                                                                    Some(InputModal::SetLocalAudioOverride { track_id, .. })
                                                                        if track_id == &expected_tid
                                                                );
                                                                if !still_matching {
                                                                    return;
                                                                }
                                                                this.modal_input = path
                                                                    .to_string_lossy()
                                                                    .to_string();
                                                                this.active_field =
                                                                    ActiveField::ModalInput;
                                                                cx.notify();
                                                            });
                                                        }
                                                    }
                                                    Ok(Err(e)) => {
                                                        let _ = this.update(cx, |this, cx| {
                                                            let still_matching = matches!(
                                                                &this.input_modal,
                                                                Some(InputModal::SetLocalAudioOverride { track_id, .. })
                                                                    if track_id == &expected_tid
                                                            );
                                                            if !still_matching {
                                                                return;
                                                            }
                                                            this.show_toast(format!(
                                                                "Не удалось открыть выбор файла: {e}"
                                                            ));
                                                            cx.notify();
                                                        });
                                                    }
                                                    _ => {}
                                                }
                                            })
                                            .detach();
                                        }))
                                        .child(icon(
                                            Icon::Folder,
                                            self.s(13.0),
                                            theme::accent_gold(),
                                        ))
                                        .child("Выбрать файл…"),
                                )
                            })
                            .child(
                                div()
                                    .id("modal_cancel_btn")
                                    .px_4()
                                    .py_2()
                                    .rounded_full()
                                    .bg(theme::bg_chip())
                                    .hover(|s| s.bg(theme::bg_chip_hover()))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::white())
                                    .whitespace_nowrap()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.input_modal = None;
                                        this.active_field = ActiveField::None;
                                        cx.notify();
                                    }))
                                    .child("Отмена"),
                            )
                            .child(
                                div()
                                    .id("modal_submit_btn")
                                    .px_5()
                                    .py_2()
                                    .rounded_full()
                                    .bg(theme::accent_gold())
                                    .hover(|s| s.bg(theme::accent_gold_hover()))
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::text_on_accent())
                                    .whitespace_nowrap()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.submit_input_modal(cx);
                                    }))
                                    .child(action_label),
                            ),
                    );

        div()
            .id("input_modal_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .bg(rgba(0x000000aa))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.input_modal = None;
                    this.active_field = ActiveField::None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.input_modal = None;
                    this.active_field = ActiveField::None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(self.spx(420.))
                    .max_w(px((self.viewport_w - 32.0).max(280.0)))
                    .child(self.wrap_glass_overlay("lg_input_modal_glass", 18.0, modal_card)),
            )
    }

    pub(super) fn render_playlist_picker(&self, track: &Track, cx: &mut Context<Self>) -> impl IntoElement {
        let my_uid = self.ui.account.as_ref().map(|a| a.account.uid).unwrap_or(0);
        let list_max_h = if self.viewport_h.is_finite() {
            (self.viewport_h - 180.0).clamp(80.0, 360.0)
        } else {
            360.0
        };
        let mut list_inner = div()
            .w_full()
            .min_h_full()
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                cx.stop_propagation();
                if this.modal_scroll.on_wheel(ev) {
                    cx.notify();
                }
            }))
            .flex()
            .flex_col()
            .gap_1();
        let mut editable_count = 0usize;
        for (i, pl) in self.ui.playlists.iter().enumerate() {
            let owner = pl.owner_uid();
            let is_hybrid = owner == 0;
            if (!is_hybrid && owner != my_uid) || (!is_hybrid && pl.kind == 3) {
                continue;
            }
            editable_count += 1;
            let kind = pl.kind;
            let tr = track.clone();
            let disp_title = self.item_display_name(&playlist_key(owner, kind), &pl.title);
            let is_hybrid_or_yt = is_hybrid || pl.is_hybrid_or_youtube();
            let has_ym_tracks = pl.tracks.iter().any(|e| !e.id.starts_with("yt:"));
            let has_yt_tracks = pl.tracks.iter().any(|e| e.id.starts_with("yt:"));
            let source_pill_label = if is_hybrid_or_yt {
                if has_ym_tracks && has_yt_tracks {
                    Some("ГИБРИД")
                } else if !self.is_youtube_only() {
                    Some("YT")
                } else {
                    None
                }
            } else {
                None
            };
            list_inner = list_inner.child(
                div()
                    .id(SharedString::from(format!("pick_pl_{i}")))
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .rounded(px(6.))
                    .hover(|s| s.bg(theme::bg_row_hover()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.playlist_picker_track = None;
                        this.playlist_picker_new_name.clear();
                        if this.active_field == ActiveField::PlaylistPickerNew {
                            this.active_field = ActiveField::None;
                        }
                        let c = this.core.clone();
                        let t = tr.clone();
                        this.rt
                            .spawn(async move { c.add_track_to_playlist(kind, t).await });
                        cx.notify();
                    }))
                    .child(self.cover_img(pl.cover_url(100), 38.0, 5.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(disp_title),
                            )
                            .when_some(source_pill_label, |d, lbl| {
                                d.child(self.render_source_pill(lbl, true, false))
                            }),
                    ),
            );
        }
        if editable_count == 0 {
            let empty_ink = if self.is_liquid_glass() {
                super::liquid_glass_views::lg_secondary_ink()
            } else {
                theme::text_muted()
            };
            list_inner = list_inner.child(
                div()
                    .py_5()
                    .text_sm()
                    .text_color(empty_ink)
                    .child("Нет своих плейлистов — создай новый выше и трек добавится сразу."),
            );
        }
        let list = div()
            .id("picker_scroll")
            .track_scroll(&self.modal_scroll)
            .max_h(px(list_max_h))
            .overflow_y_scroll()
            .child(list_inner);

        let tr_new = track.clone();
        let can_create_new = !self.playlist_picker_new_name.trim().is_empty();
        let create_row = div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().min_w_0().child(self.render_input_box(
                "pl_picker_new_inp",
                ActiveField::PlaylistPickerNew,
                &self.playlist_picker_new_name,
                "Новый плейлист...",
                cx,
            )))
            .child(
                div()
                    .id("pl_picker_new_btn")
                    .flex_shrink_0()
                    .px_3()
                    .h(self.spx(36.))
                    .rounded(px(8.))
                    .bg(if can_create_new {
                        theme::accent_gold()
                    } else {
                        theme::bg_chip()
                    })
                    .when(can_create_new, |d| {
                        d.hover(|s| s.bg(theme::accent_gold_hover()))
                    })
                    .when(!can_create_new, |d| {
                        d.hover(|s| s.bg(theme::bg_chip_hover()))
                    })
                    .active(|s| s.opacity(0.75))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(if can_create_new {
                        theme::text_on_accent()
                    } else {
                        theme::text_secondary()
                    })
                    .whitespace_nowrap()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let name = this.playlist_picker_new_name.trim().to_string();
                        if name.is_empty() {
                            this.active_field = ActiveField::PlaylistPickerNew;
                            this.focus_handle.focus(window, cx);
                            cx.notify();
                            return;
                        }
                        this.playlist_picker_track = None;
                        this.playlist_picker_new_name.clear();
                        if this.active_field == ActiveField::PlaylistPickerNew {
                            this.active_field = ActiveField::None;
                        }
                        let c = this.core.clone();
                        let t = tr_new.clone();
                        this.rt
                            .spawn(async move { c.create_playlist_with_track(name, t).await });
                        cx.notify();
                    }))
                    .child(icon(
                        Icon::Plus,
                        self.s(12.0),
                        if can_create_new {
                            theme::text_on_accent()
                        } else {
                            theme::text_secondary()
                        },
                    ))
                    .child("Создать и добавить"),
            );

        let is_lg = self.is_liquid_glass();
        let picker_card = div()
            .w_full()
            .when(!is_lg, |d| {
                d.rounded(px(12.))
                    .bg(theme::bg_popover())
                    .border_1()
                    .border_color(theme::hairline())
                    .shadow(soft_card_shadow())
            })
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .child(format!("Добавить «{}»", track.display_title())),
                    )
                    .child(
                        div()
                            .id("pick_close")
                            .flex_shrink_0()
                            .p_1()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.playlist_picker_track = None;
                                this.playlist_picker_new_name.clear();
                                if this.active_field == ActiveField::PlaylistPickerNew {
                                    this.active_field = ActiveField::None;
                                }
                                cx.notify();
                            }))
                            .child(icon(Icon::Close, self.s(15.0), theme::text_secondary())),
                    ),
            )
            .child(create_row)
            .child(div().h(px(1.)).bg(theme::hairline()))
            .child(list);

        div()
            .id("picker_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .bg(rgba(0x000000aa))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.playlist_picker_track = None;
                    this.playlist_picker_new_name.clear();
                    if this.active_field == ActiveField::PlaylistPickerNew {
                        this.active_field = ActiveField::None;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.playlist_picker_track = None;
                    this.playlist_picker_new_name.clear();
                    if this.active_field == ActiveField::PlaylistPickerNew {
                        this.active_field = ActiveField::None;
                    }
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(self.spx(440.))
                    .max_w(px((self.viewport_w - 32.0).max(280.0)))
                    .child(self.wrap_glass_overlay("lg_picker_glass", 18.0, picker_card)),
            )
    }

    pub(super) fn render_yt_versions_modal(
        &self,
        modal: &YtVersionsModalState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_ym_base = !modal.track.is_youtube();
        let pinned_vid = if is_ym_base {
            self.cached_yt_pinned_vid(&modal.track.id)
        } else {
            None
        };
        let ym_id_base = modal.track.id.clone();
        let retry_track = modal.track.clone();
        let list_max_h = if self.viewport_h.is_finite() {
            (self.viewport_h - 240.0).clamp(80.0, 440.0)
        } else {
            320.0
        };

        let body: gpui::AnyElement = if modal.loading {
            div()
                .py_8()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::white())
                        .child("Ищу версии на YouTube Music…"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child("Live, Remix, Slowed, Acoustic и официальные клипы"),
                )
                .into_any_element()
        } else if let Some(ref err) = modal.error {
            let err_msg = err.clone();
            let tr_retry = retry_track.clone();
            div()
                .p_4()
                .rounded(px(10.))
                .bg(theme::with_alpha(theme::danger_red(), 0.10))
                .border_1()
                .border_color(theme::with_alpha(theme::danger_red(), 0.35))
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme::danger_red())
                        .child(err_msg),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .child(self.action_chip(
                            "yt_ver_retry",
                            "Повторить",
                            cx.listener(move |this, _, _, cx| {
                                invalidate_yt_pinned_vid_cache();
                                this.open_yt_versions(tr_retry.clone(), cx);
                            }),
                        )),
                )
                .into_any_element()
        } else if modal.versions.is_empty() {
            let tr_retry = retry_track.clone();
            div()
                .py_8()
                .flex()
                .flex_col()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .text_sm()
                        .text_color(theme::text_secondary())
                        .child("Версии на YouTube Music не найдены"),
                )
                .child(self.action_chip(
                    "yt_ver_empty_retry",
                    "Повторить поиск",
                    cx.listener(move |this, _, _, cx| {
                        invalidate_yt_pinned_vid_cache();
                        this.open_yt_versions(tr_retry.clone(), cx);
                    }),
                ))
                .into_any_element()
        } else {
            let mut list_inner = div()
                .w_full()
                .min_h_full()
                .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                    cx.stop_propagation();
                    if this.modal_scroll.on_wheel(ev) {
                        cx.notify();
                    }
                }))
                .flex()
                .flex_col()
                .gap_1p5();

            for (vi, ver) in modal.versions.iter().enumerate() {
                let (cat_label, cat_color) = match ver.category {
                    YtTrackCategory::Live => ("Live", theme::danger_red()),
                    YtTrackCategory::Remix => ("Remix", theme::accent_secondary()),
                    YtTrackCategory::Slowed => ("Slowed", theme::liked_purple()),
                    YtTrackCategory::Acoustic => ("Acoustic", theme::badge_green()),
                    YtTrackCategory::Video => ("Клип", theme::accent_gold()),
                    YtTrackCategory::Song => ("Трек", theme::text_secondary()),
                    YtTrackCategory::Other => ("Версия", theme::text_secondary()),
                };
                let dur_str = ver
                    .duration_secs
                    .map(|s| theme::format_mmss(s as f64))
                    .unwrap_or_else(|| "—:—".to_string());
                let meta_line = match ver.views_text.as_deref().filter(|s| !s.is_empty()) {
                    Some(views) => format!("{} · {} · {views}", ver.artist_names(), dur_str),
                    None => format!("{} · {}", ver.artist_names(), dur_str),
                };
                let is_pinned = pinned_vid.as_deref() == Some(ver.video_id.as_str());
                let v_play = ver.clone();
                let v_queue = ver.clone();
                let v_queue_title = ver.title.clone();
                let v_pin = ver.clone();
                let ym_id_pin = ym_id_base.clone();

                list_inner = list_inner.child(
                    div()
                        .id(SharedString::from(format!("yt_ver_row_{vi}")))
                        .w_full()
                        .p_2()
                        .rounded(px(8.))
                        .bg(if is_pinned {
                            theme::with_alpha(theme::accent_gold(), 0.10)
                        } else {
                            theme::bg_card()
                        })
                        .border_1()
                        .border_color(if is_pinned {
                            theme::with_alpha(theme::accent_gold(), 0.38)
                        } else {
                            theme::hairline()
                        })
                        .hover(|s| s.bg(theme::bg_row_hover()))
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .child(self.cover_img(ver.cover_url.clone(), 44.0, 6.0))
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
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme::white())
                                                .child(ver.title.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .px_1p5()
                                                .py(px(1.))
                                                .rounded(px(4.))
                                                .bg(theme::with_alpha(cat_color, 0.16))
                                                .border_1()
                                                .border_color(theme::with_alpha(cat_color, 0.40))
                                                .text_size(self.spx(10.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(cat_color)
                                                .whitespace_nowrap()
                                                .child(cat_label),
                                        )
                                        .when(ver.is_explicit, |d| {
                                            d.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px_1()
                                                    .py(px(1.))
                                                    .rounded(px(3.))
                                                    .bg(rgba(0xffffff1a))
                                                    .text_size(self.spx(9.5))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme::text_secondary())
                                                    .child("E"),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme::text_secondary())
                                        .child(meta_line),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("yt_ver_play_{vi}")))
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded_full()
                                        .bg(theme::accent_gold())
                                        .hover(|s| s.bg(theme::accent_gold_hover()))
                                        .active(|s| s.opacity(0.78))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::text_on_accent())
                                        .whitespace_nowrap()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            invalidate_yt_pinned_vid_cache();
                                            this.play_yt_version(v_play.clone(), cx);
                                        }))
                                        .child(icon(Icon::Play, self.s(11.0), theme::text_on_accent()))
                                        .child("Играть"),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("yt_ver_q_{vi}")))
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded_full()
                                        .bg(theme::bg_chip())
                                        .hover(|s| s.bg(theme::bg_chip_hover()))
                                        .active(|s| s.opacity(0.78))
                                        .cursor_pointer()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::white())
                                        .whitespace_nowrap()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.queue_yt_version(v_queue.clone(), false, cx);
                                            this.show_toast(format!(
                                                "Добавлено в очередь: {v_queue_title}"
                                            ));
                                        }))
                                        .child("В очередь"),
                                )
                                .when(is_ym_base, |d| {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!("yt_ver_pin_{vi}")))
                                            .px_2p5()
                                            .py_1p5()
                                            .rounded_full()
                                            .bg(if is_pinned {
                                                theme::with_alpha(theme::accent_gold(), 0.22)
                                            } else {
                                                theme::bg_chip()
                                            })
                                            .border_1()
                                            .border_color(if is_pinned {
                                                theme::accent_gold()
                                            } else {
                                                theme::hairline()
                                            })
                                            .hover(|s| s.bg(theme::bg_chip_hover()))
                                            .active(|s| s.opacity(0.78))
                                            .cursor_pointer()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if is_pinned {
                                                theme::accent_gold()
                                            } else {
                                                theme::text_secondary()
                                            })
                                            .whitespace_nowrap()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let core_ptr =
                                                    std::sync::Arc::as_ptr(&this.core) as usize;
                                                if is_pinned {
                                                    set_cached_yt_pinned_vid(
                                                        core_ptr,
                                                        ym_id_pin.clone(),
                                                        None,
                                                    );
                                                    this.unpin_yt_version(ym_id_pin.clone(), cx);
                                                } else {
                                                    set_cached_yt_pinned_vid(
                                                        core_ptr,
                                                        ym_id_pin.clone(),
                                                        Some(v_pin.video_id.clone()),
                                                    );
                                                    this.pin_yt_version(
                                                        ym_id_pin.clone(),
                                                        v_pin.clone(),
                                                        cx,
                                                    );
                                                }
                                            }))
                                            .child(if is_pinned {
                                                "Открепить"
                                            } else {
                                                "Закрепить за треком"
                                            }),
                                    )
                                }),
                        ),
                );
            }

            div()
                .id("yt_ver_scroll")
                .track_scroll(&self.modal_scroll)
                .max_h(px(list_max_h))
                .overflow_y_scroll()
                .child(list_inner)
                .into_any_element()
        };

        let ym_id_unpin = ym_id_base.clone();
        let is_lg = self.is_liquid_glass();
        let yt_ver_card = div()
            .w_full()
            .when(!is_lg, |d| {
                d.rounded(px(14.))
                    .bg(theme::bg_popover())
                    .border_1()
                    .border_color(rgba(0xffffff1e))
                    .shadow(soft_card_shadow())
            })
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::white())
                                            .child("Версии с YouTube"),
                                    )
                                    .child(self.render_source_pill("YT", true, false)),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(format!(
                                        "{} — {}",
                                        modal.track.artist_names(),
                                        modal.track.display_title()
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("yt_ver_close")
                            .flex_shrink_0()
                            .p_1()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                invalidate_yt_pinned_vid_cache();
                                this.close_yt_versions(cx);
                            }))
                            .child(icon(Icon::Close, self.s(15.0), theme::text_secondary())),
                    ),
            )
            .when_some(pinned_vid, |d, vid| {
                d.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded(px(8.))
                        .bg(theme::with_alpha(theme::accent_gold(), 0.12))
                        .border_1()
                        .border_color(theme::with_alpha(theme::accent_gold(), 0.32))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::accent_gold())
                                .child(format!("Закреплена YT-версия (ID: {vid})")),
                        )
                        .child(self.action_chip(
                            "yt_ver_unpin_hdr",
                            "Открепить",
                            cx.listener(move |this, _, _, cx| {
                                let core_ptr = std::sync::Arc::as_ptr(&this.core) as usize;
                                set_cached_yt_pinned_vid(core_ptr, ym_id_unpin.clone(), None);
                                this.unpin_yt_version(ym_id_unpin.clone(), cx);
                            }),
                        )),
                )
            })
            .child(div().h(px(1.)).bg(theme::hairline()))
            .child(body);

        div()
            .id("yt_ver_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .bg(rgba(0x000000aa))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    invalidate_yt_pinned_vid_cache();
                    this.close_yt_versions(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    invalidate_yt_pinned_vid_cache();
                    this.close_yt_versions(cx);
                }),
            )
            .child(
                div()
                    .w(self.spx(640.))
                    .max_w(px((self.viewport_w - 32.0).max(300.0)))
                    .child(self.wrap_glass_overlay("lg_yt_ver_glass", 18.0, yt_ver_card)),
            )
    }

    pub(super) fn render_yt_import_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.yt_import_busy;
        let is_lg = self.is_liquid_glass();
        let yt_imp_card = div()
            .w_full()
            .when(!is_lg, |d| {
                d.rounded(px(14.))
                    .bg(theme::bg_popover())
                    .border_1()
                    .border_color(rgba(0xffffff1e))
                    .shadow(soft_card_shadow())
            })
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::white())
                                            .child("Импорт плейлиста YouTube Music"),
                                    )
                                    .when(!self.is_youtube_only(), |d| {
                                        d.child(self.render_source_pill("YT", true, false))
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme::text_secondary())
                                    .child(if self.is_youtube_only() {
                                        "Вставь ссылку на плейлист или ID (PL...) — плейлист добавится в медиатеку"
                                    } else {
                                        "Вставь ссылку на плейлист или ID (PL...) — создастся гибридный плейлист"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("yt_imp_close")
                            .flex_shrink_0()
                            .p_1()
                            .rounded_full()
                            .hover(|s| s.bg(theme::bg_row_hover()))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_yt_playlist_import(cx);
                            }))
                            .child(icon(Icon::Close, self.s(15.0), theme::text_secondary())),
                    ),
            )
            .child(self.render_input_box(
                "yt_import_url_in",
                ActiveField::YtPlaylistImport,
                &self.yt_import_url_buf,
                "https://music.youtube.com/playlist?list=PL...",
                cx,
            ))
            .when(busy, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme::accent_gold())
                        .child("Загружаю треки плейлиста с YouTube Music…"),
                )
            })
            .when_some(self.yt_import_error.clone(), |d, err| {
                d.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded(px(8.))
                        .bg(theme::with_alpha(theme::danger_red(), 0.12))
                        .border_1()
                        .border_color(theme::with_alpha(theme::danger_red(), 0.36))
                        .text_xs()
                        .text_color(theme::danger_red())
                        .child(err),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(
                        div()
                            .id("yt_imp_cancel")
                            .px_4()
                            .py_2()
                            .rounded_full()
                            .bg(theme::bg_chip())
                            .hover(|s| s.bg(theme::bg_chip_hover()))
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::white())
                            .whitespace_nowrap()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_yt_playlist_import(cx);
                            }))
                            .child("Отмена"),
                    )
                    .child(
                        div()
                            .id("yt_imp_submit")
                            .px_5()
                            .py_2()
                            .rounded_full()
                            .bg(if busy {
                                theme::bg_chip()
                            } else {
                                theme::accent_gold()
                            })
                            .when(!busy, |d| {
                                d.hover(|s| s.bg(theme::accent_gold_hover()))
                                    .cursor_pointer()
                            })
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(if busy {
                                theme::text_secondary()
                            } else {
                                theme::text_on_accent()
                            })
                            .whitespace_nowrap()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.yt_import_busy {
                                    return;
                                }
                                let url = this.yt_import_url_buf.clone();
                                this.submit_yt_playlist_import(url, cx);
                            }))
                            .child(if busy {
                                "Импортирую…"
                            } else {
                                "Импортировать"
                            }),
                    ),
            );

        div()
            .id("yt_imp_backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .bg(rgba(0x000000aa))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_yt_playlist_import(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_yt_playlist_import(cx);
                }),
            )
            .child(
                div()
                    .w(self.spx(460.))
                    .max_w(px((self.viewport_w - 32.0).max(280.0)))
                    .child(self.wrap_glass_overlay("lg_yt_imp_glass", 18.0, yt_imp_card)),
            )
    }
}
