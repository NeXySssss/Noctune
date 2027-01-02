//! PortalList-backed carousels, track lists, queue, lyrics, and choice sheets.

#[path = "classic/lists.rs"]
pub(crate) mod classic;

use crate::runtime;
use crate::state::{
    render_snapshot, CardEntry, ChoiceValue, EntryAction, ListEntry, MobileState, QueueChoice,
};
use crate::theme::{srgb, srgba, ThemePalette};
use makepad_widgets::*;
use noctune_api::AudioQuality;
use noctune_cache::palette::{ACCENT_PRESETS, BG_PRESETS};
use noctune_cache::MusicProviderMode;
use std::path::PathBuf;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.NewReleasesCarouselBase = #(NewReleasesCarousel::register_widget(vm))
    mod.widgets.NewReleasesCarousel = set_type_default() do mod.widgets.NewReleasesCarouselBase{
        width: Fill height: 198
        list := PortalList{
            width: Fill height: 198
            flow: Right
            spacing: 0
            padding: Inset{left: 24 right: 24}
            Card := mod.widgets.ShelfCard{}
        }
    }

    mod.widgets.ChartTracksCarouselBase = #(ChartTracksCarousel::register_widget(vm))
    mod.widgets.ChartTracksCarousel = set_type_default() do mod.widgets.ChartTracksCarouselBase{
        width: Fill height: 198
        list := PortalList{
            width: Fill height: 198
            flow: Right
            spacing: 0
            padding: Inset{left: 24 right: 24}
            Card := mod.widgets.ShelfCard{}
        }
    }

    mod.widgets.ArtistReleasesCarouselBase = #(ArtistReleasesCarousel::register_widget(vm))
    mod.widgets.ArtistReleasesCarousel = set_type_default() do mod.widgets.ArtistReleasesCarouselBase{
        width: Fill height: 198
        list := PortalList{
            width: Fill height: 198
            flow: Right
            spacing: 0
            padding: Inset{left: 24 right: 24}
            Card := mod.widgets.ShelfCard{}
        }
    }

    mod.widgets.EditorialCarouselBase = #(EditorialCarousel::register_widget(vm))
    mod.widgets.EditorialCarousel = set_type_default() do mod.widgets.EditorialCarouselBase{
        width: Fill height: 198
        list := PortalList{
            width: Fill height: 198
            flow: Right
            spacing: 0
            padding: Inset{left: 24 right: 24}
            Card := mod.widgets.ShelfCard{}
        }
    }

    mod.widgets.PlaylistsCarouselBase = #(PlaylistsCarousel::register_widget(vm))
    mod.widgets.PlaylistsCarousel = set_type_default() do mod.widgets.PlaylistsCarouselBase{
        width: Fill height: 198
        list := PortalList{
            width: Fill height: 198
            flow: Right
            spacing: 0
            padding: Inset{left: 24 right: 24}
            Card := mod.widgets.ShelfCard{}
        }
    }

    mod.widgets.SearchListBase = #(SearchList::register_widget(vm))
    mod.widgets.SearchList = set_type_default() do mod.widgets.SearchListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 0
            scroll_bar: ScrollBar{}
            Item := mod.widgets.FlatTrackRow{}
            ActiveItem := mod.widgets.ActiveTrackRow{}
            Empty := mod.widgets.EmptyRow{}
            BottomSpacer := View{ width: Fill height: 0 }
        }
    }

    mod.widgets.LibraryListBase = #(LibraryList::register_widget(vm))
    mod.widgets.LibraryList = set_type_default() do mod.widgets.LibraryListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 0
            scroll_bar: ScrollBar{}
            Item := mod.widgets.FlatTrackRow{}
            ActiveItem := mod.widgets.ActiveTrackRow{}
            Empty := mod.widgets.EmptyRow{}
            BottomSpacer := View{ width: Fill height: 0 }
        }
    }

    mod.widgets.QueueListBase = #(QueueList::register_widget(vm))
    mod.widgets.QueueList = set_type_default() do mod.widgets.QueueListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 0
            scroll_bar: ScrollBar{}
            Item := mod.widgets.FlatTrackRow{}
            ActiveItem := mod.widgets.ActiveTrackRow{}
            Empty := mod.widgets.EmptyRow{}
            BottomSpacer := View{ width: Fill height: 0 }
        }
    }

    mod.widgets.LyricsListBase = #(LyricsList::register_widget(vm))
    mod.widgets.LyricsList = set_type_default() do mod.widgets.LyricsListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 2
            padding: Inset{ top: 12 }
            scroll_bar: ScrollBar{ show_handle: false }
            Line := mod.widgets.LyricsRow{}
            ActiveLine := mod.widgets.LyricsRow{
                draw_bg.active: 1.0
                line.draw_text.text_style: theme.font_bold{font_size: 18.0}
            }
            Empty := mod.widgets.EmptyRow{}
            BottomSpacer := View{ width: Fill height: 0 }
        }
    }

    mod.widgets.ChoiceListBase = #(ChoiceList::register_widget(vm))
    mod.widgets.ChoiceList = set_type_default() do mod.widgets.ChoiceListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill spacing: 6
            scroll_bar: ScrollBar{}
            Shade := View{
                width: Fill height: 54 flow: Overlay
                select := mod.widgets.ChoiceButton{
                    content.padding: Inset{left: 60 right: 16}
                }
                View{
                    width: Fill height: Fill align: Align{y: 0.5} padding: Inset{left: 12}
                    sample := RoundedView{
                        width: 36 height: 30
                        padding: Inset{left: 4 right: 4 top: 4 bottom: 4}
                        flow: Down spacing: 3 align: Align{y: 0.5}
                        draw_bg.color: #x08080a draw_bg.border_radius: 5.0
                        draw_bg.border_size: 1.0 draw_bg.border_color: #xffffff30
                        sample_accent := RoundedView{
                            width: Fill height: 4
                            draw_bg.color: #xff6b2c draw_bg.border_radius: 1.0
                        }
                        sample_card := RoundedView{
                            width: Fill height: 11
                            draw_bg.color: #x111114 draw_bg.border_radius: 2.0
                        }
                    }
                }
            }
            Interface := mod.widgets.InterfaceOption{}
            Option := mod.widgets.ChoiceButton{}
            Current := mod.widgets.ChoiceButton{
                draw_bg.color: #x18181c
                draw_bg.border_color: #xff6b2c
                content.label.draw_text.color: #xf3efe8
                content.check_icon.visible: true
            }
            Destructive := mod.widgets.ChoiceButton{
                draw_bg.color: #x291619
                draw_bg.border_color: #x291619
                content.label.draw_text.color: #xf06a6a
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlatRowProjection {
    pub subtitle: String,
    pub meta: String,
    pub show_meta: bool,
    pub show_like: bool,
    pub show_more: bool,
    pub show_source_switch: bool,
    pub source_badge: Option<String>,
    pub motif: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceTemplateKind {
    Shade,
    InterfacePreview,
    Option,
    Current,
    Destructive,
}

pub fn project_flat_row(entry: &ListEntry, row_width: f64) -> FlatRowProjection {
    project_flat_row_for_mode(entry, row_width, MusicProviderMode::Hybrid)
}

pub fn project_flat_row_for_mode(
    entry: &ListEntry,
    row_width: f64,
    mode: MusicProviderMode,
) -> FlatRowProjection {
    let base_subtitle = if entry.is_ai {
        format!("AI · {}", entry.subtitle)
    } else {
        entry.subtitle.clone()
    };
    // On phone portrait widths (< 520dp), never clutter track artist lines with duration
    // (matches Yandex Music / Spotify and keeps full track/artist names legible).
    // Non-track rows (folders, albums, playlists) always keep their right-side meta badge.
    let is_track = matches!(
        entry.action,
        EntryAction::PlayTrackInList { .. } | EntryAction::JumpQueue { .. }
    );
    let show_meta = !entry.meta.is_empty()
        && (!is_track || row_width == 0.0 || row_width >= 520.0);
    let subtitle = base_subtitle;
    let show_like = entry.can_like && !matches!(entry.action, EntryAction::JumpQueue { .. });
    let show_more = entry.can_like
        || entry.yt_versions_track.is_some()
        || matches!(
            entry.action,
            EntryAction::FiledPlaylist { .. }
                | EntryAction::PlayTrackInList { .. }
                | EntryAction::JumpQueue { .. }
        );
    let show_source_switch = entry.alt_switch_action.is_some();
    let source_badge = if show_source_switch {
        None
    } else if let Some(ref b) = entry.source_badge {
        let trimmed = b.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    } else if matches!(
        entry.action,
        EntryAction::FiledPlaylist { owner_uid: 0, .. }
            | EntryAction::OpenPlaylist { owner_uid: 0, .. }
    ) {
        Some(match mode {
            MusicProviderMode::YoutubeOnly => "YT".to_owned(),
            MusicProviderMode::Hybrid => "ГИБРИД".to_owned(),
            MusicProviderMode::YandexOnly => "ЛОКАЛЬНЫЙ".to_owned(),
        })
    } else if matches!(
        &entry.action,
        EntryAction::Album(id) | EntryAction::Artist(id) if id.starts_with("yt:")
    ) || matches!(
        &entry.action,
        EntryAction::PlayTrackInList { tracks, index }
            if tracks.get(*index).is_some_and(|t| t.is_youtube())
    ) {
        Some("YT".to_owned())
    } else {
        None
    };
    let motif = (entry
        .title
        .bytes()
        .fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(u32::from(b)))
        % 3) as usize;
    FlatRowProjection {
        subtitle,
        meta: entry.meta.clone(),
        show_meta,
        show_like,
        show_more,
        show_source_switch,
        source_badge,
        motif,
    }
}

fn contains_ascii_ignore_case(haystack: &str, needle: &str) -> bool {
    let needle = needle.as_bytes();
    if needle.is_empty() {
        return true;
    }
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

fn set_view_bg_var(cx: &Cx, view: &mut View, id: LiveId, val: &[f32]) {
    let vars = &mut view.draw_bg.draw_vars;
    if !vars.set_dyn_instance(cx, id, val) {
        vars.set_uniform(cx, id, val);
    }
}

fn tint_fast(cx: &Cx, widget: &WidgetRef, color: Vec4f) {
    if let Some(mut v) = widget.as_view().borrow_mut() {
        set_view_bg_var(cx, &mut v, live_id!(color), &[color.x, color.y, color.z, color.w]);
    }
}

fn tint_with_border_fast(cx: &Cx, widget: &WidgetRef, color: Vec4f, border_color: Vec4f) {
    if let Some(mut v) = widget.as_view().borrow_mut() {
        set_view_bg_var(cx, &mut v, live_id!(color), &[color.x, color.y, color.z, color.w]);
        set_view_bg_var(
            cx,
            &mut v,
            live_id!(border_color),
            &[border_color.x, border_color.y, border_color.z, border_color.w],
        );
    }
}

pub(crate) fn resolve_flat_row_badge<'a>(
    entry: &'a ListEntry,
    proj: &'a FlatRowProjection,
    active: bool,
    current_origin: noctune_core::PlaybackOrigin,
    lossless_setting: bool,
    current_badge_flac: bool,
) -> Option<(&'a str, bool)> {
    let entry_is_yt = entry
        .yt_versions_track
        .as_ref()
        .is_some_and(|t| t.is_youtube())
        || matches!(
            &entry.action,
            EntryAction::PlayTrackInList { tracks, index }
                if tracks.get(*index).is_some_and(|t| t.is_youtube())
        );
    if proj.show_source_switch {
        None
    } else if active && current_origin.is_youtube() {
        Some((current_origin.badge(), false))
    } else if let Some(ref badge) = proj.source_badge {
        let is_mint = badge.eq_ignore_ascii_case("FLAC")
            || badge.eq_ignore_ascii_case("YM FLAC")
            || badge.eq_ignore_ascii_case("LOCAL");
        Some((badge.as_str(), is_mint))
    } else if entry_is_yt {
        Some(("YT", false))
    } else if active && current_badge_flac {
        Some(("FLAC", true))
    } else if active {
        None
    } else if contains_ascii_ignore_case(&entry.meta, "FLAC")
        || (lossless_setting
            && entry.can_like
            && matches!(
                entry.action,
                EntryAction::PlayTrackInList { .. } | EntryAction::JumpQueue { .. }
            ))
    {
        Some(("FLAC", true))
    } else {
        None
    }
}

pub fn is_entry_active(
    entry: &ListEntry,
    queue_index: usize,
    current_track_id: Option<&str>,
) -> bool {
    match &entry.action {
        EntryAction::JumpQueue { index, .. } => *index == queue_index,
        EntryAction::PlayTrackInList { tracks, index } => tracks
            .get(*index)
            .is_some_and(|t| current_track_id.is_some_and(|id| id == t.id)),
        _ => false,
    }
}

pub fn search_empty_message(in_progress: bool, failed: bool, has_response: bool) -> &'static str {
    if in_progress {
        "Ищем…"
    } else if failed {
        "Не удалось найти музыку. Повторите поиск с клавиатуры"
    } else if has_response {
        "В этой категории ничего не найдено"
    } else {
        "Начните вводить название или имя артиста"
    }
}

pub fn queue_empty_message(show_played: bool, has_current: bool) -> &'static str {
    if show_played {
        "Пока нет сыгранных треков"
    } else if has_current {
        "Следующих треков нет"
    } else {
        "Очередь пуста. Включите трек или добавьте его через меню ⋯."
    }
}

pub fn lyrics_empty_message(loading: bool, failed: bool) -> &'static str {
    if loading {
        "Загружаем текст…"
    } else if failed {
        "Не удалось загрузить текст"
    } else {
        "Текст для этого трека не найден"
    }
}

pub fn lyrics_line_brightness(
    synced: bool,
    is_active: bool,
    is_previous: bool,
    blend: f32,
) -> f32 {
    let weight = if !synced {
        0.86
    } else if is_active {
        blend.clamp(0.0, 1.0)
    } else if is_previous {
        1.0 - blend.clamp(0.0, 1.0)
    } else {
        0.0
    };
    0.46 + weight * 0.54
}

pub fn choice_template_kind(value: &ChoiceValue, current: bool) -> ChoiceTemplateKind {
    match (value, current) {
        (ChoiceValue::Accent(_) | ChoiceValue::Background(_), _) => ChoiceTemplateKind::Shade,
        (ChoiceValue::Interface(_), _) => ChoiceTemplateKind::InterfacePreview,
        (
            ChoiceValue::Logout
            | ChoiceValue::ResetEq
            | ChoiceValue::ResetColors
            | ChoiceValue::ClearCovers
            | ChoiceValue::UncensorClearManifests
            | ChoiceValue::UncensorClearAllOverrides
            | ChoiceValue::UncensorRevertTrack { .. }
            | ChoiceValue::Queue(QueueChoice::Clear { .. } | QueueChoice::ReviewClear),
            _,
        ) => ChoiceTemplateKind::Destructive,
        (_, true) => ChoiceTemplateKind::Current,
        _ => ChoiceTemplateKind::Option,
    }
}

/// Immediately resolve already-cached covers without waiting queues, and kick off
/// non-blocking network fetches directly when uncached on disk.
pub fn visible_cover(url: &str) -> Option<PathBuf> {
    let now = std::time::Instant::now();
    {
        let hit = {
            let snap = render_snapshot().read();
            snap.cover_paths.get(url).map(|p| {
                let needs_touch = !snap.recent_cover_paths.iter().any(|existing| existing == p);
                (p.clone(), needs_touch)
            })
        };
        if let Some((path, needs_touch)) = hit {
            if needs_touch {
                render_snapshot().write().record_recent_cover_path(path.clone());
            }
            return Some(path);
        }
    }
    if let Some(core) = runtime::get_core() {
        // O(1) in-memory disk cache index hit — zero blocking I/O and zero frame delay.
        if let Some(path) = core.cached_cover_path(url) {
            let mut snap = render_snapshot().write();
            snap.cover_requests.remove(url);
            let evicted = snap.insert_cover_path(url.to_owned(), path.clone());
            if !evicted.is_empty() {
                snap.evicted_cover_paths.extend(evicted);
            }
            snap.record_recent_cover_path(path.clone());
            return Some(path);
        }
    }
    {
        let mut snap = render_snapshot().write();
        if let Some(path) = snap.cover_paths.get(url).cloned() {
            if !snap.recent_cover_paths.iter().any(|existing| existing == &path) {
                snap.record_recent_cover_path(path.clone());
            }
            return Some(path);
        }
        if !snap.allow_cover_request(url, now) {
            return None;
        }
    }
    if let Some(core) = runtime::get_core() {
        core.request_cover(url.to_owned());
    }
    None
}

fn draw_shelf(
    view: &mut View,
    cx: &mut Cx2d,
    scope: &mut Scope,
    walk: Walk,
    cards: &[CardEntry],
) -> DrawStep {
    if !view.visible {
        return DrawStep::done();
    }
    // Shelves have a fixed-height walk. Preserve their extent even while
    // skipping the portal, text layout and cover requests outside the viewport.
    if super::outside_viewport(cx, walk) {
        cx.walk_turtle(walk);
        return DrawStep::done();
    }
    while let Some(step) = view.draw_walk(cx, scope, walk).step() {
        if let Some(mut list) = step.as_portal_list().borrow_mut() {
            list.set_item_range(cx, 0, cards.len());
            while let Some(item_id) = list.next_visible_item(cx) {
                let Some(card) = cards.get(item_id) else {
                    continue;
                };
                let item = list.item(cx, item_id, id!(Card));
                item.label(cx, ids!(title)).set_text(cx, &card.title);
                let subtitle = match &card.action {
                    EntryAction::OpenPlaylist { owner_uid: 0, .. }
                        if !card.subtitle.contains("YT")
                            && !card.subtitle.contains("YouTube")
                            && !card.subtitle.contains("Гибрид") =>
                    {
                        format!("YT · {}", card.subtitle)
                    }
                    EntryAction::Album(id) if id.starts_with("yt:") && !card.subtitle.contains("YT") => {
                        if card.subtitle.is_empty() {
                            "YT".to_owned()
                        } else {
                            format!("YT · {}", card.subtitle)
                        }
                    }
                    _ => card.subtitle.clone(),
                };
                item.label(cx, ids!(subtitle)).set_text(cx, &subtitle);
                let cover = card.cover_url.as_deref().and_then(visible_cover);
                item.view(cx, ids!(art_wrap.placeholder))
                    .set_visible(cx, cover.is_none());
                item.widget(cx, ids!(art_wrap.art))
                    .set_visible(cx, cover.is_some());
                if let Some(ref p) = cover {
                    let _ = item
                        .image(cx, ids!(art_wrap.art))
                        .load_image_file_in_background(cx, p);
                } else {
                    item.image(cx, ids!(art_wrap.art)).set_texture(cx, None);
                }
                item.draw_all_unscoped(cx);
            }
        }
    }
    DrawStep::done()
}

/// Resolve `(bg, border, fg)` for a `ChoiceList` row.
///
/// In `LiquidGlass`, rows use translucent frosted tonal fills so the sheet's blurred backdrop
/// glows cleanly through instead of solid opaque blocks; `Monolith` and `Classic` preserve
/// their existing opaque tonal cards verbatim.
#[must_use]
pub fn choice_row_colors(
    palette: &ThemePalette,
    kind: ChoiceTemplateKind,
    current: bool,
) -> (Vec4f, Vec4f, Vec4f) {
    if palette.is_liquid_glass {
        let glass = palette.glass_palette();
        return match kind {
            ChoiceTemplateKind::Destructive => (
                srgba(0xf27474, 0.18),
                srgba(0xf27474, 0.34),
                palette.danger_fg,
            ),
            ChoiceTemplateKind::Current => (
                srgba(palette.accent_hex, 0.22),
                palette.accent_primary,
                palette.text_primary,
            ),
            ChoiceTemplateKind::Option
            | ChoiceTemplateKind::Shade
            | ChoiceTemplateKind::InterfacePreview => {
                if current {
                    (
                        srgba(palette.accent_hex, 0.22),
                        palette.accent_primary,
                        palette.text_primary,
                    )
                } else {
                    (
                        glass.glass_inner_card_bg,
                        glass.glass_inner_card_border,
                        palette.text_primary,
                    )
                }
            }
        };
    }
    match kind {
        ChoiceTemplateKind::Current => (palette.bg_hover, palette.accent_primary, palette.ivory),
        ChoiceTemplateKind::Destructive => (palette.danger_bg, palette.danger_bg, palette.danger_fg),
        ChoiceTemplateKind::Option
        | ChoiceTemplateKind::Shade
        | ChoiceTemplateKind::InterfacePreview => (
            palette.bg_hover,
            if current {
                palette.accent_primary
            } else {
                palette.border_subtle
            },
            palette.ivory,
        ),
    }
}

fn sanitize_spacer_dp(height_dp: f64) -> f64 {
    if height_dp.is_finite() && height_dp > 0.5 {
        height_dp
    } else {
        0.0
    }
}

fn draw_bottom_spacer(list: &mut PortalList, cx: &mut Cx2d, item_id: usize, height_dp: f64) {
    let item = list.item(cx, item_id, id!(BottomSpacer));
    if let Some(mut v) = item.as_view().borrow_mut() {
        v.walk.height = Size::Fixed(height_dp);
    }
    item.draw_all_unscoped(cx);
}

/// Set the non-interactive scroll-under bottom clearance (in dp) appended to a `PortalList`
/// widget (`SearchList`, `LibraryList`, `QueueList`, or `LyricsList`).
///
/// When `height_dp > 0.5` (used by `LiquidGlass` so content scrolls visibly behind the floating
/// glass dock / player rail), the list appends a transparent `BottomSpacer` at the tail so the
/// last item scrolls cleanly above the floating chrome without shifting any item indices.
pub fn set_list_bottom_spacer(ui: &WidgetRef, cx: &mut Cx, id: &[LiveId], height_dp: f64) {
    let w = ui.widget(cx, id);
    if let Some(mut inner) = w.borrow_mut::<SearchList>() {
        inner.set_bottom_spacer_dp(cx, height_dp);
    } else if let Some(mut inner) = w.borrow_mut::<LibraryList>() {
        inner.set_bottom_spacer_dp(cx, height_dp);
    } else if let Some(mut inner) = w.borrow_mut::<QueueList>() {
        inner.set_bottom_spacer_dp(cx, height_dp);
    } else if let Some(mut inner) = w.borrow_mut::<LyricsList>() {
        inner.set_bottom_spacer_dp(cx, height_dp);
    }
}

/// Read the active bottom spacer height (in dp) on a `SearchList` / `LibraryList` / `QueueList`
/// / `LyricsList` widget (`0.0` when disabled or not one of those list widgets).
#[must_use]
pub fn list_bottom_spacer(ui: &WidgetRef, cx: &Cx, id: &[LiveId]) -> f64 {
    let w = ui.widget(cx, id);
    if let Some(inner) = w.borrow::<SearchList>() {
        inner.bottom_spacer_dp()
    } else if let Some(inner) = w.borrow::<LibraryList>() {
        inner.bottom_spacer_dp()
    } else if let Some(inner) = w.borrow::<QueueList>() {
        inner.bottom_spacer_dp()
    } else if let Some(inner) = w.borrow::<LyricsList>() {
        inner.bottom_spacer_dp()
    } else {
        0.0
    }
}

struct FlatListParams<'a> {
    entries: &'a [ListEntry],
    empty_msg: &'a str,
    queue_index: usize,
    current_track_id: Option<&'a str>,
    numbered: bool,
    hide_like: bool,
    bottom_spacer_dp: f64,
}

fn draw_flat_list(
    view: &mut View,
    cx: &mut Cx2d,
    scope: &mut Scope,
    walk: Walk,
    params: FlatListParams<'_>,
) -> DrawStep {
    let FlatListParams {
        entries,
        empty_msg,
        queue_index,
        current_track_id,
        numbered,
        hide_like,
        bottom_spacer_dp,
    } = params;
    let spacer_dp = sanitize_spacer_dp(bottom_spacer_dp);
    let has_spacer = spacer_dp > 0.0;
    let (palette, current_origin, snap_mode) = {
        let snap = render_snapshot().read();
        (snap.palette, snap.current_playback_origin, snap.provider_mode)
    };
    let (lossless_setting, current_badge_flac, provider_mode) = runtime::get_core()
        .map(|core| {
            let st = core.state.read();
            let mode = st.settings.effective_provider_mode();
            let yt_only = mode.is_youtube_only();
            (
                !yt_only && st.settings.quality == AudioQuality::Lossless,
                !yt_only && contains_ascii_ignore_case(&st.quality_badge, "FLAC"),
                mode,
            )
        })
        .unwrap_or((false, false, snap_mode));

    while let Some(step) = view.draw_walk(cx, scope, walk).step() {
        if let Some(mut list) = step.as_portal_list().borrow_mut() {
            if entries.is_empty() {
                list.set_item_range(cx, 0, 1 + usize::from(has_spacer));
                while let Some(item_id) = list.next_visible_item(cx) {
                    if item_id == 0 {
                        let item = list.item(cx, item_id, id!(Empty));
                        item.label(cx, ids!(empty_label)).set_text(cx, empty_msg);
                        item.draw_all_unscoped(cx);
                    } else if has_spacer && item_id == 1 {
                        draw_bottom_spacer(&mut list, cx, item_id, spacer_dp);
                    }
                }
            } else {
                list.set_item_range(cx, 0, entries.len() + usize::from(has_spacer));
                while let Some(item_id) = list.next_visible_item(cx) {
                    if has_spacer && item_id == entries.len() {
                        draw_bottom_spacer(&mut list, cx, item_id, spacer_dp);
                        continue;
                    }
                    let Some(entry) = entries.get(item_id) else {
                        continue;
                    };
                    let active = is_entry_active(entry, queue_index, current_track_id);
                    let tmpl = if active {
                        id!(ActiveItem)
                    } else {
                        id!(Item)
                    };
                    let row_width = cx.turtle().rect().size.x;
                    let proj = project_flat_row_for_mode(entry, row_width, provider_mode);
                    let item = list.item(cx, item_id, tmpl);

                    let lead = item.view(cx, ids!(lead_bar));
                    lead.set_visible(cx, active);
                    if active {
                        let lead_w = item.widget(cx, ids!(lead_bar));
                        tint_fast(cx, &lead_w, palette.accent_primary);
                    }
                    let show_num = numbered
                        && (entry.can_like
                            || !matches!(
                                entry.action,
                                EntryAction::Folder(_)
                                    | EntryAction::LoadMoreArtistAlbums { .. }
                                    | EntryAction::LoadMoreSearch { .. }
                            ));
                    let row_num = item.label(cx, ids!(row_num));
                    row_num.set_visible(cx, show_num);
                    if show_num {
                        row_num.set_text(cx, &format!("{:02}", item_id + 1));
                        row_num.set_text_color(
                            cx,
                            if active {
                                palette.accent_primary
                            } else {
                                palette.text_muted
                            },
                        );
                    }

                    item.label(cx, ids!(info.title)).set_text(cx, &entry.title);
                    item.label(cx, ids!(info.subtitle))
                        .set_text(cx, &proj.subtitle);
                    let meta = item.label(cx, ids!(main.row_content.meta));
                    meta.set_visible(cx, proj.show_meta);
                    meta.set_text(cx, &proj.meta);

                    let switch_btn = item.view(cx, ids!(btn_row_source_switch));
                    switch_btn.set_visible(cx, proj.show_source_switch);
                    if proj.show_source_switch {
                        let switch_txt = entry.source_badge.as_deref().unwrap_or("YM ⇄ YT");
                        let is_yt_selected = switch_txt.starts_with("YT");
                        let pill = switch_btn.widget(cx, ids!(pill));
                        tint_with_border_fast(
                            cx,
                            &pill,
                            if is_yt_selected {
                                palette.accent_surface
                            } else {
                                palette.bg_hover
                            },
                            if is_yt_selected {
                                palette.accent_primary
                            } else {
                                palette.mint
                            },
                        );
                        let lbl = switch_btn.label(cx, ids!(pill.lbl));
                        lbl.set_text(cx, switch_txt);
                        lbl.set_text_color(
                            cx,
                            if is_yt_selected {
                                palette.accent_primary
                            } else {
                                palette.mint
                            },
                        );
                    }

                    let badge_display = resolve_flat_row_badge(
                        entry,
                        &proj,
                        active,
                        current_origin,
                        lossless_setting,
                        current_badge_flac,
                    );
                    let flac_badge = item.label(cx, ids!(main.row_content.flac_badge));
                    if let Some((badge_txt, is_mint)) = badge_display {
                        flac_badge.set_visible(cx, true);
                        flac_badge.set_text(cx, badge_txt);
                        flac_badge.set_text_color(
                            cx,
                            if is_mint {
                                palette.mint
                            } else {
                                palette.accent_primary
                            },
                        );
                    } else {
                        flac_badge.set_visible(cx, false);
                    }

                    item.view(cx, ids!(row_divider_wrap))
                        .set_visible(cx, item_id + 1 < entries.len());

                    item.view(cx, ids!(more_hit)).set_visible(cx, proj.show_more);
                    item.view(cx, ids!(like_hit))
                        .set_visible(cx, proj.show_like && !hide_like);
                    item.view(cx, ids!(like_hit.heart_off))
                        .set_visible(cx, !entry.is_liked);
                    item.view(cx, ids!(like_hit.heart_on))
                        .set_visible(cx, entry.is_liked);

                    let cover = entry.cover_url.as_deref().and_then(visible_cover);
                    for (n, id) in [
                        ids!(cover_wrap.disc),
                        ids!(cover_wrap.horizon),
                        ids!(cover_wrap.pulse),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        item.view(cx, id)
                            .set_visible(cx, cover.is_none() && n == proj.motif);
                    }
                    item.widget(cx, ids!(cover_wrap.cover))
                        .set_visible(cx, cover.is_some());
                    if let Some(ref p) = cover {
                        let _ = item
                            .image(cx, ids!(cover_wrap.cover))
                            .load_image_file_in_background(cx, p);
                    } else {
                        item.image(cx, ids!(cover_wrap.cover)).set_texture(cx, None);
                    }
                    item.draw_all_unscoped(cx);
                }
            }
        }
    }
    DrawStep::done()
}

#[derive(Script, ScriptHook, Widget)]
pub struct NewReleasesCarousel {
    #[deref]
    view: View,
}

impl Widget for NewReleasesCarousel {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let cards = render_snapshot().read().new_release_cards.clone();
        draw_shelf(&mut self.view, cx, scope, walk, &cards)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct ChartTracksCarousel {
    #[deref]
    view: View,
}

impl Widget for ChartTracksCarousel {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let cards = render_snapshot().read().chart_track_cards.clone();
        draw_shelf(&mut self.view, cx, scope, walk, &cards)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct ArtistReleasesCarousel {
    #[deref]
    view: View,
}

impl Widget for ArtistReleasesCarousel {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let cards = render_snapshot().read().artist_release_cards.clone();
        draw_shelf(&mut self.view, cx, scope, walk, &cards)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct EditorialCarousel {
    #[deref]
    view: View,
}

impl Widget for EditorialCarousel {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let cards = render_snapshot().read().editorial_cards.clone();
        draw_shelf(&mut self.view, cx, scope, walk, &cards)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct PlaylistsCarousel {
    #[deref]
    view: View,
}

impl Widget for PlaylistsCarousel {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let cards = render_snapshot().read().playlist_cards.clone();
        draw_shelf(&mut self.view, cx, scope, walk, &cards)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct SearchList {
    #[live]
    classic: bool,
    #[live(0.0)]
    pub bottom_spacer_dp: f64,
    #[deref]
    view: View,
}

impl SearchList {
    pub fn set_bottom_spacer_dp(&mut self, cx: &mut Cx, height_dp: f64) {
        let next = if self.classic {
            0.0
        } else {
            sanitize_spacer_dp(height_dp)
        };
        if (self.bottom_spacer_dp - next).abs() > 0.5 {
            self.bottom_spacer_dp = next;
            self.view.redraw(cx);
        }
    }

    #[must_use]
    pub fn bottom_spacer_dp(&self) -> f64 {
        if self.classic {
            0.0
        } else {
            sanitize_spacer_dp(self.bottom_spacer_dp)
        }
    }
}

impl Widget for SearchList {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let (entries, message, queue_index, current_track_id) = {
            let snap = render_snapshot().read();
            let message = search_empty_message(
                snap.search_in_progress,
                snap.search_failed,
                snap.search_has_response,
            );
            (
                snap.search_entries.clone(),
                message,
                snap.queue_index,
                snap.current_track_id.clone(),
            )
        };
        draw_flat_list(
            &mut self.view,
            cx,
            scope,
            walk,
            FlatListParams {
                entries: &entries,
                empty_msg: message,
                queue_index,
                current_track_id: current_track_id.as_deref(),
                numbered: false,
                hide_like: false,
                bottom_spacer_dp: if self.classic { 0.0 } else { self.bottom_spacer_dp },
            },
        )
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct LibraryList {
    #[live]
    classic: bool,
    #[live(0.0)]
    pub bottom_spacer_dp: f64,
    #[deref]
    view: View,
}

impl LibraryList {
    pub fn set_bottom_spacer_dp(&mut self, cx: &mut Cx, height_dp: f64) {
        let next = if self.classic {
            0.0
        } else {
            sanitize_spacer_dp(height_dp)
        };
        if (self.bottom_spacer_dp - next).abs() > 0.5 {
            self.bottom_spacer_dp = next;
            self.view.redraw(cx);
        }
    }

    #[must_use]
    pub fn bottom_spacer_dp(&self) -> f64 {
        if self.classic {
            0.0
        } else {
            sanitize_spacer_dp(self.bottom_spacer_dp)
        }
    }
}

impl Widget for LibraryList {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let (entries, message, queue_index, current_track_id, numbered, hide_like) = {
            let snap = render_snapshot().read();
            (
                snap.library_entries.clone(),
                snap.library_empty_message,
                snap.queue_index,
                snap.current_track_id.clone(),
                snap.library_numbered,
                snap.library_hide_like,
            )
        };
        draw_flat_list(
            &mut self.view,
            cx,
            scope,
            walk,
            FlatListParams {
                entries: &entries,
                empty_msg: message,
                queue_index,
                current_track_id: current_track_id.as_deref(),
                numbered,
                hide_like,
                bottom_spacer_dp: if self.classic { 0.0 } else { self.bottom_spacer_dp },
            },
        )
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct QueueList {
    #[live]
    classic: bool,
    #[live(0.0)]
    pub bottom_spacer_dp: f64,
    #[deref]
    view: View,
}

impl QueueList {
    pub fn set_bottom_spacer_dp(&mut self, cx: &mut Cx, height_dp: f64) {
        let next = if self.classic {
            0.0
        } else {
            sanitize_spacer_dp(height_dp)
        };
        if (self.bottom_spacer_dp - next).abs() > 0.5 {
            self.bottom_spacer_dp = next;
            self.view.redraw(cx);
        }
    }

    #[must_use]
    pub fn bottom_spacer_dp(&self) -> f64 {
        if self.classic {
            0.0
        } else {
            sanitize_spacer_dp(self.bottom_spacer_dp)
        }
    }
}

impl Widget for QueueList {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let (entries, visible, message, queue_index, current_track_id) = {
            let snap = render_snapshot().read();
            let visible = MobileState::visible_queue_range(
                snap.queue_entries.len(),
                snap.queue_index,
                snap.queue_has_current,
                snap.queue_show_played,
            );
            let message = queue_empty_message(snap.queue_show_played, snap.queue_has_current);
            (
                snap.queue_entries.clone(),
                visible,
                message,
                snap.queue_index,
                snap.current_track_id.clone(),
            )
        };
        draw_flat_list(
            &mut self.view,
            cx,
            scope,
            walk,
            FlatListParams {
                entries: &entries[visible],
                empty_msg: message,
                queue_index,
                current_track_id: current_track_id.as_deref(),
                numbered: true,
                hide_like: false,
                bottom_spacer_dp: if self.classic { 0.0 } else { self.bottom_spacer_dp },
            },
        )
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct LyricsList {
    #[live]
    classic: bool,
    #[live(0.0)]
    pub bottom_spacer_dp: f64,
    #[deref]
    view: View,
}

impl LyricsList {
    pub fn set_bottom_spacer_dp(&mut self, cx: &mut Cx, height_dp: f64) {
        let next = sanitize_spacer_dp(height_dp);
        if (self.bottom_spacer_dp - next).abs() > 0.5 {
            self.bottom_spacer_dp = next;
            self.view.redraw(cx);
        }
    }

    #[must_use]
    pub fn bottom_spacer_dp(&self) -> f64 {
        sanitize_spacer_dp(self.bottom_spacer_dp)
    }
}

impl Widget for LyricsList {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        // Clone Arc<TrackLyrics> & flags and drop the RwLock read guard before any draw calls.
        let (palette, lyrics, active_line, active_word, previous_line, blend, loading, failed) = {
            let snap = render_snapshot().read();
            (
                snap.palette,
                snap.lyrics.clone(),
                snap.active_line,
                snap.active_word,
                snap.previous_line,
                snap.lyrics_blend,
                snap.lyrics_loading,
                snap.lyrics_failed,
            )
        };
        let lines = lyrics
            .as_ref()
            .map(|l| l.lines.as_slice())
            .unwrap_or_default();
        let synced = lyrics.as_ref().is_some_and(|l| l.synced);

        let spacer_dp = if self.classic {
            0.0
        } else {
            sanitize_spacer_dp(self.bottom_spacer_dp)
        };
        let has_spacer = spacer_dp > 0.0;

        while let Some(step) = self.view.draw_walk(cx, scope, walk).step() {
            if let Some(mut list) = step.as_portal_list().borrow_mut() {
                if lines.is_empty() {
                    list.set_item_range(cx, 0, 1 + usize::from(has_spacer));
                    while let Some(item_id) = list.next_visible_item(cx) {
                        if item_id == 0 {
                            let item = list.item(cx, item_id, id!(Empty));
                            item.label(cx, ids!(empty_label))
                                .set_text(cx, lyrics_empty_message(loading, failed));
                            item.draw_all_unscoped(cx);
                        } else if has_spacer && item_id == 1 {
                            draw_bottom_spacer(&mut list, cx, item_id, spacer_dp);
                        }
                    }
                } else {
                    list.set_item_range(cx, 0, lines.len() + usize::from(has_spacer));
                    while let Some(item_id) = list.next_visible_item(cx) {
                        if has_spacer && item_id == lines.len() {
                            draw_bottom_spacer(&mut list, cx, item_id, spacer_dp);
                            continue;
                        }
                        let Some(line) = lines.get(item_id) else {
                            continue;
                        };
                        let is_active = synced && active_line == Some(item_id);
                        let tmpl = if is_active {
                            id!(ActiveLine)
                        } else {
                            id!(Line)
                        };
                        let item = list.item(cx, item_id, tmpl);
                        if !self.classic {
                            let active_f = if is_active { 1.0f32 } else { 0.0f32 };
                            let bar_col = palette.accent_primary;
                            if let Some(mut v) = item.as_view().borrow_mut() {
                                set_view_bg_var(cx, &mut v, live_id!(active), &[active_f]);
                                set_view_bg_var(
                                    cx,
                                    &mut v,
                                    live_id!(bar_color),
                                    &[bar_col.x, bar_col.y, bar_col.z, bar_col.w],
                                );
                            }
                        }
                        let label = item.label(cx, ids!(line));
                        label.set_text(cx, &line.text);
                        let c = lyrics_line_brightness(
                            synced,
                            is_active,
                            previous_line == Some(item_id),
                            blend,
                        );
                        let factor = if self.classic || !synced || is_active {
                            c
                        } else if let Some(act) = active_line {
                            let stepped = match item_id.abs_diff(act) {
                                1 => 0.48,
                                2 => 0.36,
                                _ => 0.24,
                            };
                            if previous_line == Some(item_id) {
                                stepped.max(c * 0.65)
                            } else {
                                stepped
                            }
                        } else {
                            c * 0.65
                        };
                        let ivory = palette.ivory;
                        label.set_text_color(
                            cx,
                            vec4f(ivory.x * factor, ivory.y * factor, ivory.z * factor, 1.0),
                        );
                        if let Some((start, end)) = active_word.filter(|_| is_active) {
                            label.set_inks(cx, &[(start, end, palette.accent_primary)]);
                        } else {
                            // PortalList reuses a label for different lines.
                            label.set_inks(cx, &[]);
                        }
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

#[derive(Script, ScriptHook, Widget)]
pub struct ChoiceList {
    #[deref]
    view: View,
}

impl Widget for ChoiceList {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let (options, palette) = {
            let snap = render_snapshot().read();
            (snap.choice_entries.clone(), snap.palette)
        };
        while let Some(step) = self.view.draw_walk(cx, scope, walk).step() {
            if let Some(mut list) = step.as_portal_list().borrow_mut() {
                list.set_item_range(cx, 0, options.len());
                while let Some(index) = list.next_visible_item(cx) {
                    let Some(option) = options.get(index) else {
                        continue;
                    };
                    let kind = choice_template_kind(&option.value, option.current);
                    let template = match kind {
                        ChoiceTemplateKind::Shade => id!(Shade),
                        ChoiceTemplateKind::InterfacePreview => id!(Interface),
                        ChoiceTemplateKind::Destructive => id!(Destructive),
                        ChoiceTemplateKind::Current => id!(Current),
                        ChoiceTemplateKind::Option => id!(Option),
                    };
                    let item = list.item(cx, index, template);
                    if template == id!(Interface) {
                        let iface = match option.value {
                            ChoiceValue::Interface(v) => v,
                            _ => crate::state::MobileInterface::Monolith,
                        };
                        let is_monolith = iface == crate::state::MobileInterface::Monolith;
                        let is_classic = iface == crate::state::MobileInterface::Classic;
                        let is_lg = iface == crate::state::MobileInterface::LiquidGlass;
                        let (row_bg, row_border, row_fg) =
                            choice_row_colors(&palette, kind, option.current);
                        tint_with_border_fast(cx, &item, row_bg, row_border);
                        item.view(cx, ids!(body.preview_monolith))
                            .set_visible(cx, is_monolith);
                        item.view(cx, ids!(body.preview_classic))
                            .set_visible(cx, is_classic);
                        item.view(cx, ids!(body.preview_liquid_glass))
                            .set_visible(cx, is_lg);
                        let mono_preview = item.widget(cx, ids!(body.preview_monolith));
                        tint_with_border_fast(
                            cx,
                            &mono_preview,
                            palette.bg_outer,
                            palette.hairline_hi,
                        );
                        let mono_title = mono_preview.widget(cx, ids!(title_bar));
                        tint_fast(cx, &mono_title, palette.ivory);
                        let mono_accent = mono_preview.widget(cx, ids!(accent_bar));
                        tint_fast(cx, &mono_accent, palette.accent_primary);
                        let mono_card = mono_preview.widget(cx, ids!(card_bg));
                        tint_fast(cx, &mono_card, palette.bg_card);
                        let mono_dock = mono_preview.widget(cx, ids!(dock_bg));
                        tint_fast(cx, &mono_dock, palette.cta_bg);

                        let classic_preview = item.widget(cx, ids!(body.preview_classic));
                        tint_with_border_fast(
                            cx,
                            &classic_preview,
                            palette.bg_outer,
                            palette.border_subtle,
                        );
                        let classic_title = classic_preview.widget(cx, ids!(title_bar));
                        tint_fast(cx, &classic_title, palette.text_primary);
                        let classic_accent = classic_preview.widget(cx, ids!(accent_bar));
                        tint_fast(cx, &classic_accent, palette.accent_primary);
                        let classic_card = classic_preview.widget(cx, ids!(card_bg));
                        tint_fast(cx, &classic_card, palette.bg_card);
                        let classic_dock = classic_preview.widget(cx, ids!(dock_bg));
                        tint_fast(cx, &classic_dock, palette.bg_hover);

                        let lg_preview = item.widget(cx, ids!(body.preview_liquid_glass));
                        let lg_glass = palette.glass_palette();
                        tint_with_border_fast(
                            cx,
                            &lg_preview,
                            palette.bg_island,
                            palette.border_strong,
                        );
                        let lg_title = lg_preview.widget(cx, ids!(title_bar));
                        tint_fast(cx, &lg_title, palette.text_primary);
                        let lg_accent = lg_preview.widget(cx, ids!(accent_bar));
                        tint_fast(cx, &lg_accent, palette.accent_primary);
                        let lg_card = lg_preview.widget(cx, ids!(card_bg));
                        tint_fast(cx, &lg_card, palette.bg_hover);
                        let lg_dock = lg_preview.widget(cx, ids!(dock_bg));
                        tint_with_border_fast(
                            cx,
                            &lg_dock,
                            lg_glass.active_pill_bg,
                            lg_glass.rim_top,
                        );

                        let title = item.label(cx, ids!(body.title));
                        title.set_text(cx, &option.label);
                        title.set_text_color(cx, row_fg);
                        let badge = item.label(cx, ids!(body.badge));
                        badge.set_visible(cx, is_lg);
                        badge.set_text_color(cx, palette.accent_primary);
                        let desc = item.label(cx, ids!(body.desc));
                        desc.set_text(
                            cx,
                            match iface {
                                crate::state::MobileInterface::Monolith => {
                                    "Чистый OLED, минимум рамок и компактные строки"
                                }
                                crate::state::MobileInterface::Classic => {
                                    "Классические карточки и привычная нижняя панель"
                                }
                                crate::state::MobileInterface::LiquidGlass => {
                                    "Плавающий стеклянный док и мягкие скруглённые панели"
                                }
                            },
                        );
                        desc.set_text_color(cx, palette.text_muted);
                        item.view(cx, ids!(body.check_icon))
                            .set_visible(cx, option.current);
                    } else if template == id!(Shade) {
                        let sample = item.widget(cx, ids!(sample));
                        let sample_accent = sample.widget(cx, ids!(sample_accent));
                        let sample_card = sample.widget(cx, ids!(sample_card));
                        let has_mini_preview = sample_accent.widget_uid() != WidgetUid(0);
                        match option.value {
                            ChoiceValue::Accent(id) => {
                                if let Some(preset) = ACCENT_PRESETS.iter().find(|p| p.id == id) {
                                    let primary = srgb(preset.primary_hex);
                                    if has_mini_preview {
                                        tint_with_border_fast(
                                            cx,
                                            &sample,
                                            palette.bg_outer,
                                            primary,
                                        );
                                        tint_fast(cx, &sample_accent, srgb(preset.secondary_hex));
                                        tint_fast(cx, &sample_card, primary);
                                    } else {
                                        tint_with_border_fast(
                                            cx,
                                            &sample,
                                            primary,
                                            srgb(preset.hover_hex),
                                        );
                                    }
                                }
                            }
                            ChoiceValue::Background(id) => {
                                if let Some(preset) = BG_PRESETS.iter().find(|p| p.id == id) {
                                    let outer = srgb(preset.outer_hex);
                                    let border = if option.current {
                                        palette.accent_primary
                                    } else {
                                        srgb(preset.hover_hex)
                                    };
                                    tint_with_border_fast(cx, &sample, outer, border);
                                    if has_mini_preview {
                                        tint_fast(cx, &sample_accent, palette.accent_primary);
                                        tint_fast(cx, &sample_card, srgb(preset.card_hex));
                                    }
                                }
                            }
                            _ => {
                                tint_fast(cx, &sample, srgb(0));
                            }
                        }
                        let select = item.widget(cx, ids!(select));
                        let (row_bg, row_border, row_fg) =
                            choice_row_colors(&palette, kind, option.current);
                        tint_with_border_fast(cx, &select, row_bg, row_border);
                        select
                            .view(cx, ids!(content.check_icon))
                            .set_visible(cx, option.current);
                        let label = item.label(cx, ids!(select.content.label));
                        label.set_text_color(cx, row_fg);
                        label.set_text(cx, &option.label);
                    } else {
                        let (bg, border, fg) = choice_row_colors(&palette, kind, option.current);
                        tint_with_border_fast(cx, &item, bg, border);
                        item.view(cx, ids!(content.check_icon))
                            .set_visible(cx, option.current && kind != ChoiceTemplateKind::Destructive);
                        let label = item.label(cx, ids!(content.label));
                        label.set_text_color(cx, fg);
                        label.set_text(cx, &option.label);
                    }
                    item.draw_all_unscoped(cx);
                }
            }
        }
        DrawStep::done()
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use noctune_api::Track;
    use std::sync::Arc;

    fn sample_track(id: &str, title: &str, artist: &str) -> Track {
        Track {
            id: id.into(),
            title: title.into(),
            artists: vec![noctune_api::Artist {
                id: "a1".into(),
                name: artist.into(),
                ..Default::default()
            }],
            duration_ms: 185_000,
            available: true,
            ..Default::default()
        }
    }

    #[test]
    fn flat_row_hides_duration_on_phone_widths_and_keeps_clean_artist_subtitle() {
        let track = Arc::new(vec![sample_track("t1", "Song", "Artist")]);
        let entry = ListEntry {
            title: "Song".into(),
            subtitle: "Artist".into(),
            meta: "3:05".into(),
            is_ai: true,
            cover_url: None,
            is_liked: true,
            can_like: true,
            source_badge: None,
            alt_switch_action: None,
            yt_versions_track: None,
            action: EntryAction::PlayTrackInList {
                tracks: track,
                index: 0,
            },
        };

        let tablet = project_flat_row(&entry, 560.0);
        assert_eq!(tablet.subtitle, "AI · Artist");
        assert!(tablet.show_meta);
        assert!(tablet.show_like);
        assert!(tablet.show_more);

        let phone = project_flat_row(&entry, 384.0);
        assert_eq!(phone.subtitle, "AI · Artist");
        assert!(!phone.show_meta);
        assert!(phone.show_like);
        assert!(phone.show_more);

        let folder = ListEntry {
            title: "Chill".into(),
            subtitle: "Папка · 2 плейлиста".into(),
            meta: "›".into(),
            is_ai: false,
            cover_url: None,
            is_liked: false,
            can_like: false,
            source_badge: None,
            alt_switch_action: None,
            yt_versions_track: None,
            action: EntryAction::Folder("f1".into()),
        };
        let folder_narrow = project_flat_row(&folder, 320.0);
        assert_eq!(folder_narrow.subtitle, "Папка · 2 плейлиста");
        assert!(folder_narrow.show_meta);
        assert!(!folder_narrow.show_like);
        assert!(!folder_narrow.show_more);
    }

    #[test]
    fn active_entry_and_empty_messages_and_lyrics_brightness_behave_cleanly() {
        let tracks = Arc::new(vec![
            sample_track("t1", "One", "A"),
            sample_track("t2", "Two", "B"),
        ]);
        let play_second = ListEntry {
            title: "Two".into(),
            subtitle: "B".into(),
            meta: "3:05".into(),
            is_ai: false,
            cover_url: None,
            is_liked: false,
            can_like: true,
            source_badge: None,
            alt_switch_action: None,
            yt_versions_track: None,
            action: EntryAction::PlayTrackInList {
                tracks,
                index: 1,
            },
        };
        assert!(is_entry_active(&play_second, 0, Some("t2")));
        assert!(!is_entry_active(&play_second, 0, Some("t1")));

        let queue_entry = ListEntry {
            title: "Two".into(),
            subtitle: "B".into(),
            meta: "3:05".into(),
            is_ai: false,
            cover_url: None,
            is_liked: false,
            can_like: true,
            source_badge: None,
            alt_switch_action: None,
            yt_versions_track: None,
            action: EntryAction::JumpQueue {
                index: 4,
                revision: 9,
            },
        };
        assert!(is_entry_active(&queue_entry, 4, None));
        assert!(!is_entry_active(&queue_entry, 3, None));

        assert_eq!(lyrics_empty_message(true, false), "Загружаем текст…");
        assert_eq!(lyrics_empty_message(false, true), "Не удалось загрузить текст");
        assert_eq!(
            lyrics_empty_message(false, false),
            "Текст для этого трека не найден"
        );

        assert_eq!(
            search_empty_message(false, false, false),
            "Начните вводить название или имя артиста"
        );
        assert_eq!(
            queue_empty_message(false, true),
            "Следующих треков нет"
        );

        let unsynced = lyrics_line_brightness(false, false, false, 0.0);
        assert!((unsynced - (0.46 + 0.86 * 0.54)).abs() < 1e-6);
        assert_eq!(lyrics_line_brightness(true, true, false, 1.0), 1.0);
        assert_eq!(lyrics_line_brightness(true, false, true, 1.0), 0.46);
    }

    #[test]
    fn choice_template_classification_covers_swatches_and_destructive_actions() {
        assert_eq!(
            choice_template_kind(&ChoiceValue::Accent("gold"), true),
            ChoiceTemplateKind::Shade
        );
        assert_eq!(
            choice_template_kind(
                &ChoiceValue::Interface(crate::state::MobileInterface::Monolith),
                true
            ),
            ChoiceTemplateKind::InterfacePreview
        );
        assert_eq!(
            choice_template_kind(&ChoiceValue::Logout, false),
            ChoiceTemplateKind::Destructive
        );
        assert_eq!(
            choice_template_kind(&ChoiceValue::Fade(5), true),
            ChoiceTemplateKind::Current
        );
        assert_eq!(
            choice_template_kind(&ChoiceValue::Fade(5), false),
            ChoiceTemplateKind::Option
        );
    }

    #[test]
    fn project_flat_row_width_boundaries_phone_vs_tablet() {
        let tracks = Arc::new(vec![sample_track("t1", "Song", "Artist")]);
        let entry = ListEntry {
            title: "Song".into(),
            subtitle: "Artist".into(),
            meta: "3:05".into(),
            is_ai: false,
            cover_url: None,
            is_liked: false,
            can_like: true,
            source_badge: None,
            alt_switch_action: None,
            yt_versions_track: None,
            action: EntryAction::PlayTrackInList { tracks, index: 0 },
        };
        for w in [320.0, 384.0, 412.0, 519.9] {
            let p = project_flat_row(&entry, w);
            assert_eq!(p.subtitle, "Artist", "width {w}");
            assert!(!p.show_meta, "width {w}");
            assert!(p.show_like && p.show_more);
        }
        for w in [0.0, 520.0, 720.0] {
            let p = project_flat_row(&entry, w);
            assert_eq!(p.subtitle, "Artist", "width {w}");
            assert!(p.show_meta, "width {w}");
            assert!(p.show_like && p.show_more);
        }
    }

    #[test]
    fn project_flat_row_surfaces_yt_badges_switch_and_hybrid_playlists() {
        let yt_track = sample_track("yt:vid1", "YT Song", "Artist");
        let yt_tracks = Arc::new(vec![yt_track.clone()]);
        let unified_entry = ListEntry {
            title: "Song".into(),
            subtitle: "Artist".into(),
            meta: "3:05".into(),
            is_ai: false,
            cover_url: None,
            is_liked: false,
            can_like: true,
            source_badge: Some("YM ⇄ YT".into()),
            alt_switch_action: Some(crate::state::UiAction::YtSearchSwitchSource {
                canonical_key: "artist::song".into(),
            }),
            yt_versions_track: Some(yt_track),
            action: EntryAction::PlayTrackInList {
                tracks: yt_tracks.clone(),
                index: 0,
            },
        };
        let proj_switch = project_flat_row(&unified_entry, 360.0);
        assert!(proj_switch.show_source_switch);
        assert!(proj_switch.source_badge.is_none());
        assert!(proj_switch.show_more);

        let yt_only = ListEntry {
            title: "YT Song".into(),
            subtitle: "Artist".into(),
            meta: "3:05".into(),
            is_ai: false,
            cover_url: None,
            is_liked: false,
            can_like: false,
            source_badge: None,
            alt_switch_action: None,
            yt_versions_track: None,
            action: EntryAction::PlayTrackInList {
                tracks: yt_tracks,
                index: 0,
            },
        };
        let proj_yt = project_flat_row(&yt_only, 360.0);
        assert!(!proj_yt.show_meta);
        assert!(!proj_yt.show_source_switch);
        assert_eq!(proj_yt.source_badge.as_deref(), Some("YT"));
        assert!(!proj_yt.show_like);
        assert!(proj_yt.show_more);

        let hybrid_pl = ListEntry {
            title: "Mix".into(),
            subtitle: "5 треков".into(),
            meta: String::new(),
            is_ai: false,
            cover_url: None,
            is_liked: false,
            can_like: false,
            source_badge: None,
            alt_switch_action: None,
            yt_versions_track: None,
            action: EntryAction::FiledPlaylist {
                owner_uid: 0,
                kind: 42,
                title: "Mix".into(),
            },
        };
        let proj_hybrid = project_flat_row(&hybrid_pl, 360.0);
        assert_eq!(proj_hybrid.source_badge.as_deref(), Some("ГИБРИД"));
        assert_eq!(
            project_flat_row_for_mode(&hybrid_pl, 360.0, MusicProviderMode::YoutubeOnly)
                .source_badge
                .as_deref(),
            Some("YT")
        );
        assert_eq!(
            project_flat_row_for_mode(&hybrid_pl, 360.0, MusicProviderMode::YandexOnly)
                .source_badge
                .as_deref(),
            Some("ЛОКАЛЬНЫЙ")
        );

        let yt_likeable = ListEntry {
            title: "YT Likeable".into(),
            subtitle: "Artist".into(),
            meta: "3:05".into(),
            is_ai: false,
            cover_url: None,
            is_liked: false,
            can_like: true,
            source_badge: None,
            alt_switch_action: None,
            yt_versions_track: Some(sample_track("yt:vid2", "YT Likeable", "Artist")),
            action: EntryAction::JumpQueue {
                index: 1,
                revision: 1,
            },
        };
        let proj_yt_q = project_flat_row_for_mode(&yt_likeable, 360.0, MusicProviderMode::YoutubeOnly);
        assert_eq!(
            super::resolve_flat_row_badge(
                &yt_likeable,
                &proj_yt_q,
                false,
                noctune_core::PlaybackOrigin::Yt,
                true,
                true,
            ),
            Some(("YT", false))
        );

        let ym_track = sample_track("12345", "Lossless Song", "Artist");
        let ym_entry = ListEntry {
            title: "Lossless Song".into(),
            subtitle: "Artist".into(),
            meta: "3:40".into(),
            is_ai: false,
            cover_url: None,
            is_liked: true,
            can_like: true,
            source_badge: None,
            alt_switch_action: None,
            yt_versions_track: None,
            action: EntryAction::PlayTrackInList {
                tracks: Arc::new(vec![ym_track]),
                index: 0,
            },
        };
        let proj_ym_phone = project_flat_row(&ym_entry, 360.0);
        assert!(!proj_ym_phone.show_meta);
        assert_eq!(
            super::resolve_flat_row_badge(
                &ym_entry,
                &proj_ym_phone,
                false,
                noctune_core::PlaybackOrigin::YmFlac,
                true,
                false,
            ),
            Some(("FLAC", true))
        );

        let queue_ym = ListEntry {
            title: "Queue Song".into(),
            subtitle: "Artist".into(),
            meta: "2:50".into(),
            is_ai: false,
            cover_url: None,
            is_liked: false,
            can_like: true,
            source_badge: None,
            alt_switch_action: None,
            yt_versions_track: None,
            action: EntryAction::JumpQueue {
                index: 0,
                revision: 1,
            },
        };
        let proj_q_phone = project_flat_row(&queue_ym, 360.0);
        assert!(!proj_q_phone.show_meta);
        assert_eq!(
            super::resolve_flat_row_badge(
                &queue_ym,
                &proj_q_phone,
                false,
                noctune_core::PlaybackOrigin::YmFlac,
                true,
                false,
            ),
            Some(("FLAC", true))
        );
        assert_eq!(
            super::resolve_flat_row_badge(
                &queue_ym,
                &proj_q_phone,
                true,
                noctune_core::PlaybackOrigin::YtUncut,
                true,
                false,
            ),
            Some(("YT UNCUT", false))
        );
    }

    #[test]
    fn choice_row_colors_use_translucent_frosted_fills_in_liquid_glass_only() {
        let mono = ThemePalette::resolve("amber", "monolith");
        let lg = ThemePalette::liquid_glass("crimson", "graphite");

        let (mono_opt_bg, _, _) = choice_row_colors(&mono, ChoiceTemplateKind::Option, false);
        assert_eq!(mono_opt_bg.w, 1.0, "Monolith choice rows stay opaque");
        let (mono_cur_bg, mono_cur_border, _) =
            choice_row_colors(&mono, ChoiceTemplateKind::Current, true);
        assert_eq!(mono_cur_bg.w, 1.0);
        assert_eq!(mono_cur_border, mono.accent_primary);

        let (lg_opt_bg, lg_opt_border, lg_opt_fg) =
            choice_row_colors(&lg, ChoiceTemplateKind::Option, false);
        assert!(
            lg_opt_bg.w > 0.05 && lg_opt_bg.w < 0.16,
            "LiquidGlass option row must be translucent frosted white, got alpha={}",
            lg_opt_bg.w
        );
        assert!(lg_opt_border.w > 0.10 && lg_opt_border.w < 0.22);
        assert_eq!(lg_opt_fg, lg.text_primary);

        let (lg_cur_bg, lg_cur_border, _) =
            choice_row_colors(&lg, ChoiceTemplateKind::Current, true);
        assert!(
            (lg_cur_bg.w - 0.22).abs() < 0.02,
            "LiquidGlass current row must use translucent accent fill, got alpha={}",
            lg_cur_bg.w
        );
        assert_eq!(lg_cur_border, lg.accent_primary);

        let (lg_dest_bg, lg_dest_border, lg_dest_fg) =
            choice_row_colors(&lg, ChoiceTemplateKind::Destructive, false);
        assert!(lg_dest_bg.w > 0.12 && lg_dest_bg.w < 0.28);
        assert!(lg_dest_border.w > 0.24 && lg_dest_border.w < 0.45);
        assert_eq!(lg_dest_fg, lg.danger_fg);
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn list_bottom_spacer_and_lyrics_top_padding_wire_cleanly() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.init_cx_os();
        cx.freeze_font_set();
        let root = cx.with_vm(|vm| {
            makepad_widgets::script_mod(vm);
            crate::theme::script_mod(vm);
            crate::widgets::touch_pad::script_mod(vm);
            crate::widgets::seek_bar::script_mod(vm);
            crate::widgets::primitives::script_mod(vm);
            super::script_mod(vm);
            let _ = makepad_platform::shader_error::take();
            let val = script_eval!(vm, {
                use mod.prelude.widgets.*
                use mod.widgets.*
                View{
                    width: 390 height: 844 flow: Down
                    search_list := SearchList{}
                    library_list := LibraryList{}
                    queue_list := QueueList{}
                    lyrics_list := LyricsList{}
                }
            });
            WidgetRef::script_from_value(vm, val)
        });

        let err = makepad_platform::shader_error::take();
        assert!(err.is_none(), "list templates produced shader error: {err:?}");

        for list_id in [
            ids!(search_list),
            ids!(library_list),
            ids!(queue_list),
            ids!(lyrics_list),
        ] {
            assert_eq!(list_bottom_spacer(&root, &cx, list_id), 0.0);
            set_list_bottom_spacer(&root, &mut cx, list_id, 133.0);
            assert!((list_bottom_spacer(&root, &cx, list_id) - 133.0).abs() < 1e-6);
            set_list_bottom_spacer(&root, &mut cx, list_id, 0.0);
            assert_eq!(list_bottom_spacer(&root, &cx, list_id), 0.0);
            set_list_bottom_spacer(&root, &mut cx, list_id, f64::NAN);
            assert_eq!(list_bottom_spacer(&root, &cx, list_id), 0.0);
        }

        // Draw LyricsList with a sample lyric line and verify line 0 starts >= 12dp below top
        // (never hard-clipped against lyrics_header) AND draws cleanly with bottom_spacer_dp > 0.
        let prev_lyrics = render_snapshot().read().lyrics.clone();
        render_snapshot().write().lyrics = Some(Arc::new(noctune_api::TrackLyrics {
            track_id: "t-spacer".into(),
            synced: true,
            lines: vec![
                noctune_api::LyricLine {
                    time_secs: 0.0,
                    text: "First lyric line".into(),
                },
                noctune_api::LyricLine {
                    time_secs: 5.0,
                    text: "Second lyric line".into(),
                },
            ],
            writers: Vec::new(),
        }));
        set_list_bottom_spacer(&root, &mut cx, ids!(lyrics_list), 96.0);
        let pass = DrawPass::new(&mut cx);
        let mut draw_list = DrawList2d::new(&mut cx);
        {
            let event = DrawEvent::default();
            let mut draw = CxDraw::new(&mut cx, &event);
            let mut cx2d = Cx2d::new(&mut draw);
            cx2d.begin_pass(&pass, None);
            draw_list.begin_always(&mut cx2d);
            cx2d.begin_root_turtle(dvec2(390.0, 844.0), Layout::flow_down());
            let mut scope = Scope::empty();
            let _ = root.widget(&cx2d, ids!(lyrics_list)).draw_all(&mut cx2d, &mut scope);
            cx2d.end_pass_sized_turtle();
            draw_list.end(&mut cx2d);
            cx2d.end_pass(&pass);
        }
        let line0_y = root
            .portal_list(&cx, ids!(lyrics_list.list))
            .borrow()
            .and_then(|p| p.position_of_item(&cx, 0));
        render_snapshot().write().lyrics = prev_lyrics;
        assert!(
            line0_y.is_some_and(|y| y >= 11.5),
            "LyricsList line 0 must start >= 12dp below top, got {line0_y:?}"
        );
    }
}
