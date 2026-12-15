use crate::runtime;
use makepad_widgets::*;
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use ym_api::{
    load_saved_auth, oauth_authorize_url, parse_token_input, AudioQuality, LandingResponse,
    Playlist, SearchResponse, Track, TrackLyrics,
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
    meta: String,
    is_ai: bool,
    cover_path: Option<PathBuf>,
    is_active: bool,
    is_liked: bool,
    can_like: bool,
    action: EntryAction,
}

#[derive(Clone, Debug)]
struct CardEntry {
    title: String,
    subtitle: String,
    cover_path: Option<PathBuf>,
    action: EntryAction,
}

#[derive(Clone, Debug)]
enum EntryAction {
    WavePreset { seeds: Vec<String>, title: String },
    PlayTrackInList { tracks: Arc<Vec<Track>>, index: usize },
    OpenPlaylist { owner_uid: u64, kind: u64, title: String },
    JumpQueue { index: usize },
}

#[derive(Default)]
struct MobileListsState {
    editorial_cards: Vec<CardEntry>,
    playlist_cards: Vec<CardEntry>,
    search_entries: Vec<ListEntry>,
    library_entries: Vec<ListEntry>,
    queue_entries: Vec<ListEntry>,
    lyrics_lines: Vec<(String, bool)>,
    opened_playlist: Option<(String, Vec<Track>)>,
    search_resp: Option<SearchResponse>,
    landing: Option<LandingResponse>,
    lyrics: Option<TrackLyrics>,
    lyrics_track_id: Option<String>,
    cover_paths: HashMap<String, PathBuf>,
    liked_ids: HashSet<String>,
    current_track_id: Option<String>,
    progress_frac: f32,
    seek_dragging: bool,
    seek_preview_frac: f32,
}

static LISTS: LazyLock<RwLock<MobileListsState>> =
    LazyLock::new(|| RwLock::new(MobileListsState::default()));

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

fn eq_preset_ru(name: &str) -> &'static str {
    match name {
        "bass" => "Басс",
        "club" => "Клуб",
        "vocal" => "Вокал",
        "rock" => "Рок",
        "night" => "Ночь",
        _ => "Ровно",
    }
}

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // =========================================================================
    // IMPORTANT MAKEPAD 2.0 GEOMETRY RULE:
    // `sdf.box` renders corners of `2.0 * border_radius` px!
    // So:
    //   14pt card radius    -> border_radius: 7.0
    //   10pt cover radius   -> border_radius: 5.0
    //    8pt thumb radius   -> border_radius: 4.0
    //   11pt input radius   -> border_radius: 5.5
    //   16pt pill (h=32)    -> border_radius: 8.0
    //   32pt circle (64x64) -> border_radius: 16.0
    // Every `Label` sets `padding: 0` because Makepad's default Label adds
    // double padding on walk + text_walk.
    // =========================================================================

    // ===== LIVE 120 FPS YANDEX MUSIC "MY WAVE" FLUID ORB SHADER =====
    set_type_default() do #(DrawWaveOrb::script_shader(vm)){
        ..mod.draw.DrawQuad
        time: 0.0
        active: 0.0

        pixel: fn() {
            let uv = self.pos * 2.0 - vec2(1.0, 1.0)
            let aspect = self.rect_size.x / max(self.rect_size.y, 1.0)
            let p = vec2(uv.x * aspect, uv.y)
            let t = self.time * (0.42 + self.active * 0.42)

            let q1 = p + vec2(sin(t * 1.05) * 0.20, cos(t * 0.82) * 0.15)
            let q2 = p + vec2(cos(t * 0.88 + 2.1) * 0.24, sin(t * 1.15 + 0.7) * 0.17)
            let q3 = p + vec2(sin(t * 0.72 + 4.0) * 0.18, cos(t * 1.25 + 2.4) * 0.19)

            let r1 = length(q1)
            let r2 = length(q2)
            let r3 = length(q3)

            let angle = atan2(p.y, p.x)
            let warp = 0.055 * sin(angle * 3.0 + t * 1.45) + 0.035 * cos(angle * 5.0 - t * 1.05)
            let core_r = length(p) + warp

            let aura = exp(-core_r * core_r * 2.55)
            let b1 = exp(-r1 * r1 * 4.6)
            let b2 = exp(-r2 * r2 * 5.0)
            let b3 = exp(-r3 * r3 * 4.4)
            let rim = exp(-pow(abs(core_r - 0.54), 2.0) * 36.0) * 0.36

            let c_coral  = vec3(0.96, 0.32, 0.20)
            let c_gold   = vec3(1.00, 0.78, 0.14)
            let c_violet = vec3(0.52, 0.22, 0.88)

            let col = (c_gold * b1 * 0.62 + c_coral * b2 * 0.56 + c_violet * b3 * 0.54)
                + (c_gold * 0.36 + c_coral * 0.28) * rim
                + vec3(0.08, 0.04, 0.075) * aura

            let base_bg = vec3(0.020, 0.020, 0.027) // #050507 seamless match
            let edge = clamp(1.0 - smoothstep(0.56, 1.02, length(uv)), 0.0, 1.0)
            let out = base_bg + col * edge * (0.82 + self.active * 0.22)
            return vec4(out.x, out.y, out.z, 1.0)
        }
    }

    let WaveOrbBase = #(WaveOrb::register_widget(vm))
    let WaveOrb = set_type_default() do WaveOrbBase{
        width: Fill
        height: Fill
    }

    // ===== HAIRLINE MINI-PLAYER PROGRESS LINE =====
    set_type_default() do #(DrawProgressLine::script_shader(vm)){
        ..mod.draw.DrawQuad
        progress: 0.0

        pixel: fn() {
            let filled = step(self.pos.x, self.progress)
            let bg = vec4(0.16, 0.16, 0.21, 0.85)
            let fg = vec4(1.0, 0.80, 0.0, 1.0)
            return mix(bg, fg, filled)
        }
    }

    let ProgressLineBase = #(ProgressLine::register_widget(vm))
    let ProgressLine = set_type_default() do ProgressLineBase{
        width: Fill
        height: 2.0
    }

    // ===== APPLE MUSIC / YANDEX MUSIC SLIM GPU SEEKBAR =====
    set_type_default() do #(DrawSeekBar::script_shader(vm)){
        ..mod.draw.DrawQuad
        progress: 0.0
        dragging: 0.0

        pixel: fn() {
            let sdf = Sdf2d.viewport(self.pos * self.rect_size)
            let w = self.rect_size.x
            let h = self.rect_size.y
            let cy = h * 0.5
            let pad = 7.0
            let track_w = max(w - pad * 2.0, 1.0)
            let track_h = mix(4.0, 5.5, self.dragging)
            let p = clamp(self.progress, 0.0, 1.0)
            let fill_w = max(track_w * p, track_h)

            // Unfilled track
            sdf.box(pad, cy - track_h * 0.5, track_w, track_h, track_h * 0.25)
            sdf.fill(#x2b2b36)

            // Filled track
            sdf.box(pad, cy - track_h * 0.5, fill_w, track_h, track_h * 0.25)
            sdf.fill(mix(#xffffff, #xffcc00, self.dragging))

            // Smooth thumb circle
            let thumb_r = mix(5.5, 7.5, self.dragging)
            let cx = pad + track_w * p
            sdf.circle(cx, cy, thumb_r)
            sdf.fill(mix(#xffffff, #xffd633, self.dragging))

            return sdf.result
        }
    }

    let SeekBarBase = #(SeekBar::register_widget(vm))
    let SeekBar = set_type_default() do SeekBarBase{
        width: Fill
        height: 28.0
    }

    // ===== CRISP MINIMALIST VECTOR ICONS =====
    let IconPlayDark = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{d: "M7.5 4.8L19.5 12L7.5 19.2Z" fill: #x08080a stroke: false}
    }
    let IconPauseDark = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{d: "M6.5 5h4v14h-4zM13.5 5h4v14h-4z" fill: #x08080a stroke: false}
    }
    let IconPlayWhite = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M7.5 4.8L19.5 12L7.5 19.2Z" fill: #xffffff stroke: false}
    }
    let IconPauseWhite = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M6.5 5h4v14h-4zM13.5 5h4v14h-4z" fill: #xffffff stroke: false}
    }
    let IconPlayBig = Vector{
        width: 24 height: 24 viewbox: vec4(0 0 24 24)
        Path{d: "M7.5 4.5L19.8 12L7.5 19.5Z" fill: #xffffff stroke: false}
    }
    let IconEqGold = Vector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{d: "M4 13h3v7H4zM10.5 5h3v15h-3zM17 9h3v11h-3z" fill: #xffcc00 stroke: false}
    }
    let IconNext = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{d: "M5 5.5L14.5 12L5 18.5ZM16.5 5.5h2.4v13h-2.4z" fill: #xf5f5f7 stroke: false}
    }
    let IconPrev = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{d: "M19 5.5L9.5 12L19 18.5ZM5.1 5.5h2.4v13H5.1z" fill: #xf5f5f7 stroke: false}
    }
    let IconHeartOutline = Vector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 20.4l-1.45-1.32C5.4 14.36 2 11.28 2 7.5 2 4.42 4.42 2 7.5 2c1.74 0 3.41.81 4.5 2.09C13.09 2.81 14.76 2 16.5 2 19.58 2 22 4.42 22 7.5c0 3.78-3.4 6.86-8.55 11.54L12 20.4z"
            fill: false stroke: #x6e6e7a stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconHeartFilled = Vector{
        width: 18 height: 18 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 20.4l-1.45-1.32C5.4 14.36 2 11.28 2 7.5 2 4.42 4.42 2 7.5 2c1.74 0 3.41.81 4.5 2.09C13.09 2.81 14.76 2 16.5 2 19.58 2 22 4.42 22 7.5c0 3.78-3.4 6.86-8.55 11.54L12 20.4z"
            fill: #xff375f stroke: false
        }
    }

    // Bottom Navigation Icons (Idle #767682 + Active #FFFFFF)
    let IconHomeOff = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1h-5.5v-6.5h-5V21H4a1 1 0 0 1-1-1z"
            fill: false stroke: #x767682 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconHomeOn = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1h-5.5v-6.5h-5V21H4a1 1 0 0 1-1-1z"
            fill: false stroke: #xffffff stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconSearchOff = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M11 4a7 7 0 1 0 0 14a7 7 0 0 0 0-14zM20 20l-4.2-4.2"
            fill: false stroke: #x767682 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconSearchOn = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M11 4a7 7 0 1 0 0 14a7 7 0 0 0 0-14zM20 20l-4.2-4.2"
            fill: false stroke: #xffffff stroke_width: 2.1 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconLibraryOff = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h10M4 18h7M17 11v7.5a2.5 2.5 0 1 1-2-2.45V11h5v-2h-3z"
            fill: false stroke: #x767682 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconLibraryOn = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h10M4 18h7M17 11v7.5a2.5 2.5 0 1 1-2-2.45V11h5v-2h-3z"
            fill: false stroke: #xffffff stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconDjOff = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z"
            fill: false stroke: #x767682 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconDjOn = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z"
            fill: false stroke: #xffffff stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconDjGold = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z"
            fill: false stroke: #xffcc00 stroke_width: 1.9 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconSlidersOff = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h16M4 18h16M9 4v4M15 10v4M11 16v4"
            fill: false stroke: #x767682 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconSlidersOn = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h16M4 18h16M9 4v4M15 10v4M11 16v4"
            fill: false stroke: #xffffff stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconChevronRight = Vector{
        width: 16 height: 16 viewbox: vec4(0 0 24 24)
        Path{d: "M9 6l6 6l-6 6" fill: false stroke: #x52525e stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    let IconChevronDown = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{d: "M6 9l6 6l6-6" fill: false stroke: #xe4e4ec stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    let IconLyricsOff = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M4 6h16M4 11h12M4 16h8M17 14l4 2l-4 2z" fill: false stroke: #xb4b4c2 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    let IconLyricsOn = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M4 6h16M4 11h12M4 16h8M17 14l4 2l-4 2z" fill: false stroke: #xffcc00 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    let IconShuffleOff = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5" fill: false stroke: #x9494a2 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    let IconShuffleOn = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5" fill: false stroke: #xffcc00 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    let IconShuffleViolet = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5" fill: false stroke: #xc4b5fd stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    let IconRepeatOff = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M17 2l4 4l-4 4M3 11V9a4 4 0 0 1 4-4h14M7 22l-4-4l4-4M21 13v2a4 4 0 0 1-4 4H3" fill: false stroke: #x9494a2 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    let IconRepeatOn = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M17 2l4 4l-4 4M3 11V9a4 4 0 0 1 4-4h14M7 22l-4-4l4-4M21 13v2a4 4 0 0 1-4 4H3" fill: false stroke: #xffcc00 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }

    // ===== REUSABLE BUTTONS & SELECTABLE SEGMENTS (HALF-RADIUS FOR MAKEPAD SDF) =====
    let GlassPill = RoundedView{
        width: Fit height: 32
        padding: Inset{left: 14 right: 14}
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x17171f
        draw_bg.border_radius: 8.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x262632
        label := Label{
            padding: 0
            text: ""
            draw_text.color: #xe4e4ec
            draw_text.text_style: theme.font_regular{font_size: 12.5}
        }
    }

    let SubtleBtn = RoundedView{
        width: Fit height: 38
        padding: Inset{left: 10 right: 10}
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x181820
        draw_bg.border_radius: 5.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x252530
        label := Label{
            padding: 0
            max_lines: 1 text_overflow: Ellipsis
            text: ""
            draw_text.color: #xf2f2f6
            draw_text.text_style: theme.font_bold{font_size: 12.5}
        }
    }

    let AccentBtn = RoundedView{
        width: Fit height: 38
        padding: Inset{left: 12 right: 12}
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #xffffff
        draw_bg.border_radius: 5.0
        label := Label{
            padding: 0
            max_lines: 1 text_overflow: Ellipsis
            text: ""
            draw_text.color: #x08080a
            draw_text.text_style: theme.font_bold{font_size: 12.5}
        }
    }

    let GoldBtn = RoundedView{
        width: Fit height: 38
        padding: Inset{left: 11 right: 11}
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x272110
        draw_bg.border_radius: 5.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x4d3f18
        label := Label{
            padding: 0
            max_lines: 1 text_overflow: Ellipsis
            text: ""
            draw_text.color: #xffcc00
            draw_text.text_style: theme.font_bold{font_size: 12.5}
        }
    }

    let VioletBtn = RoundedView{
        width: Fit height: 38
        padding: Inset{left: 11 right: 11}
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x1e182e
        draw_bg.border_radius: 5.0
        draw_bg.border_size: 1.0
        draw_bg.border_color: #x362a54
        label := Label{
            padding: 0
            max_lines: 1 text_overflow: Ellipsis
            text: ""
            draw_text.color: #xc4b5fd
            draw_text.text_style: theme.font_bold{font_size: 12.5}
        }
    }

    // Selectable Segmented Choice Button (idle dark <-> active white)
    let SegBtn = View{
        width: Fill height: 34
        flow: Overlay
        align: Center
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000

        idle := RoundedView{
            visible: true
            width: Fill height: Fill
            align: Center
            padding: Inset{left: 12 right: 12}
            draw_bg.color: #x181820
            draw_bg.border_radius: 5.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x24242f
            lbl := Label{
                padding: 0
                max_lines: 1
                text_overflow: Ellipsis
                text: ""
                draw_text.color: #xb8b8c4
                draw_text.text_style: theme.font_regular{font_size: 12.5}
            }
        }
        active := RoundedView{
            visible: false
            width: Fill height: Fill
            align: Center
            padding: Inset{left: 12 right: 12}
            draw_bg.color: #xffffff
            draw_bg.border_radius: 5.0
            lbl := Label{
                padding: 0
                max_lines: 1
                text_overflow: Ellipsis
                text: ""
                draw_text.color: #x08080a
                draw_text.text_style: theme.font_bold{font_size: 12.5}
            }
        }
    }

    // Selectable Horizontal Pill Chip (idle dark <-> active white pill)
    let SegChip = View{
        width: Fit height: 32
        flow: Overlay
        align: Center
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000

        idle := RoundedView{
            visible: true
            width: Fit height: 32
            padding: Inset{left: 12 right: 12}
            align: Center
            draw_bg.color: #x15151c
            draw_bg.border_radius: 8.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x24242e
            lbl := Label{
                padding: 0
                text: ""
                draw_text.color: #xb8b8c6
                draw_text.text_style: theme.font_regular{font_size: 12.0}
            }
        }
        active := RoundedView{
            visible: false
            width: Fit height: 32
            padding: Inset{left: 12 right: 12}
            align: Center
            draw_bg.color: #xffffff
            draw_bg.border_radius: 8.0
            lbl := Label{
                padding: 0
                text: ""
                draw_text.color: #x08080a
                draw_text.text_style: theme.font_bold{font_size: 12.0}
            }
        }
    }

    // ===== YANDEX MUSIC / APPLE MUSIC CAROUSEL CARD (148x148 ROUNDED ARTWORK) =====
    let ShelfCard = View{
        width: 148 height: 196
        margin: Inset{right: 12}
        flow: Down spacing: 7
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000

        art_wrap := RoundedView{
            width: 148 height: 148
            draw_bg.color: #x14141b
            draw_bg.border_radius: 5.0
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x20202a
            art := Image{
                width: 148 height: 148
                fit: ImageFit.CropToFill
                draw_bg.border_radius: 5.0
            }
        }
        View{
            width: Fill height: Fit
            flow: Down spacing: 2
            title := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf5f5f7
                draw_text.text_style: theme.font_bold{font_size: 13.0}
            }
            subtitle := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #x8a8a96
                draw_text.text_style: theme.font_regular{font_size: 11.5}
            }
        }
    }

    // ===== FLAT TRACK ROW (IDLE) =====
    let FlatTrackRow = View{
        width: Fill height: 62
        flow: Down spacing: 0
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000

        View{
            width: Fill height: 61
            padding: Inset{left: 16 right: 10}
            flow: Right spacing: 12
            align: Align{y: 0.5}

            cover_wrap := RoundedView{
                width: 46 height: 46
                draw_bg.color: #x15151c
                draw_bg.border_radius: 4.0
                cover := Image{
                    width: 46 height: 46
                    fit: ImageFit.CropToFill
                    draw_bg.border_radius: 4.0
                }
            }
            info := View{
                width: Fill height: Fit
                flow: Down spacing: 3
                title := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #xf5f5f7
                    draw_text.text_style: theme.font_regular{font_size: 14.5}
                }
                subtitle := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #x8a8a96
                    draw_text.text_style: theme.font_regular{font_size: 12.0}
                }
            }
            ai_badge := RoundedView{
                visible: false
                width: Fit height: 20
                padding: Inset{left: 6 right: 6}
                align: Center
                draw_bg.color: #x231b35
                draw_bg.border_radius: 3.0
                Label{
                    padding: 0
                    text: "+AI"
                    draw_text.color: #xc4b5fd
                    draw_text.text_style: theme.font_bold{font_size: 10.0}
                }
            }
            meta := Label{
                width: Fit padding: 0
                text: ""
                draw_text.color: #x63636e
                draw_text.text_style: theme.font_regular{font_size: 11.5}
            }
            like_hit := View{
                width: 36 height: 36
                align: Center
                show_bg: true
                cursor: MouseCursor.Hand
                draw_bg.color: #x00000000
                heart_off := View{ visible: true width: Fit height: Fit IconHeartOutline{} }
                heart_on := View{ visible: false width: Fit height: Fit IconHeartFilled{} }
            }
        }
        View{
            width: Fill height: 1
            padding: Inset{left: 74 right: 0}
            SolidView{ width: Fill height: 1 draw_bg.color: #x15151c }
        }
    }

    // ===== FLAT TRACK ROW (CURRENTLY PLAYING — YANDEX GOLD ACCENT) =====
    let ActiveTrackRow = View{
        width: Fill height: 64
        padding: Inset{left: 8 right: 8 top: 1 bottom: 1}
        flow: Down spacing: 0
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000

        RoundedView{
            width: Fill height: 62
            padding: Inset{left: 8 right: 4}
            flow: Right spacing: 12
            align: Align{y: 0.5}
            draw_bg.color: #x15151c
            draw_bg.border_radius: 5.5
            draw_bg.border_size: 1.0
            draw_bg.border_color: #x272520

            cover_wrap := RoundedView{
                width: 46 height: 46
                draw_bg.color: #x1c1c24
                draw_bg.border_radius: 4.0
                cover := Image{
                    width: 46 height: 46
                    fit: ImageFit.CropToFill
                    draw_bg.border_radius: 4.0
                }
            }
            info := View{
                width: Fill height: Fit
                flow: Down spacing: 3
                title := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #xffcc00
                    draw_text.text_style: theme.font_bold{font_size: 14.5}
                }
                subtitle := Label{
                    width: Fill padding: 0
                    max_lines: 1 text_overflow: Ellipsis
                    text: ""
                    draw_text.color: #x9c9ca8
                    draw_text.text_style: theme.font_regular{font_size: 12.0}
                }
            }
            IconEqGold{}
            like_hit := View{
                width: 36 height: 36
                align: Center
                show_bg: true
                cursor: MouseCursor.Hand
                draw_bg.color: #x00000000
                heart_off := View{ visible: true width: Fit height: Fit IconHeartOutline{} }
                heart_on := View{ visible: false width: Fit height: Fit IconHeartFilled{} }
            }
        }
    }

    // ===== GROUPED COLLECTION ROW (iOS INSET LIST) =====
    let CollectionRow = View{
        width: Fill height: 58
        padding: Inset{left: 14 right: 14}
        flow: Right spacing: 12
        align: Align{y: 0.5}
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000

        icon_box := RoundedView{
            width: 38 height: 38
            align: Center
            draw_bg.color: #x1f1f26
            draw_bg.border_radius: 4.5
        }
        body := View{
            width: Fill height: Fit
            flow: Down spacing: 2
            title := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #xf5f5f7
                draw_text.text_style: theme.font_bold{font_size: 14.5}
            }
            sub := Label{
                width: Fill padding: 0
                max_lines: 1 text_overflow: Ellipsis
                text: ""
                draw_text.color: #x8a8a96
                draw_text.text_style: theme.font_regular{font_size: 12.0}
            }
        }
        IconChevronRight{}
    }

    let EmptyRow = View{
        width: Fill height: 140
        align: Center
        empty_label := Label{
            padding: 0
            text: "Пока пусто"
            draw_text.color: #x666672
            draw_text.text_style: theme.font_regular{font_size: 14.0}
        }
    }

    let LyricRow = View{
        width: Fill height: Fit
        padding: Inset{left: 20 right: 20 top: 8 bottom: 8}
        align: Align{x: 0.5 y: 0.5}
        line := Label{
            width: Fill padding: 0
            align: Align{x: 0.5}
            text: ""
            draw_text.color: #x585866
            draw_text.text_style: theme.font_bold{font_size: 17.5}
        }
    }

    let LyricActiveRow = View{
        width: Fill height: Fit
        padding: Inset{left: 20 right: 20 top: 10 bottom: 10}
        align: Align{x: 0.5 y: 0.5}
        line := Label{
            width: Fill padding: 0
            align: Align{x: 0.5}
            text: ""
            draw_text.color: #xffffff
            draw_text.text_style: theme.font_bold{font_size: 21.5}
        }
    }

    // Bottom Navigation Tab Item (dual idle/active icon + label + gold top indicator)
    let TabItem = View{
        width: Fill height: 54
        flow: Down spacing: 3
        align: Center
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000
        dot := RoundedView{
            visible: false
            width: 18 height: 2.5
            margin: Inset{bottom: 2}
            draw_bg.color: #xffcc00
            draw_bg.border_radius: 0.6
        }
    }

    mod.widgets.EditorialCarouselBase = #(EditorialCarousel::register_widget(vm))
    mod.widgets.EditorialCarousel = set_type_default() do mod.widgets.EditorialCarouselBase{
        width: Fill height: 198
        list := PortalList{
            width: Fill height: 198
            flow: Right
            spacing: 0
            padding: Inset{left: 16 right: 16}
            Card := CachedView{ShelfCard{}}
        }
    }

    mod.widgets.PlaylistsCarouselBase = #(PlaylistsCarousel::register_widget(vm))
    mod.widgets.PlaylistsCarousel = set_type_default() do mod.widgets.PlaylistsCarouselBase{
        width: Fill height: 198
        list := PortalList{
            width: Fill height: 198
            flow: Right
            spacing: 0
            padding: Inset{left: 16 right: 16}
            Card := CachedView{ShelfCard{}}
        }
    }

    mod.widgets.SearchListBase = #(SearchList::register_widget(vm))
    mod.widgets.SearchList = set_type_default() do mod.widgets.SearchListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 0
            scroll_bar: ScrollBar{}
            Item := CachedView{FlatTrackRow{}}
            ActiveItem := CachedView{ActiveTrackRow{}}
            Empty := CachedView{EmptyRow{}}
        }
    }

    mod.widgets.LibraryListBase = #(LibraryList::register_widget(vm))
    mod.widgets.LibraryList = set_type_default() do mod.widgets.LibraryListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 0
            scroll_bar: ScrollBar{}
            Item := CachedView{FlatTrackRow{}}
            ActiveItem := CachedView{ActiveTrackRow{}}
            Empty := CachedView{EmptyRow{}}
        }
    }

    mod.widgets.QueueListBase = #(QueueList::register_widget(vm))
    mod.widgets.QueueList = set_type_default() do mod.widgets.QueueListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 0
            scroll_bar: ScrollBar{}
            Item := CachedView{FlatTrackRow{}}
            ActiveItem := CachedView{ActiveTrackRow{}}
            Empty := CachedView{EmptyRow{}}
        }
    }

    mod.widgets.LyricsListBase = #(LyricsList::register_widget(vm))
    mod.widgets.LyricsList = set_type_default() do mod.widgets.LyricsListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 2
            scroll_bar: ScrollBar{}
            Line := CachedView{LyricRow{}}
            Active := CachedView{LyricActiveRow{}}
            Empty := CachedView{EmptyRow{}}
        }
    }

    let app = startup() do #(App::script_component(vm)){
        ui: Root{
            main_window := Window{
                pass.clear_color: #x050507
                window.inner_size: vec2(412, 860)
                window.title: "Яндекс Музыка"
                body +: {
                    width: Fill height: Fill
                    flow: Overlay

                    // ===== OBSIDIAN #050507 APP SHELL =====
                    shell_view := SolidView{
                        width: Fill height: Fill
                        flow: Down spacing: 0
                        draw_bg.color: #x050507
                        padding: Inset{
                            top: mod.widgets.SAFE_INSET_PAD_TOP
                            right: mod.widgets.SAFE_INSET_PAD_RIGHT
                            bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM
                            left: mod.widgets.SAFE_INSET_PAD_LEFT
                        }

                        // Subtle transient toast pill
                        toast_bar := RoundedView{
                            visible: false
                            width: Fill height: Fit
                            margin: Inset{left: 16 right: 16 top: 8 bottom: 2}
                            padding: Inset{left: 14 right: 14 top: 9 bottom: 9}
                            draw_bg.color: #x1b1b24
                            draw_bg.border_radius: 6.0
                            draw_bg.border_size: 1.0
                            draw_bg.border_color: #x2c2c38
                            toast_label := Label{
                                width: Fill padding: 0
                                max_lines: 2 text_overflow: Ellipsis
                                text: ""
                                draw_text.color: #xf5f5f7
                                draw_text.text_style: theme.font_regular{font_size: 12.5}
                            }
                        }

                        // ===== MAIN CONTENT AREA =====
                        content_area := View{
                            width: Fill height: Fill
                            flow: Overlay

                            // --- TAB 0: HOME (UNIFIED SCROLL + LIVING WAVE ORB) ---
                            page_home := ScrollYView{
                                visible: true
                                width: Fill height: Fill
                                flow: Down spacing: 0

                                View{
                                    width: Fill height: Fit
                                    flow: Down spacing: 0
                                    padding: Inset{top: 6 bottom: 28}

                                    // LIVING YANDEX MUSIC "MY WAVE" STAGE (120 FPS FLUID GPU ORB)
                                    wave_stage := View{
                                        width: Fill height: 300
                                        flow: Overlay
                                        align: Center
                                        show_bg: true
                                        cursor: MouseCursor.Hand
                                        draw_bg.color: #x050507

                                        wave_orb := WaveOrb{}

                                        View{
                                            width: Fill height: Fill
                                            flow: Down spacing: 12
                                            align: Center
                                            padding: Inset{top: 18 bottom: 14}

                                            wave_tap_center := View{
                                                width: Fit height: Fit
                                                flow: Right spacing: 10
                                                align: Center
                                                show_bg: true
                                                cursor: MouseCursor.Hand
                                                draw_bg.color: #x00000000

                                                wave_play_ico := View{ visible: true width: Fit height: Fit IconPlayBig{} }
                                                wave_pause_ico := View{ visible: false width: Fit height: Fit IconPauseWhite{} }
                                                wave_title_lbl := Label{
                                                    padding: 0
                                                    text: "Моя волна"
                                                    draw_text.color: #xffffff
                                                    draw_text.text_style: theme.font_bold{font_size: 26.0}
                                                }
                                            }

                                            wave_sub_lbl := Label{
                                                padding: 0
                                                max_lines: 1 text_overflow: Ellipsis
                                                text: "Бесконечный поток под ваш вкус"
                                                draw_text.color: #xebe6e0
                                                draw_text.text_style: theme.font_regular{font_size: 12.5}
                                            }

                                            btn_wave_tune := RoundedView{
                                                width: Fit height: 32
                                                padding: Inset{left: 15 right: 15}
                                                align: Center
                                                cursor: MouseCursor.Hand
                                                draw_bg.color: #x22222c
                                                draw_bg.border_radius: 8.0
                                                draw_bg.border_size: 1.0
                                                draw_bg.border_color: #x363644
                                                Label{
                                                    padding: 0
                                                    text: "Настроить"
                                                    draw_text.color: #xf2f2f6
                                                    draw_text.text_style: theme.font_regular{font_size: 12.5}
                                                }
                                            }
                                        }
                                    }

                                    // Expandable Wave Mood Strip
                                    wave_mood_bar := ScrollXView{
                                        visible: false
                                        width: Fill height: 42
                                        padding: Inset{left: 16 right: 16 top: 0 bottom: 10}
                                        flow: Right spacing: 8
                                        chip_energy := GlassPill{ label.text: "Бодрое" }
                                        chip_calm := GlassPill{ label.text: "Спокойное" }
                                        chip_happy := GlassPill{ label.text: "Весёлое" }
                                        chip_new := GlassPill{ label.text: "Незнакомое" }
                                        chip_popular := GlassPill{ label.text: "Популярное" }
                                    }

                                    // Section 1: "Собираем для вас" (hidden until loaded so zero blank gap!)
                                    editorial_section := View{
                                        visible: false
                                        width: Fill height: Fit
                                        flow: Down spacing: 0
                                        View{
                                            width: Fill height: Fit
                                            padding: Inset{left: 16 right: 16 top: 6 bottom: 12}
                                            Label{
                                                padding: 0
                                                text: "Собираем для вас"
                                                draw_text.color: #xf5f5f7
                                                draw_text.text_style: theme.font_bold{font_size: 19.0}
                                            }
                                        }
                                        editorial_carousel := mod.widgets.EditorialCarousel{}
                                    }

                                    // Section 2: Grouped Collection Card
                                    View{
                                        width: Fill height: Fit
                                        padding: Inset{left: 16 right: 16 top: 18 bottom: 10}
                                        Label{
                                            padding: 0
                                            text: "Коллекция"
                                            draw_text.color: #xf5f5f7
                                            draw_text.text_style: theme.font_bold{font_size: 19.0}
                                        }
                                    }
                                    RoundedView{
                                        width: Fill height: Fit
                                        margin: Inset{left: 16 right: 16}
                                        flow: Down spacing: 0
                                        draw_bg.color: #x111116
                                        draw_bg.border_radius: 7.0
                                        draw_bg.border_size: 1.0
                                        draw_bg.border_color: #x1e1e26

                                        row_home_likes := CollectionRow{
                                            icon_box +: { draw_bg.color: #x2c141c IconHeartFilled{} }
                                            body.title.text: "Мне нравится"
                                            body.sub.text: "Любимые треки"
                                        }
                                        View{ width: Fill height: 1 padding: Inset{left: 64} SolidView{ width: Fill height: 1 draw_bg.color: #x1c1c24 } }
                                        row_home_dj := CollectionRow{
                                            icon_box +: { draw_bg.color: #x28200f IconDjGold{} }
                                            body.title.text: "Club AI DJ Mix"
                                            body.sub.text: "Бесшовное сведение любимых треков"
                                        }
                                        View{ width: Fill height: 1 padding: Inset{left: 64} SolidView{ width: Fill height: 1 draw_bg.color: #x1c1c24 } }
                                        row_home_smart := CollectionRow{
                                            icon_box +: { draw_bg.color: #x1d172c IconShuffleViolet{} }
                                            body.title.text: "Smart Shuffle"
                                            body.sub.text: "Любимые треки + AI-открытия"
                                        }
                                    }

                                    // Section 3: Personal Playlists
                                    playlists_section := View{
                                        visible: true
                                        width: Fill height: Fit
                                        flow: Down spacing: 0
                                        View{
                                            width: Fill height: Fit
                                            padding: Inset{left: 16 right: 16 top: 22 bottom: 12}
                                            Label{
                                                padding: 0
                                                text: "Ваши плейлисты"
                                                draw_text.color: #xf5f5f7
                                                draw_text.text_style: theme.font_bold{font_size: 19.0}
                                            }
                                        }
                                        playlists_carousel := mod.widgets.PlaylistsCarousel{}
                                    }
                                }
                            }

                            // --- TAB 1: SEARCH ---
                            page_search := View{
                                visible: false
                                width: Fill height: Fill
                                flow: Down spacing: 0

                                View{
                                    width: Fill height: Fit
                                    padding: Inset{left: 16 right: 16 top: 18 bottom: 12}
                                    Label{
                                        padding: 0
                                        text: "Поиск"
                                        draw_text.color: #xffffff
                                        draw_text.text_style: theme.font_bold{font_size: 26.0}
                                    }
                                }

                                RoundedView{
                                    width: Fill height: 44
                                    margin: Inset{left: 16 right: 16 top: 0 bottom: 10}
                                    padding: Inset{left: 12 right: 7}
                                    flow: Right spacing: 8
                                    align: Align{y: 0.5}
                                    draw_bg.color: #x14141b
                                    draw_bg.border_radius: 5.5
                                    draw_bg.border_size: 1.0
                                    draw_bg.border_color: #x23232e

                                    IconSearchOff{}
                                    search_input := TextInput{
                                        width: Fill height: 36
                                        padding: Inset{left: 2 right: 2 top: 8 bottom: 0}
                                        empty_text: "Треки, артисты, альбомы"
                                        return_key_type: Search
                                        draw_bg +: {
                                            border_size: 0.0
                                            color: #x00000000
                                            color_hover: #x00000000
                                            color_focus: #x00000000
                                            color_empty: #x00000000
                                            border_color: #x00000000
                                            border_color_hover: #x00000000
                                            border_color_focus: #x00000000
                                            border_color_empty: #x00000000
                                        }
                                        draw_text +: {
                                            color: #xffffff
                                            color_focus: #xffffff
                                            color_empty: #x6e6e7a
                                        }
                                        draw_cursor +: { color: #xffcc00 }
                                    }
                                    btn_search_go := RoundedView{
                                        width: Fit height: 30
                                        padding: Inset{left: 12 right: 12}
                                        align: Center
                                        cursor: MouseCursor.Hand
                                        draw_bg.color: #xffffff
                                        draw_bg.border_radius: 4.5
                                        Label{
                                            padding: 0
                                            text: "Найти"
                                            draw_text.color: #x08080a
                                            draw_text.text_style: theme.font_bold{font_size: 12.0}
                                        }
                                    }
                                }

                                search_status := Label{
                                    padding: Inset{left: 16 right: 16 top: 0 bottom: 6}
                                    max_lines: 1 text_overflow: Ellipsis
                                    text: ""
                                    draw_text.color: #x8a8a96
                                    draw_text.text_style: theme.font_regular{font_size: 12.0}
                                }

                                search_list := mod.widgets.SearchList{}
                            }

                            // --- TAB 2: LIBRARY ---
                            page_library := View{
                                visible: false
                                width: Fill height: Fill
                                flow: Down spacing: 0

                                View{
                                    width: Fill height: Fit
                                    padding: Inset{left: 16 right: 16 top: 18 bottom: 12}
                                    flow: Right spacing: 10
                                    align: Align{y: 0.5}
                                    btn_lib_back := GlassPill{ visible: false label.text: "Назад" }
                                    lib_header_label := Label{
                                        width: Fill padding: 0
                                        max_lines: 1 text_overflow: Ellipsis
                                        text: "Медиатека"
                                        draw_text.color: #xffffff
                                        draw_text.text_style: theme.font_bold{font_size: 25.0}
                                    }
                                }

                                ScrollXView{
                                    width: Fill height: 42
                                    padding: Inset{left: 16 right: 16 top: 0 bottom: 10}
                                    flow: Right spacing: 8
                                    btn_lib_likes := SegChip{ idle.lbl.text: "Любимые" active.lbl.text: "Любимые" }
                                    btn_lib_playlists := SegChip{ idle.lbl.text: "Плейлисты" active.lbl.text: "Плейлисты" }
                                    btn_lib_offline := SegChip{ idle.lbl.text: "Офлайн" active.lbl.text: "Офлайн" }
                                    btn_lib_history := SegChip{ idle.lbl.text: "История" active.lbl.text: "История" }
                                }

                                View{
                                    width: Fill height: Fit
                                    padding: Inset{left: 16 right: 16 top: 0 bottom: 10}
                                    flow: Right spacing: 8
                                    btn_lib_play := AccentBtn{ width: Fill height: 38 label.text: "Слушать" }
                                    btn_lib_smart := VioletBtn{ width: Fill height: 38 label.text: "Smart Shuffle" }
                                    btn_lib_dj := GoldBtn{ width: Fit height: 38 label.text: "AI DJ" }
                                }

                                library_list := mod.widgets.LibraryList{}
                            }

                            // --- TAB 3: CLUB AI DJ & QUEUE ---
                            page_queue := View{
                                visible: false
                                width: Fill height: Fill
                                flow: Down spacing: 0

                                View{
                                    width: Fill height: Fit
                                    padding: Inset{left: 16 right: 16 top: 18 bottom: 12}
                                    flow: Right spacing: 8
                                    align: Align{y: 0.5}
                                    Label{
                                        width: Fill padding: 0
                                        text: "AI DJ"
                                        draw_text.color: #xffffff
                                        draw_text.text_style: theme.font_bold{font_size: 26.0}
                                    }
                                    btn_dj_toggle := View{
                                        width: Fit height: 32
                                        flow: Overlay
                                        align: Center
                                        show_bg: true
                                        cursor: MouseCursor.Hand
                                        draw_bg.color: #x00000000
                                        dj_off := RoundedView{
                                            visible: true
                                            width: Fit height: 32
                                            padding: Inset{left: 14 right: 14}
                                            align: Center
                                            draw_bg.color: #x181820
                                            draw_bg.border_radius: 8.0
                                            draw_bg.border_size: 1.0
                                            draw_bg.border_color: #x282834
                                            Label{ padding: 0 text: "ВЫКЛ" draw_text.color: #x9898a6 draw_text.text_style: theme.font_bold{font_size: 12.0} }
                                        }
                                        dj_on := RoundedView{
                                            visible: false
                                            width: Fit height: 32
                                            padding: Inset{left: 14 right: 14}
                                            align: Center
                                            draw_bg.color: #xffcc00
                                            draw_bg.border_radius: 8.0
                                            Label{ padding: 0 text: "ВКЛ" draw_text.color: #x08080a draw_text.text_style: theme.font_bold{font_size: 12.0} }
                                        }
                                    }
                                }

                                RoundedView{
                                    width: Fill height: Fit
                                    margin: Inset{left: 16 right: 16 top: 0 bottom: 12}
                                    padding: Inset{left: 14 right: 14 top: 14 bottom: 14}
                                    flow: Down spacing: 10
                                    draw_bg.color: #x111116
                                    draw_bg.border_radius: 7.0
                                    draw_bg.border_size: 1.0
                                    draw_bg.border_color: #x1e1e26

                                    View{
                                        width: Fill height: Fit
                                        flow: Right spacing: 8
                                        btn_dj_style := SubtleBtn{ width: Fill height: 34 label.text: "Авто" }
                                        btn_dj_mode := SubtleBtn{ width: Fill height: 34 label.text: "Туса" }
                                        btn_dj_bpm := SubtleBtn{ width: Fit height: 34 label.text: "BPM" }
                                    }

                                    View{
                                        width: Fill height: Fit
                                        flow: Right spacing: 8
                                        btn_dj_mix_now := AccentBtn{ width: Fill height: 38 label.text: "Свести" }
                                        btn_queue_ai := VioletBtn{ width: Fill height: 38 label.text: "+AI треки" }
                                        btn_queue_clear := SubtleBtn{ width: Fit height: 38 label.text: "Очистить" }
                                    }

                                    dj_status_label := Label{
                                        width: Fill padding: 0
                                        max_lines: 2 text_overflow: Ellipsis
                                        text: "Готов к бесшовному сведению"
                                        draw_text.color: #x8a8a96
                                        draw_text.text_style: theme.font_regular{font_size: 12.0}
                                    }
                                }

                                queue_count_label := Label{
                                    padding: Inset{left: 16 right: 16 top: 0 bottom: 8}
                                    text: "В очереди"
                                    draw_text.color: #x8a8a96
                                    draw_text.text_style: theme.font_bold{font_size: 13.0}
                                }

                                queue_list := mod.widgets.QueueList{}
                            }

                            // --- TAB 4: SETTINGS (UNCLIPPED INNER WRAPPER + CRISP 14pt CARDS) ---
                            page_settings := ScrollYView{
                                visible: false
                                width: Fill height: Fill
                                flow: Down spacing: 0

                                View{
                                    width: Fill height: Fit
                                    flow: Down spacing: 14
                                    padding: Inset{left: 16 right: 16 top: 18 bottom: 28}

                                    Label{
                                        padding: 0
                                        text: "Настройки"
                                        draw_text.color: #xffffff
                                        draw_text.text_style: theme.font_bold{font_size: 26.0}
                                    }

                                    // Account Card
                                    RoundedView{
                                        width: Fill height: Fit
                                        padding: Inset{left: 16 right: 14 top: 14 bottom: 14}
                                        flow: Right spacing: 10
                                        align: Align{y: 0.5}
                                        draw_bg.color: #x111116
                                        draw_bg.border_radius: 7.0
                                        draw_bg.border_size: 1.0
                                        draw_bg.border_color: #x1e1e26

                                        View{
                                            width: Fill height: Fit
                                            flow: Down spacing: 3
                                            Label{
                                                padding: 0
                                                text: "Аккаунт Яндекс"
                                                draw_text.color: #x8a8a96
                                                draw_text.text_style: theme.font_regular{font_size: 11.5}
                                            }
                                            account_label := Label{
                                                width: Fill padding: 0
                                                max_lines: 1 text_overflow: Ellipsis
                                                text: "Загрузка..."
                                                draw_text.color: #xffffff
                                                draw_text.text_style: theme.font_bold{font_size: 15.0}
                                            }
                                        }
                                        btn_account_action := SubtleBtn{ height: 34 label.text: "Выйти" }
                                    }

                                    // Audio Quality & Normalization Card
                                    RoundedView{
                                        width: Fill height: Fit
                                        padding: Inset{left: 16 right: 16 top: 14 bottom: 14}
                                        flow: Down spacing: 11
                                        draw_bg.color: #x111116
                                        draw_bg.border_radius: 7.0
                                        draw_bg.border_size: 1.0
                                        draw_bg.border_color: #x1e1e26

                                        quality_status := Label{
                                            padding: 0
                                            text: "Звук: FLAC (Lossless)"
                                            draw_text.color: #xffffff
                                            draw_text.text_style: theme.font_bold{font_size: 14.5}
                                        }
                                        View{
                                            width: Fill height: Fit
                                            flow: Right spacing: 8
                                            btn_q_lossless := SegBtn{ idle.lbl.text: "FLAC" active.lbl.text: "FLAC" }
                                            btn_q_high := SegBtn{ idle.lbl.text: "320 kbps" active.lbl.text: "320 kbps" }
                                            btn_q_normal := SegBtn{ idle.lbl.text: "192 kbps" active.lbl.text: "192 kbps" }
                                        }
                                        SolidView{ width: Fill height: 1 draw_bg.color: #x1c1c24 }
                                        btn_norm_toggle := View{
                                            width: Fill height: 36
                                            flow: Right spacing: 8
                                            align: Align{y: 0.5}
                                            show_bg: true
                                            cursor: MouseCursor.Hand
                                            draw_bg.color: #x00000000
                                            Label{
                                                width: Fill padding: 0
                                                text: "Нормализация громкости R128"
                                                draw_text.color: #xe4e4ec
                                                draw_text.text_style: theme.font_regular{font_size: 13.5}
                                            }
                                            norm_badge_on := RoundedView{
                                                visible: true
                                                width: Fit height: 24
                                                padding: Inset{left: 10 right: 10}
                                                align: Center
                                                draw_bg.color: #xffcc00
                                                draw_bg.border_radius: 6.0
                                                Label{ padding: 0 text: "ВКЛ" draw_text.color: #x08080a draw_text.text_style: theme.font_bold{font_size: 11.0} }
                                            }
                                            norm_badge_off := RoundedView{
                                                visible: false
                                                width: Fit height: 24
                                                padding: Inset{left: 10 right: 10}
                                                align: Center
                                                draw_bg.color: #x1c1c24
                                                draw_bg.border_radius: 6.0
                                                Label{ padding: 0 text: "ВЫКЛ" draw_text.color: #x8a8a96 draw_text.text_style: theme.font_bold{font_size: 11.0} }
                                            }
                                        }
                                    }

                                    // 32-Band Equalizer Card
                                    RoundedView{
                                        width: Fill height: Fit
                                        padding: Inset{left: 16 right: 16 top: 14 bottom: 14}
                                        flow: Down spacing: 10
                                        draw_bg.color: #x111116
                                        draw_bg.border_radius: 7.0
                                        draw_bg.border_size: 1.0
                                        draw_bg.border_color: #x1e1e26

                                        eq_status := Label{
                                            padding: 0
                                            text: "32-полосный эквалайзер: Ровно"
                                            draw_text.color: #xffffff
                                            draw_text.text_style: theme.font_bold{font_size: 14.5}
                                        }
                                        View{
                                            width: Fill height: Fit
                                            flow: Right spacing: 8
                                            btn_eq_flat := SegBtn{ idle.lbl.text: "Ровно" active.lbl.text: "Ровно" }
                                            btn_eq_bass := SegBtn{ idle.lbl.text: "Басс" active.lbl.text: "Басс" }
                                            btn_eq_club := SegBtn{ idle.lbl.text: "Клуб" active.lbl.text: "Клуб" }
                                        }
                                        View{
                                            width: Fill height: Fit
                                            flow: Right spacing: 8
                                            btn_eq_vocal := SegBtn{ idle.lbl.text: "Вокал" active.lbl.text: "Вокал" }
                                            btn_eq_rock := SegBtn{ idle.lbl.text: "Рок" active.lbl.text: "Рок" }
                                            btn_eq_night := SegBtn{ idle.lbl.text: "Ночь" active.lbl.text: "Ночь" }
                                        }
                                    }

                                    // Android Auto & Native Engine Status Card
                                    RoundedView{
                                        width: Fill height: Fit
                                        padding: Inset{left: 16 right: 16 top: 14 bottom: 14}
                                        flow: Down spacing: 4
                                        draw_bg.color: #x0d1714
                                        draw_bg.border_radius: 7.0
                                        draw_bg.border_size: 1.0
                                        draw_bg.border_color: #x193028

                                        Label{
                                            padding: 0
                                            text: "Android Auto активен"
                                            draw_text.color: #x4ade80
                                            draw_text.text_style: theme.font_bold{font_size: 14.0}
                                        }
                                        Label{
                                            width: Fill padding: 0
                                            text: "MediaBrowserService · MediaSession · AAudio/Oboe · Rust GPU"
                                            draw_text.color: #x7ba898
                                            draw_text.text_style: theme.font_regular{font_size: 12.0}
                                        }
                                    }
                                }
                            }
                        }

                        // ===== FLOATING MINI-PLAYER + HAIRLINE PROGRESS =====
                        mini_player := RoundedView{
                            visible: false
                            width: Fill height: 62
                            margin: Inset{left: 10 right: 10 top: 4 bottom: 6}
                            flow: Down spacing: 0
                            draw_bg.color: #x16161e
                            draw_bg.border_radius: 7.0
                            draw_bg.border_size: 1.0
                            draw_bg.border_color: #x262632

                            View{
                                width: Fill height: 60
                                padding: Inset{left: 9 right: 6}
                                flow: Right spacing: 10
                                align: Align{y: 0.5}

                                mini_open_hit := View{
                                    width: Fill height: Fill
                                    flow: Right spacing: 10
                                    align: Align{y: 0.5}
                                    show_bg: true
                                    cursor: MouseCursor.Hand
                                    draw_bg.color: #x00000000

                                    RoundedView{
                                        width: 42 height: 42
                                        draw_bg.color: #x20202a
                                        draw_bg.border_radius: 3.5
                                        mini_cover := Image{
                                            width: 42 height: 42
                                            fit: ImageFit.CropToFill
                                            draw_bg.border_radius: 3.5
                                        }
                                    }
                                    View{
                                        width: Fill height: Fit
                                        flow: Down spacing: 2
                                        mini_title := Label{
                                            width: Fill padding: 0
                                            max_lines: 1 text_overflow: Ellipsis
                                            text: ""
                                            draw_text.color: #xffffff
                                            draw_text.text_style: theme.font_bold{font_size: 13.5}
                                        }
                                        mini_artist := Label{
                                            width: Fill padding: 0
                                            max_lines: 1 text_overflow: Ellipsis
                                            text: ""
                                            draw_text.color: #x8e8e9a
                                            draw_text.text_style: theme.font_regular{font_size: 11.5}
                                        }
                                    }
                                }

                                btn_mini_like := View{
                                    width: 36 height: 36
                                    align: Center
                                    show_bg: true
                                    cursor: MouseCursor.Hand
                                    draw_bg.color: #x00000000
                                    mini_heart_off := View{ visible: true width: Fit height: Fit IconHeartOutline{} }
                                    mini_heart_on := View{ visible: false width: Fit height: Fit IconHeartFilled{} }
                                }
                                btn_mini_play := View{
                                    width: 36 height: 36
                                    align: Center
                                    show_bg: true
                                    cursor: MouseCursor.Hand
                                    draw_bg.color: #x00000000
                                    mini_ico_play := View{ visible: true width: Fit height: Fit IconPlayWhite{} }
                                    mini_ico_pause := View{ visible: false width: Fit height: Fit IconPauseWhite{} }
                                }
                                btn_mini_next := View{
                                    width: 34 height: 36
                                    align: Center
                                    show_bg: true
                                    cursor: MouseCursor.Hand
                                    draw_bg.color: #x00000000
                                    IconNext{}
                                }
                            }

                            View{
                                width: Fill height: 2
                                padding: Inset{left: 10 right: 10}
                                mini_progress := ProgressLine{}
                            }
                        }

                        // Thin 1px hairline above bottom bar
                        SolidView{ width: Fill height: 1 draw_bg.color: #x15151d }

                        // ===== CLEAN VECTOR BOTTOM TAB BAR =====
                        bottom_nav := SolidView{
                            width: Fill height: 58
                            padding: Inset{left: 4 right: 4 top: 2 bottom: 2}
                            flow: Right spacing: 0
                            align: Align{y: 0.5}
                            draw_bg.color: #x08080b

                            nav_home := TabItem{
                                ico_off := View{ visible: false width: Fit height: Fit IconHomeOff{} }
                                ico_on := View{ visible: true width: Fit height: Fit IconHomeOn{} }
                                lbl_off := Label{ visible: false padding: 0 text: "Главная" draw_text.color: #x767682 draw_text.text_style: theme.font_regular{font_size: 10.0} }
                                lbl_on := Label{ visible: true padding: 0 text: "Главная" draw_text.color: #xffffff draw_text.text_style: theme.font_bold{font_size: 10.0} }
                            }
                            nav_search := TabItem{
                                ico_off := View{ visible: true width: Fit height: Fit IconSearchOff{} }
                                ico_on := View{ visible: false width: Fit height: Fit IconSearchOn{} }
                                lbl_off := Label{ visible: true padding: 0 text: "Поиск" draw_text.color: #x767682 draw_text.text_style: theme.font_regular{font_size: 10.0} }
                                lbl_on := Label{ visible: false padding: 0 text: "Поиск" draw_text.color: #xffffff draw_text.text_style: theme.font_bold{font_size: 10.0} }
                            }
                            nav_library := TabItem{
                                ico_off := View{ visible: true width: Fit height: Fit IconLibraryOff{} }
                                ico_on := View{ visible: false width: Fit height: Fit IconLibraryOn{} }
                                lbl_off := Label{ visible: true padding: 0 text: "Медиатека" draw_text.color: #x767682 draw_text.text_style: theme.font_regular{font_size: 10.0} }
                                lbl_on := Label{ visible: false padding: 0 text: "Медиатека" draw_text.color: #xffffff draw_text.text_style: theme.font_bold{font_size: 10.0} }
                            }
                            nav_queue := TabItem{
                                ico_off := View{ visible: true width: Fit height: Fit IconDjOff{} }
                                ico_on := View{ visible: false width: Fit height: Fit IconDjOn{} }
                                lbl_off := Label{ visible: true padding: 0 text: "AI DJ" draw_text.color: #x767682 draw_text.text_style: theme.font_regular{font_size: 10.0} }
                                lbl_on := Label{ visible: false padding: 0 text: "AI DJ" draw_text.color: #xffffff draw_text.text_style: theme.font_bold{font_size: 10.0} }
                            }
                            nav_settings := TabItem{
                                ico_off := View{ visible: true width: Fit height: Fit IconSlidersOff{} }
                                ico_on := View{ visible: false width: Fit height: Fit IconSlidersOn{} }
                                lbl_off := Label{ visible: true padding: 0 text: "Настройки" draw_text.color: #x767682 draw_text.text_style: theme.font_regular{font_size: 10.0} }
                                lbl_on := Label{ visible: false padding: 0 text: "Настройки" draw_text.color: #xffffff draw_text.text_style: theme.font_bold{font_size: 10.0} }
                            }
                        }
                    }

                    // ===== FULLSCREEN NOW PLAYING + APPLE MUSIC KARAOKE =====
                    now_playing_overlay := View{
                        visible: false
                        width: Fill height: Fill
                        flow: Down spacing: 14
                        show_bg: true
                        draw_bg +: {
                            pixel: fn() {
                                let uv = self.pos
                                let d = length((uv - vec2(0.5, 0.28)) * vec2(1.0, 1.25))
                                let glow = exp(-d * d * 2.4)
                                let base = vec3(0.025, 0.025, 0.036)
                                let warm = vec3(0.22, 0.13, 0.09)
                                let col = base + warm * glow
                                return vec4(col.x, col.y, col.z, 1.0)
                            }
                        }
                        padding: Inset{
                            top: mod.widgets.SAFE_INSET_PAD_TOP + 12.0
                            right: mod.widgets.SAFE_INSET_PAD_RIGHT + 22.0
                            bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 22.0
                            left: mod.widgets.SAFE_INSET_PAD_LEFT + 22.0
                        }

                        // Subtle drag handle
                        View{
                            width: Fill height: Fit
                            align: Center
                            RoundedView{ width: 38 height: 4 draw_bg.color: #x3c3c48 draw_bg.border_radius: 1.0 }
                        }

                        // Top bar: Close · Quality Pill · Lyrics Toggle
                        View{
                            width: Fill height: 36
                            flow: Right spacing: 8
                            align: Align{y: 0.5}
                            btn_np_close := View{
                                width: 36 height: 36
                                align: Center
                                show_bg: true
                                cursor: MouseCursor.Hand
                                draw_bg.color: #x00000000
                                IconChevronDown{}
                            }
                            Filler{}
                            RoundedView{
                                width: Fit height: 24
                                padding: Inset{left: 11 right: 11}
                                align: Center
                                draw_bg.color: #x1d1d26
                                draw_bg.border_radius: 6.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #x2c2c38
                                np_quality_label := Label{
                                    padding: 0
                                    text: "FLAC"
                                    draw_text.color: #xe4e4ec
                                    draw_text.text_style: theme.font_bold{font_size: 10.5}
                                }
                            }
                            Filler{}
                            btn_np_lyrics := View{
                                width: 36 height: 36
                                align: Center
                                show_bg: true
                                cursor: MouseCursor.Hand
                                draw_bg.color: #x00000000
                                np_lyrics_off := View{ visible: true width: Fit height: Fit IconLyricsOff{} }
                                np_lyrics_on := View{ visible: false width: Fit height: Fit IconLyricsOn{} }
                            }
                        }

                        // Center stage: 304x304 Rounded Cover Art OR Karaoke Lyrics
                        View{
                            width: Fill height: Fill
                            flow: Overlay
                            align: Center

                            np_cover_stage := RoundedView{
                                visible: true
                                width: 304 height: 304
                                draw_bg.color: #x14141b
                                draw_bg.border_radius: 7.0
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #x262632
                                np_cover := Image{
                                    width: 304 height: 304
                                    fit: ImageFit.CropToFill
                                    draw_bg.border_radius: 7.0
                                }
                            }

                            np_lyrics_stage := View{
                                visible: false
                                width: Fill height: Fill
                                lyrics_list := mod.widgets.LyricsList{}
                            }
                        }

                        // Track Title + Artist + Heart
                        View{
                            width: Fill height: Fit
                            flow: Right spacing: 12
                            align: Align{y: 0.5}
                            View{
                                width: Fill height: Fit
                                flow: Down spacing: 4
                                np_title := Label{
                                    width: Fill padding: 0
                                    max_lines: 1 text_overflow: Ellipsis
                                    text: ""
                                    draw_text.color: #xffffff
                                    draw_text.text_style: theme.font_bold{font_size: 20.5}
                                }
                                np_artist := Label{
                                    width: Fill padding: 0
                                    max_lines: 1 text_overflow: Ellipsis
                                    text: ""
                                    draw_text.color: #x9898a6
                                    draw_text.text_style: theme.font_regular{font_size: 14.5}
                                }
                            }
                            btn_np_like := View{
                                width: 42 height: 42
                                align: Center
                                show_bg: true
                                cursor: MouseCursor.Hand
                                draw_bg.color: #x00000000
                                np_heart_off := View{ visible: true width: Fit height: Fit IconHeartOutline{} }
                                np_heart_on := View{ visible: false width: Fit height: Fit IconHeartFilled{} }
                            }
                        }

                        // Sleek GPU SeekBar + Timestamps
                        View{
                            width: Fill height: Fit
                            flow: Down spacing: 4
                            np_seek := SeekBar{}
                            View{
                                width: Fill height: Fit
                                padding: Inset{left: 6 right: 6}
                                flow: Right
                                np_pos_label := Label{ padding: 0 text: "0:00" draw_text.color: #x8a8a96 draw_text.text_style: theme.font_regular{font_size: 11.5} }
                                Filler{}
                                np_dur_label := Label{ padding: 0 text: "0:00" draw_text.color: #x8a8a96 draw_text.text_style: theme.font_regular{font_size: 11.5} }
                            }
                        }

                        // Main Transport Controls
                        View{
                            width: Fill height: 68
                            flow: Right spacing: 0
                            align: Align{y: 0.5}

                            btn_np_shuffle := View{
                                width: Fill height: 46
                                align: Center
                                show_bg: true
                                cursor: MouseCursor.Hand
                                draw_bg.color: #x00000000
                                np_shuf_off := View{ visible: true width: Fit height: Fit IconShuffleOff{} }
                                np_shuf_on := View{ visible: false width: Fit height: Fit IconShuffleOn{} }
                            }
                            btn_np_prev := View{
                                width: Fill height: 50
                                align: Center
                                show_bg: true
                                cursor: MouseCursor.Hand
                                draw_bg.color: #x00000000
                                IconPrev{}
                            }
                            btn_np_play := RoundedView{
                                width: 64 height: 64
                                align: Center
                                cursor: MouseCursor.Hand
                                draw_bg.color: #xffffff
                                draw_bg.border_radius: 16.0
                                np_ico_play := View{ visible: true width: Fit height: Fit IconPlayDark{} }
                                np_ico_pause := View{ visible: false width: Fit height: Fit IconPauseDark{} }
                            }
                            btn_np_next := View{
                                width: Fill height: 50
                                align: Center
                                show_bg: true
                                cursor: MouseCursor.Hand
                                draw_bg.color: #x00000000
                                IconNext{}
                            }
                            btn_np_repeat := View{
                                width: Fill height: 46
                                align: Center
                                show_bg: true
                                cursor: MouseCursor.Hand
                                draw_bg.color: #x00000000
                                np_rep_off := View{ visible: true width: Fit height: Fit IconRepeatOff{} }
                                np_rep_on := View{ visible: false width: Fit height: Fit IconRepeatOn{} }
                            }
                        }

                        // Bottom Quick Actions
                        View{
                            width: Fill height: Fit
                            flow: Right spacing: 10
                            btn_np_dj_now := GoldBtn{ width: Fill height: 38 label.text: "Свести следующий · AI DJ" }
                            btn_np_offline := SubtleBtn{ width: Fit height: 38 label.text: "Офлайн" }
                        }
                    }

                    // ===== CLEAN MINIMAL AUTH OVERLAY =====
                    auth_overlay := SolidView{
                        visible: false
                        width: Fill height: Fill
                        flow: Down spacing: 16
                        align: Center
                        draw_bg.color: #x050507
                        padding: Inset{left: 22 right: 22 top: 48 bottom: 32}

                        RoundedView{
                            width: Fill height: Fit
                            padding: Inset{left: 20 right: 20 top: 24 bottom: 24}
                            flow: Down spacing: 14
                            draw_bg.color: #x111116
                            draw_bg.border_radius: 8.5
                            draw_bg.border_size: 1.0
                            draw_bg.border_color: #x22222c

                            Label{
                                padding: 0
                                text: "Яндекс Музыка"
                                draw_text.color: #xffffff
                                draw_text.text_style: theme.font_bold{font_size: 24.0}
                            }
                            Label{
                                width: Fill padding: 0
                                text: "Откройте Яндекс OAuth, скопируйте токен или URL после входа и вставьте ниже."
                                draw_text.color: #x8e8e9a
                                draw_text.text_style: theme.font_regular{font_size: 13.0}
                            }
                            btn_open_oauth := SubtleBtn{ width: Fill height: 42 label.text: "Открыть Яндекс OAuth" }
                            RoundedView{
                                width: Fill height: 44
                                padding: Inset{left: 12 right: 12}
                                align: Align{y: 0.5}
                                draw_bg.color: #x09090d
                                draw_bg.border_radius: 5.5
                                draw_bg.border_size: 1.0
                                draw_bg.border_color: #x22222c
                                token_input := TextInput{
                                    width: Fill height: 36
                                    padding: Inset{left: 2 right: 2 top: 8 bottom: 0}
                                    empty_text: "Вставьте y0_... токен или URL"
                                    return_key_type: Done
                                    draw_bg +: {
                                        border_size: 0.0
                                        color: #x00000000
                                        color_focus: #x00000000
                                        color_empty: #x00000000
                                        border_color: #x00000000
                                        border_color_focus: #x00000000
                                        border_color_empty: #x00000000
                                    }
                                    draw_text +: {
                                        color: #xffffff
                                        color_focus: #xffffff
                                        color_empty: #x686872
                                    }
                                    draw_cursor +: { color: #xffcc00 }
                                }
                            }
                            btn_login := AccentBtn{ width: Fill height: 44 label.text: "Войти" }
                            auth_error := Label{
                                width: Fill padding: 0
                                text: ""
                                draw_text.color: #xff453a
                                draw_text.text_style: theme.font_regular{font_size: 12.5}
                            }
                        }
                    }
                }
            }
        }
    }
    app
}

// ===== LIVE 120 FPS ANIMATED WAVE ORB WIDGET =====
#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawWaveOrb {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    time: f32,
    #[live]
    active: f32,
}

#[derive(Script, ScriptHook, Widget)]
pub struct WaveOrb {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawWaveOrb,
    #[rust]
    next_frame: NextFrame,
    #[rust]
    area: Area,
}

impl Widget for WaveOrb {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        if let Event::NextFrame(ne) = event {
            if ne.set.contains(&self.next_frame) {
                self.draw_bg.time = ne.time as f32;
                let playing = runtime::get_core()
                    .map(|c| c.state.read().is_playing)
                    .unwrap_or(false);
                let target = if playing { 1.0 } else { 0.0 };
                self.draw_bg.active += (target - self.draw_bg.active) * 0.08;
                self.area.redraw(cx);
                self.next_frame = cx.new_next_frame();
            }
        }
        if matches!(event, Event::Startup) {
            self.next_frame = cx.new_next_frame();
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        self.draw_bg.draw_abs(cx, rect);
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

// ===== HAIRLINE MINI-PLAYER PROGRESS LINE WIDGET =====
#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawProgressLine {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    progress: f32,
}

#[derive(Script, ScriptHook, Widget)]
pub struct ProgressLine {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawProgressLine,
    #[rust]
    area: Area,
}

impl Widget for ProgressLine {
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        self.draw_bg.progress = LISTS.read().progress_frac;
        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        self.draw_bg.draw_abs(cx, rect);
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

// ===== CUSTOM GPU SLIM SEEKBAR WIDGET =====
#[derive(Clone, Debug, Default)]
pub enum SeekBarAction {
    #[default]
    None,
    Seeked(f64),
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawSeekBar {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    progress: f32,
    #[live]
    dragging: f32,
}

#[derive(Script, ScriptHook, Widget)]
pub struct SeekBar {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawSeekBar,
    #[rust]
    area: Area,
    #[rust]
    dragging: bool,
}

impl SeekBar {
    fn frac_from_abs(&self, cx: &Cx, abs_x: f64) -> f32 {
        let rect = self.area.rect(cx);
        let pad = 7.0;
        let track_w = (rect.size.x - pad * 2.0).max(1.0);
        ((abs_x - rect.pos.x - pad) / track_w).clamp(0.0, 1.0) as f32
    }
}

impl Widget for SeekBar {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        match event.hits(cx, self.area) {
            Hit::FingerDown(fe) => {
                self.dragging = true;
                let frac = self.frac_from_abs(cx, fe.abs.x);
                {
                    let mut l = LISTS.write();
                    l.seek_dragging = true;
                    l.seek_preview_frac = frac;
                }
                self.draw_bg.progress = frac;
                self.draw_bg.dragging = 1.0;
                self.area.redraw(cx);
            }
            Hit::FingerMove(fe) if self.dragging => {
                let frac = self.frac_from_abs(cx, fe.abs.x);
                LISTS.write().seek_preview_frac = frac;
                self.draw_bg.progress = frac;
                self.area.redraw(cx);
            }
            Hit::FingerUp(fe) if self.dragging => {
                self.dragging = false;
                let frac = self.frac_from_abs(cx, fe.abs.x);
                {
                    let mut l = LISTS.write();
                    l.seek_dragging = false;
                    l.progress_frac = frac;
                    l.seek_preview_frac = frac;
                }
                self.draw_bg.progress = frac;
                self.draw_bg.dragging = 0.0;
                self.area.redraw(cx);
                cx.widget_action(self.uid, SeekBarAction::Seeked(frac as f64));
            }
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        {
            let l = LISTS.read();
            self.draw_bg.progress = if l.seek_dragging {
                l.seek_preview_frac
            } else {
                l.progress_frac
            };
            self.draw_bg.dragging = if l.seek_dragging { 1.0 } else { 0.0 };
        }
        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        self.draw_bg.draw_abs(cx, rect);
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

fn tapped(view: ViewRef, actions: &Actions) -> bool {
    view.finger_up(actions)
        .map(|fe| fe.is_over && fe.was_tap())
        .unwrap_or(false)
}

fn set_seg_active(ui: &WidgetRef, cx: &mut Cx, id: &[LiveId], active: bool) {
    let seg = ui.view(cx, id);
    seg.view(cx, ids!(idle)).set_visible(cx, !active);
    seg.view(cx, ids!(active)).set_visible(cx, active);
}

fn set_tab_visual(ui: &WidgetRef, cx: &mut Cx, id: &[LiveId], active: bool) {
    let tab = ui.view(cx, id);
    tab.view(cx, ids!(dot)).set_visible(cx, active);
    tab.view(cx, ids!(ico_off)).set_visible(cx, !active);
    tab.view(cx, ids!(ico_on)).set_visible(cx, active);
    tab.label(cx, ids!(lbl_off)).set_visible(cx, !active);
    tab.label(cx, ids!(lbl_on)).set_visible(cx, active);
}

fn draw_shelf(
    view: &mut View,
    cx: &mut Cx2d,
    scope: &mut Scope,
    walk: Walk,
    cards: &[CardEntry],
) -> DrawStep {
    while let Some(step) = view.draw_walk(cx, scope, walk).step() {
        if let Some(mut list) = step.as_portal_list().borrow_mut() {
            list.set_item_range(cx, 0, cards.len());
            while let Some(item_id) = list.next_visible_item(cx) {
                let Some(card) = cards.get(item_id) else {
                    continue;
                };
                let item = list.item(cx, item_id, id!(Card));
                item.label(cx, ids!(title)).set_text(cx, &card.title);
                item.label(cx, ids!(subtitle)).set_text(cx, &card.subtitle);
                if let Some(ref p) = card.cover_path {
                    let _ = item
                        .image(cx, ids!(art_wrap.art))
                        .load_image_file_by_path_async(cx, p);
                }
                item.draw_all_unscoped(cx);
            }
        }
    }
    DrawStep::done()
}

fn draw_flat_list(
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
                    if item_id != 0 {
                        continue;
                    }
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
                    let tmpl = if entry.is_active {
                        id!(ActiveItem)
                    } else {
                        id!(Item)
                    };
                    let item = list.item(cx, item_id, tmpl);
                    item.label(cx, ids!(info.title)).set_text(cx, &entry.title);
                    item.label(cx, ids!(info.subtitle))
                        .set_text(cx, &entry.subtitle);
                    if !entry.is_active {
                        item.view(cx, ids!(ai_badge)).set_visible(cx, entry.is_ai);
                        item.label(cx, ids!(meta)).set_text(cx, &entry.meta);
                    }
                    item.view(cx, ids!(like_hit))
                        .set_visible(cx, entry.can_like);
                    item.view(cx, ids!(like_hit.heart_off))
                        .set_visible(cx, !entry.is_liked);
                    item.view(cx, ids!(like_hit.heart_on))
                        .set_visible(cx, entry.is_liked);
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
struct EditorialCarousel {
    #[deref]
    view: View,
}

impl Widget for EditorialCarousel {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let cards = LISTS.read().editorial_cards.clone();
        draw_shelf(&mut self.view, cx, scope, walk, &cards)
    }
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }
}

#[derive(Script, ScriptHook, Widget)]
struct PlaylistsCarousel {
    #[deref]
    view: View,
}

impl Widget for PlaylistsCarousel {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let cards = LISTS.read().playlist_cards.clone();
        draw_shelf(&mut self.view, cx, scope, walk, &cards)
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
        draw_flat_list(
            &mut self.view,
            cx,
            scope,
            walk,
            &entries,
            "Введите запрос для поиска",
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
        draw_flat_list(&mut self.view, cx, scope, walk, &entries, "Список пуст")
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
        draw_flat_list(
            &mut self.view,
            cx,
            scope,
            walk,
            &entries,
            "Очередь пуста — запустите Мою волну",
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
                        if item_id != 0 {
                            continue;
                        }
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
    wave_tune_open: bool,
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

        set_tab_visual(&self.ui, cx, ids!(nav_home), tab == MobileTab::Home);
        set_tab_visual(&self.ui, cx, ids!(nav_search), tab == MobileTab::Search);
        set_tab_visual(&self.ui, cx, ids!(nav_library), tab == MobileTab::Library);
        set_tab_visual(&self.ui, cx, ids!(nav_queue), tab == MobileTab::Queue);
        set_tab_visual(
            &self.ui,
            cx,
            ids!(nav_settings),
            tab == MobileTab::Settings,
        );

        self.rebuild_lists();
        self.sync_ui(cx);
    }

    fn show_toast(&mut self, cx: &mut Cx, msg: &str) {
        self.toast_ticks = 16;
        self.ui.label(cx, ids!(toast_label)).set_text(cx, msg);
        self.ui.view(cx, ids!(toast_bar)).set_visible(cx, true);
        self.ui.redraw(cx);
    }

    fn rebuild_lists(&self) {
        let Some(core) = runtime::get_core() else {
            return;
        };
        let _rt_guard = runtime::tokio_rt().enter();
        let mut pending_covers: Vec<String> = Vec::new();
        {
            let st = core.state.read();
            let mut lists = LISTS.write();
            lists.liked_ids = st.liked_ids.clone();
            lists.current_track_id = st.current_track.as_ref().map(|t| t.id.clone());

            let mut cover_for = |lists: &MobileListsState, url: Option<String>| -> Option<PathBuf> {
                let u = url?;
                if let Some(p) = lists.cover_paths.get(&u) {
                    return Some(p.clone());
                }
                pending_covers.push(u);
                None
            };

            // 1a. Editorial Shelf ("Собираем для вас")
            let mut editorial = Vec::new();
            let mut seen_ed = HashSet::new();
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
                            if seen_ed.insert((pl.owner_uid(), pl.kind)) {
                                editorial.push(CardEntry {
                                    title: pl.title.clone(),
                                    subtitle: format!("{} треков", pl.track_count),
                                    cover_path: cover_for(&lists, pl.cover_url(400)),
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
            }
            for p in &st.settings.wave_presets {
                editorial.push(CardEntry {
                    title: p.name.clone(),
                    subtitle: "Пресет волны".into(),
                    cover_path: cover_for(&lists, p.cover_url.clone()),
                    action: EntryAction::WavePreset {
                        seeds: p.seeds.clone(),
                        title: p.name.clone(),
                    },
                });
            }
            lists.editorial_cards = editorial;

            // 1b. Personal Playlists Shelf
            let mut pls = Vec::new();
            for pl in &st.playlists {
                pls.push(CardEntry {
                    title: pl.title.clone(),
                    subtitle: format!("{} треков", pl.track_count),
                    cover_path: cover_for(&lists, pl.cover_url(400)),
                    action: EntryAction::OpenPlaylist {
                        owner_uid: pl.owner_uid(),
                        kind: pl.kind,
                        title: pl.title.clone(),
                    },
                });
            }
            lists.playlist_cards = pls;

            // 2. Search list
            let mut search = Vec::new();
            if let Some(ref resp) = lists.search_resp {
                if let Some(ref trs) = resp.tracks {
                    let all_tracks = Arc::new(trs.results.clone());
                    for (i, t) in trs.results.iter().enumerate() {
                        search.push(ListEntry {
                            title: t.display_title(),
                            subtitle: t.artist_names(),
                            meta: fmt_time(t.duration_secs()),
                            is_ai: false,
                            cover_path: cover_for(&lists, t.cover_url(200)),
                            is_active: lists.current_track_id.as_deref() == Some(t.id.as_str()),
                            is_liked: st.liked_ids.contains(&t.id),
                            can_like: true,
                            action: EntryAction::PlayTrackInList {
                                tracks: Arc::clone(&all_tracks),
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
                            meta: String::new(),
                            is_ai: false,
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

            // 3. Library list (Arc-shared — O(N) memory!)
            let mut lib = Vec::new();
            if let Some((_, ref pl_tracks)) = lists.opened_playlist {
                let all_tracks = Arc::new(pl_tracks.clone());
                for (i, t) in pl_tracks.iter().enumerate() {
                    lib.push(ListEntry {
                        title: t.display_title(),
                        subtitle: t.artist_names(),
                        meta: fmt_time(t.duration_secs()),
                        is_ai: false,
                        cover_path: cover_for(&lists, t.cover_url(200)),
                        is_active: lists.current_track_id.as_deref() == Some(t.id.as_str()),
                        is_liked: st.liked_ids.contains(&t.id),
                        can_like: true,
                        action: EntryAction::PlayTrackInList {
                            tracks: Arc::clone(&all_tracks),
                            index: i,
                        },
                    });
                }
            } else {
                match self.active_lib_sub() {
                    LibrarySubTab::Likes => {
                        let all_tracks = Arc::new(st.liked_tracks.clone());
                        for (i, t) in st.liked_tracks.iter().enumerate() {
                            lib.push(ListEntry {
                                title: t.display_title(),
                                subtitle: t.artist_names(),
                                meta: fmt_time(t.duration_secs()),
                                is_ai: false,
                                cover_path: cover_for(&lists, t.cover_url(200)),
                                is_active: lists.current_track_id.as_deref()
                                    == Some(t.id.as_str()),
                                is_liked: true,
                                can_like: true,
                                action: EntryAction::PlayTrackInList {
                                    tracks: Arc::clone(&all_tracks),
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
                                meta: String::new(),
                                is_ai: false,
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
                        let all_tracks = Arc::new(
                            st.offline_tracks
                                .iter()
                                .map(|(t, _)| t.clone())
                                .collect::<Vec<_>>(),
                        );
                        for (i, (t, sz)) in st.offline_tracks.iter().enumerate() {
                            let mb = *sz as f64 / (1024.0 * 1024.0);
                            lib.push(ListEntry {
                                title: t.display_title(),
                                subtitle: t.artist_names(),
                                meta: format!("{mb:.1} МБ"),
                                is_ai: false,
                                cover_path: cover_for(&lists, t.cover_url(200)),
                                is_active: lists.current_track_id.as_deref()
                                    == Some(t.id.as_str()),
                                is_liked: st.liked_ids.contains(&t.id),
                                can_like: true,
                                action: EntryAction::PlayTrackInList {
                                    tracks: Arc::clone(&all_tracks),
                                    index: i,
                                },
                            });
                        }
                    }
                    LibrarySubTab::History => {
                        let all_tracks = Arc::new(st.history_tracks.clone());
                        for (i, t) in st.history_tracks.iter().enumerate() {
                            lib.push(ListEntry {
                                title: t.display_title(),
                                subtitle: t.artist_names(),
                                meta: fmt_time(t.duration_secs()),
                                is_ai: false,
                                cover_path: cover_for(&lists, t.cover_url(200)),
                                is_active: lists.current_track_id.as_deref()
                                    == Some(t.id.as_str()),
                                is_liked: st.liked_ids.contains(&t.id),
                                can_like: true,
                                action: EntryAction::PlayTrackInList {
                                    tracks: Arc::clone(&all_tracks),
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
                let is_ai = st.ai_injected_ids.contains(&t.id);
                queue.push(ListEntry {
                    title: t.display_title(),
                    subtitle: t.artist_names(),
                    meta: fmt_time(t.duration_secs()),
                    is_ai,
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
        // Request covers AFTER dropping `core.state` and `LISTS` locks
        for u in pending_covers {
            core.request_cover(u);
        }
    }

    fn sync_ui(&mut self, cx: &mut Cx) {
        let Some(core) = runtime::get_core() else {
            return;
        };
        let live_pos = core.live_position_secs();
        let st = core.state.read().clone();

        if LISTS.read().playlist_cards.is_empty() && !st.playlists.is_empty() {
            self.rebuild_lists();
        }

        // Home Wave Hero
        let wave_playing = st.wave_active && st.is_playing;
        self.ui
            .view(cx, ids!(wave_play_ico))
            .set_visible(cx, !wave_playing);
        self.ui
            .view(cx, ids!(wave_pause_ico))
            .set_visible(cx, wave_playing);
        let wave_sub = if st.wave_active && !st.wave_title.is_empty() {
            st.wave_title.clone()
        } else {
            "Бесконечный поток под ваш вкус".into()
        };
        self.ui.label(cx, ids!(wave_sub_lbl)).set_text(cx, &wave_sub);
        self.ui
            .label(cx, ids!(row_home_likes.body.sub))
            .set_text(cx, &format!("{} треков", st.liked_tracks.len()));
        let (has_ed, has_pl) = {
            let l = LISTS.read();
            (!l.editorial_cards.is_empty(), !l.playlist_cards.is_empty())
        };
        self.ui
            .view(cx, ids!(editorial_section))
            .set_visible(cx, has_ed);
        self.ui
            .view(cx, ids!(playlists_section))
            .set_visible(cx, has_pl);

        // Mini-player + ProgressLine + Fullscreen Now Playing
        if let Some(ref tr) = st.current_track {
            self.ui.view(cx, ids!(mini_player)).set_visible(cx, true);
            let frac = if st.duration_secs > 0.5 {
                (live_pos / st.duration_secs).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            let display_pos = {
                let mut l = LISTS.write();
                l.progress_frac = frac;
                if l.seek_dragging {
                    l.seek_preview_frac as f64 * st.duration_secs
                } else {
                    live_pos
                }
            };

            let mini_title = if st.dj_mixing {
                if let Some(ref nxt) = st.dj_next_track {
                    format!("{} › {}", tr.display_title(), nxt.display_title())
                } else {
                    tr.display_title()
                }
            } else {
                tr.display_title()
            };
            self.ui.label(cx, ids!(mini_title)).set_text(cx, &mini_title);
            self.ui
                .label(cx, ids!(mini_artist))
                .set_text(cx, &tr.artist_names());
            self.ui
                .view(cx, ids!(mini_ico_play))
                .set_visible(cx, !st.is_playing);
            self.ui
                .view(cx, ids!(mini_ico_pause))
                .set_visible(cx, st.is_playing);

            let is_liked = st.liked_ids.contains(&tr.id);
            self.ui
                .view(cx, ids!(mini_heart_off))
                .set_visible(cx, !is_liked);
            self.ui
                .view(cx, ids!(mini_heart_on))
                .set_visible(cx, is_liked);

            // Fullscreen Now Playing
            self.ui
                .label(cx, ids!(np_title))
                .set_text(cx, &tr.display_title());
            self.ui
                .label(cx, ids!(np_artist))
                .set_text(cx, &tr.artist_names());
            self.ui
                .view(cx, ids!(np_heart_off))
                .set_visible(cx, !is_liked);
            self.ui
                .view(cx, ids!(np_heart_on))
                .set_visible(cx, is_liked);
            self.ui
                .view(cx, ids!(np_ico_play))
                .set_visible(cx, !st.is_playing);
            self.ui
                .view(cx, ids!(np_ico_pause))
                .set_visible(cx, st.is_playing);
            self.ui
                .view(cx, ids!(np_lyrics_off))
                .set_visible(cx, !self.lyrics_open);
            self.ui
                .view(cx, ids!(np_lyrics_on))
                .set_visible(cx, self.lyrics_open);
            let shuf_on = st.shuffle || st.smart_shuffle;
            self.ui
                .view(cx, ids!(np_shuf_off))
                .set_visible(cx, !shuf_on);
            self.ui.view(cx, ids!(np_shuf_on)).set_visible(cx, shuf_on);
            let rep_on = st.repeat != RepeatMode::None;
            self.ui.view(cx, ids!(np_rep_off)).set_visible(cx, !rep_on);
            self.ui.view(cx, ids!(np_rep_on)).set_visible(cx, rep_on);

            self.ui.label(cx, ids!(np_quality_label)).set_text(
                cx,
                if st.quality_badge.is_empty() {
                    "FLAC"
                } else {
                    &st.quality_badge
                },
            );
            self.ui
                .label(cx, ids!(np_pos_label))
                .set_text(cx, &fmt_time(display_pos));
            self.ui
                .label(cx, ids!(np_dur_label))
                .set_text(cx, &fmt_time(st.duration_secs));

            let resolved_cover = {
                let l = LISTS.read();
                tr.cover_url(400)
                    .and_then(|u| l.cover_paths.get(&u).cloned())
                    .or_else(|| tr.cover_url(200).and_then(|u| l.cover_paths.get(&u).cloned()))
                    .or_else(|| st.current_cover_path.clone())
            };
            if resolved_cover.is_none() {
                if let Some(u) = tr.cover_url(400) {
                    let _rt_guard = runtime::tokio_rt().enter();
                    core.request_cover(u);
                }
            }
            if resolved_cover != self.last_cover_path && resolved_cover.is_some() {
                let mut loaded = false;
                if let Some(ref p) = resolved_cover {
                    if self
                        .ui
                        .image(cx, ids!(mini_cover))
                        .load_image_file_by_path(cx, p)
                        .is_ok()
                    {
                        let _ = self
                            .ui
                            .image(cx, ids!(np_cover))
                            .load_image_file_by_path(cx, p);
                        loaded = true;
                    }
                }
                if loaded {
                    self.last_cover_path = resolved_cover;
                }
            }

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

        // DJ Console
        self.ui
            .view(cx, ids!(btn_dj_toggle.dj_off))
            .set_visible(cx, !st.dj_enabled);
        self.ui
            .view(cx, ids!(btn_dj_toggle.dj_on))
            .set_visible(cx, st.dj_enabled);
        self.ui
            .label(cx, ids!(btn_dj_style.label))
            .set_text(cx, st.dj_style.label());
        self.ui.label(cx, ids!(btn_dj_mode.label)).set_text(
            cx,
            match st.dj_set_mode {
                DjSetMode::Party => "Туса",
                DjSetMode::FullTrack => "Целиком",
            },
        );
        self.ui.label(cx, ids!(btn_dj_bpm.label)).set_text(
            cx,
            if st.dj_beatmatch { "BPM: ВКЛ" } else { "BPM: ВЫКЛ" },
        );
        let dj_info = if !st.dj_active_fx.is_empty() {
            st.dj_active_fx.clone()
        } else if !st.dj_neural_status.is_empty() {
            st.dj_neural_status.clone()
        } else {
            "Готов к бесшовному сведению".into()
        };
        self.ui
            .label(cx, ids!(dj_status_label))
            .set_text(cx, &dj_info);
        self.ui
            .label(cx, ids!(queue_count_label))
            .set_text(cx, &format!("В очереди · {}", st.queue.len()));

        // Library header & active subtab chip
        let opened_pl_title = LISTS
            .read()
            .opened_playlist
            .as_ref()
            .map(|(title, _)| title.clone());
        let active_sub = self.active_lib_sub();
        set_seg_active(
            &self.ui,
            cx,
            ids!(btn_lib_likes),
            opened_pl_title.is_none() && active_sub == LibrarySubTab::Likes,
        );
        set_seg_active(
            &self.ui,
            cx,
            ids!(btn_lib_playlists),
            opened_pl_title.is_none() && active_sub == LibrarySubTab::Playlists,
        );
        set_seg_active(
            &self.ui,
            cx,
            ids!(btn_lib_offline),
            opened_pl_title.is_none() && active_sub == LibrarySubTab::Offline,
        );
        set_seg_active(
            &self.ui,
            cx,
            ids!(btn_lib_history),
            opened_pl_title.is_none() && active_sub == LibrarySubTab::History,
        );

        if let Some(pl_title) = opened_pl_title {
            self.ui.view(cx, ids!(btn_lib_back)).set_visible(cx, true);
            self.ui
                .label(cx, ids!(lib_header_label))
                .set_text(cx, &pl_title);
        } else {
            self.ui.view(cx, ids!(btn_lib_back)).set_visible(cx, false);
            let sub_lbl = match active_sub {
                LibrarySubTab::Likes => format!("Любимые · {}", st.liked_tracks.len()),
                LibrarySubTab::Playlists => format!("Плейлисты · {}", st.playlists.len()),
                LibrarySubTab::Offline => format!("Офлайн · {}", st.offline_tracks.len()),
                LibrarySubTab::History => format!("История · {}", st.history_tracks.len()),
            };
            self.ui
                .label(cx, ids!(lib_header_label))
                .set_text(cx, &sub_lbl);
        }

        // Settings: Account (with saved-auth fallback so it NEVER lies!)
        let (acc_txt, is_logged_in) = if let Some(ref acc) = st.account {
            let name = acc
                .account
                .display_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&acc.account.login);
            (format!("{name} · UID {}", acc.account.uid), true)
        } else if let Some(saved) = load_saved_auth() {
            let name = if saved.login.is_empty() {
                "Яндекс Аккаунт".to_string()
            } else {
                saved.login
            };
            if saved.uid > 0 {
                (format!("{name} · UID {}", saved.uid), true)
            } else {
                (name, true)
            }
        } else {
            ("Не авторизован".into(), false)
        };
        self.ui
            .label(cx, ids!(account_label))
            .set_text(cx, &acc_txt);
        self.ui
            .label(cx, ids!(btn_account_action.label))
            .set_text(cx, if is_logged_in { "Выйти" } else { "Войти" });

        // Settings: Audio Quality segmented highlight
        let q_txt = match st.settings.quality {
            AudioQuality::Lossless => "Звук: FLAC (Lossless)",
            AudioQuality::High => "Звук: Высокое (320 kbps)",
            AudioQuality::Standard => "Звук: Стандарт (192 kbps)",
        };
        self.ui
            .label(cx, ids!(quality_status))
            .set_text(cx, q_txt);
        set_seg_active(
            &self.ui,
            cx,
            ids!(btn_q_lossless),
            st.settings.quality == AudioQuality::Lossless,
        );
        set_seg_active(
            &self.ui,
            cx,
            ids!(btn_q_high),
            st.settings.quality == AudioQuality::High,
        );
        set_seg_active(
            &self.ui,
            cx,
            ids!(btn_q_normal),
            st.settings.quality == AudioQuality::Standard,
        );

        // Settings: Normalization badge
        self.ui
            .view(cx, ids!(norm_badge_on))
            .set_visible(cx, st.settings.normalization);
        self.ui
            .view(cx, ids!(norm_badge_off))
            .set_visible(cx, !st.settings.normalization);

        // Settings: 32-band EQ active preset highlight
        let active_eq = if st.settings.eq.enabled {
            st.settings.eq.preset_name.as_str()
        } else {
            "flat"
        };
        self.ui.label(cx, ids!(eq_status)).set_text(
            cx,
            &format!("32-полосный эквалайзер: {}", eq_preset_ru(active_eq)),
        );
        set_seg_active(&self.ui, cx, ids!(btn_eq_flat), active_eq == "flat");
        set_seg_active(&self.ui, cx, ids!(btn_eq_bass), active_eq == "bass");
        set_seg_active(&self.ui, cx, ids!(btn_eq_club), active_eq == "club");
        set_seg_active(&self.ui, cx, ids!(btn_eq_vocal), active_eq == "vocal");
        set_seg_active(&self.ui, cx, ids!(btn_eq_rock), active_eq == "rock");
        set_seg_active(&self.ui, cx, ids!(btn_eq_night), active_eq == "night");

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
                        self.show_toast(cx, "Трек сохранён в офлайн");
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
                self.show_toast(cx, &format!("Моя волна: {title}"));
                runtime::spawn(async move {
                    core.start_wave(seeds, title).await;
                });
            }
            EntryAction::PlayTrackInList { tracks, index } => {
                let list = (*tracks).clone();
                runtime::spawn(async move {
                    core.play_queue(list, index, false).await;
                });
            }
            EntryAction::OpenPlaylist {
                owner_uid,
                kind,
                title,
            } => {
                self.show_toast(cx, &format!("Открываем: {title}"));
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

    fn handle_shelf_actions(
        &mut self,
        cx: &mut Cx,
        actions: &Actions,
        widget_id: &[LiveId],
        cards: Vec<CardEntry>,
    ) {
        let carousel = self.ui.widget(cx, widget_id).portal_list(cx, ids!(list));
        for (item_id, item) in carousel.items_with_actions(actions) {
            if tapped(item.as_view(), actions) {
                if let Some(card) = cards.get(item_id) {
                    self.execute_entry_action(cx, card.action.clone());
                }
            }
        }
    }

    fn handle_flat_list_actions(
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
            if tapped(item.view(cx, ids!(like_hit)), actions) {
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
            } else if tapped(item.as_view(), actions) {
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

        // Bottom Tab Bar
        if tapped(self.ui.view(cx, ids!(nav_home)), actions) {
            self.set_tab(cx, MobileTab::Home);
        }
        if tapped(self.ui.view(cx, ids!(nav_search)), actions) {
            self.set_tab(cx, MobileTab::Search);
        }
        if tapped(self.ui.view(cx, ids!(nav_library)), actions) {
            self.set_tab(cx, MobileTab::Library);
        }
        if tapped(self.ui.view(cx, ids!(nav_queue)), actions) {
            self.set_tab(cx, MobileTab::Queue);
        }
        if tapped(self.ui.view(cx, ids!(nav_settings)), actions) {
            self.set_tab(cx, MobileTab::Settings);
        }

        // Auth Overlay
        if tapped(self.ui.view(cx, ids!(btn_open_oauth)), actions) {
            cx.open_url(&oauth_authorize_url(), OpenUrlInPlace::No);
        }
        let login_submitted = tapped(self.ui.view(cx, ids!(btn_login)), actions)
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

        // Living Wave Orb interactions
        if tapped(self.ui.view(cx, ids!(btn_wave_tune)), actions) {
            self.wave_tune_open = !self.wave_tune_open;
            self.ui
                .view(cx, ids!(wave_mood_bar))
                .set_visible(cx, self.wave_tune_open);
            self.ui.redraw(cx);
        } else if tapped(self.ui.view(cx, ids!(wave_tap_center)), actions)
            || tapped(self.ui.view(cx, ids!(wave_stage)), actions)
        {
            if let Some(core) = runtime::get_core() {
                let is_wave_active = core.state.read().wave_active;
                if is_wave_active {
                    core.toggle_play_pause();
                    self.sync_ui(cx);
                } else {
                    self.show_toast(cx, "Запускаем Мою волну");
                    runtime::spawn(async move {
                        core.start_wave(vec!["user:onyourwave".into()], "Моя волна".into())
                            .await;
                    });
                }
            }
        }

        // Wave Mood Filters
        for (chip_id, seed, title) in [
            (ids!(chip_energy), "moodEnergy:active", "Моя волна · Бодрое"),
            (ids!(chip_calm), "moodEnergy:calm", "Моя волна · Спокойное"),
            (ids!(chip_happy), "moodEnergy:fun", "Моя волна · Весёлое"),
            (ids!(chip_new), "diversity:discover", "Моя волна · Незнакомое"),
            (ids!(chip_popular), "diversity:popular", "Моя волна · Популярное"),
        ] {
            if tapped(self.ui.view(cx, chip_id), actions) {
                if let Some(core) = runtime::get_core() {
                    self.show_toast(cx, title);
                    let s = seed.to_string();
                    let t = title.to_string();
                    runtime::spawn(async move {
                        core.start_wave(vec!["user:onyourwave".into(), s], t).await;
                    });
                }
            }
        }

        // Home Collection Grouped Card
        if tapped(self.ui.view(cx, ids!(row_home_likes)), actions) {
            LISTS.write().opened_playlist = None;
            self.lib_sub = Some(LibrarySubTab::Likes);
            self.set_tab(cx, MobileTab::Library);
        }
        if tapped(self.ui.view(cx, ids!(row_home_dj)), actions) {
            if let Some(core) = runtime::get_core() {
                let tracks = core.state.read().liked_tracks.clone();
                if !tracks.is_empty() {
                    self.show_toast(cx, "AI DJ Mix по любимым");
                    runtime::spawn(async move {
                        core.play_queue_dj_mix(tracks, 0).await;
                    });
                }
            }
        }
        if tapped(self.ui.view(cx, ids!(row_home_smart)), actions) {
            if let Some(core) = runtime::get_core() {
                let tracks = core.state.read().liked_tracks.clone();
                if !tracks.is_empty() {
                    self.show_toast(cx, "Smart Shuffle запущен");
                    runtime::spawn(async move {
                        core.play_queue_smart_shuffle(tracks, Some("Мне нравится".into()))
                            .await;
                    });
                }
            }
        }

        // Home Carousels
        let ed_cards = LISTS.read().editorial_cards.clone();
        self.handle_shelf_actions(cx, actions, ids!(editorial_carousel), ed_cards);
        let pl_cards = LISTS.read().playlist_cards.clone();
        self.handle_shelf_actions(cx, actions, ids!(playlists_carousel), pl_cards);

        // Search
        let search_triggered = tapped(self.ui.view(cx, ids!(btn_search_go)), actions)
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
        if tapped(self.ui.view(cx, ids!(btn_lib_likes)), actions) {
            LISTS.write().opened_playlist = None;
            self.lib_sub = Some(LibrarySubTab::Likes);
            self.rebuild_lists();
            self.sync_ui(cx);
        }
        if tapped(self.ui.view(cx, ids!(btn_lib_playlists)), actions) {
            LISTS.write().opened_playlist = None;
            self.lib_sub = Some(LibrarySubTab::Playlists);
            self.rebuild_lists();
            self.sync_ui(cx);
        }
        if tapped(self.ui.view(cx, ids!(btn_lib_offline)), actions) {
            LISTS.write().opened_playlist = None;
            self.lib_sub = Some(LibrarySubTab::Offline);
            self.rebuild_lists();
            self.sync_ui(cx);
        }
        if tapped(self.ui.view(cx, ids!(btn_lib_history)), actions) {
            LISTS.write().opened_playlist = None;
            self.lib_sub = Some(LibrarySubTab::History);
            self.rebuild_lists();
            self.sync_ui(cx);
        }
        if tapped(self.ui.view(cx, ids!(btn_lib_back)), actions) {
            LISTS.write().opened_playlist = None;
            self.rebuild_lists();
            self.sync_ui(cx);
        }
        if tapped(self.ui.view(cx, ids!(btn_lib_play)), actions) {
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
        if tapped(self.ui.view(cx, ids!(btn_lib_smart)), actions) {
            if let Some(core) = runtime::get_core() {
                let tracks = if let Some((_, ref t)) = LISTS.read().opened_playlist {
                    t.clone()
                } else {
                    core.state.read().liked_tracks.clone()
                };
                if !tracks.is_empty() {
                    self.show_toast(cx, "Smart Shuffle запущен");
                    runtime::spawn(async move {
                        core.play_queue_smart_shuffle(tracks, None).await;
                    });
                }
            }
        }
        if tapped(self.ui.view(cx, ids!(btn_lib_dj)), actions) {
            if let Some(core) = runtime::get_core() {
                let tracks = if let Some((_, ref t)) = LISTS.read().opened_playlist {
                    t.clone()
                } else {
                    core.state.read().liked_tracks.clone()
                };
                if !tracks.is_empty() {
                    self.show_toast(cx, "AI DJ Mix запущен");
                    runtime::spawn(async move {
                        core.play_queue_dj_mix(tracks, 0).await;
                    });
                }
            }
        }

        // DJ Console & Queue
        if tapped(self.ui.view(cx, ids!(btn_dj_toggle)), actions) {
            self.apply_dj_update(|c| c.enabled = !c.enabled);
        }
        if tapped(self.ui.view(cx, ids!(btn_dj_style)), actions) {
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
        if tapped(self.ui.view(cx, ids!(btn_dj_mode)), actions) {
            self.apply_dj_update(|c| {
                c.set_mode = match c.set_mode {
                    DjSetMode::Party => DjSetMode::FullTrack,
                    DjSetMode::FullTrack => DjSetMode::Party,
                };
            });
        }
        if tapped(self.ui.view(cx, ids!(btn_dj_bpm)), actions) {
            self.apply_dj_update(|c| c.beatmatch = !c.beatmatch);
        }
        if tapped(self.ui.view(cx, ids!(btn_dj_mix_now)), actions)
            || tapped(self.ui.view(cx, ids!(btn_np_dj_now)), actions)
        {
            if let Some(core) = runtime::get_core() {
                self.show_toast(cx, "Сводим следующий трек");
                runtime::spawn(async move {
                    core.trigger_dj_mix_now().await;
                });
            }
        }
        if tapped(self.ui.view(cx, ids!(btn_queue_ai)), actions) {
            if let Some(core) = runtime::get_core() {
                self.show_toast(cx, "Добавляем AI-треки в очередь");
                runtime::spawn(async move {
                    core.inject_smart_shuffle_tracks(None).await;
                });
            }
        }
        if tapped(self.ui.view(cx, ids!(btn_queue_clear)), actions) {
            if let Some(core) = runtime::get_core() {
                core.clear_upcoming_queue();
                self.rebuild_lists();
                self.sync_ui(cx);
            }
        }

        // Settings: Account Login/Logout
        if tapped(self.ui.view(cx, ids!(btn_account_action)), actions) {
            if let Some(core) = runtime::get_core() {
                let logged_in =
                    core.state.read().account.is_some() || load_saved_auth().is_some();
                if logged_in {
                    core.logout();
                }
                self.ui.view(cx, ids!(auth_overlay)).set_visible(cx, true);
                self.sync_ui(cx);
            }
        }
        if tapped(self.ui.view(cx, ids!(btn_q_lossless)), actions) {
            if let Some(core) = runtime::get_core() {
                core.set_quality(AudioQuality::Lossless);
                self.sync_ui(cx);
            }
        }
        if tapped(self.ui.view(cx, ids!(btn_q_high)), actions) {
            if let Some(core) = runtime::get_core() {
                core.set_quality(AudioQuality::High);
                self.sync_ui(cx);
            }
        }
        if tapped(self.ui.view(cx, ids!(btn_q_normal)), actions) {
            if let Some(core) = runtime::get_core() {
                core.set_quality(AudioQuality::Standard);
                self.sync_ui(cx);
            }
        }
        if tapped(self.ui.view(cx, ids!(btn_norm_toggle)), actions) {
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
            if tapped(self.ui.view(cx, btn_id), actions) {
                if let Some(core) = runtime::get_core() {
                    core.set_eq(eq_preset(preset));
                    self.show_toast(cx, &format!("Эквалайзер: {}", eq_preset_ru(preset)));
                    self.sync_ui(cx);
                }
            }
        }

        // Mini-Player & Fullscreen Now Playing Controls
        if tapped(self.ui.view(cx, ids!(mini_open_hit)), actions) {
            self.now_playing_open = true;
            self.ui
                .view(cx, ids!(now_playing_overlay))
                .set_visible(cx, true);
            if let Some(ref p) = self.last_cover_path {
                let _ = self
                    .ui
                    .image(cx, ids!(np_cover))
                    .load_image_file_by_path(cx, p);
            }
            self.sync_ui(cx);
        }
        if tapped(self.ui.view(cx, ids!(btn_np_close)), actions) {
            self.now_playing_open = false;
            self.ui
                .view(cx, ids!(now_playing_overlay))
                .set_visible(cx, false);
            self.ui.redraw(cx);
        }
        if tapped(self.ui.view(cx, ids!(btn_np_lyrics)), actions) {
            self.lyrics_open = !self.lyrics_open;
            self.ui
                .view(cx, ids!(np_cover_stage))
                .set_visible(cx, !self.lyrics_open);
            self.ui
                .view(cx, ids!(np_lyrics_stage))
                .set_visible(cx, self.lyrics_open);
            self.sync_ui(cx);
        }
        if tapped(self.ui.view(cx, ids!(btn_mini_play)), actions)
            || tapped(self.ui.view(cx, ids!(btn_np_play)), actions)
        {
            if let Some(core) = runtime::get_core() {
                core.toggle_play_pause();
                self.sync_ui(cx);
            }
        }
        if tapped(self.ui.view(cx, ids!(btn_mini_next)), actions)
            || tapped(self.ui.view(cx, ids!(btn_np_next)), actions)
        {
            if let Some(core) = runtime::get_core() {
                runtime::spawn(async move {
                    core.next_track().await;
                });
            }
        }
        if tapped(self.ui.view(cx, ids!(btn_np_prev)), actions) {
            if let Some(core) = runtime::get_core() {
                runtime::spawn(async move {
                    core.prev_track().await;
                });
            }
        }
        if tapped(self.ui.view(cx, ids!(btn_mini_like)), actions)
            || tapped(self.ui.view(cx, ids!(btn_np_like)), actions)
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
        if tapped(self.ui.view(cx, ids!(btn_np_shuffle)), actions) {
            if let Some(core) = runtime::get_core() {
                self.show_toast(cx, "Перемешивание переключено");
                runtime::spawn(async move {
                    core.cycle_shuffle_mode(None).await;
                });
            }
        }
        if tapped(self.ui.view(cx, ids!(btn_np_repeat)), actions) {
            if let Some(core) = runtime::get_core() {
                let next = core.state.read().repeat.cycle();
                core.set_repeat(next);
                let msg = match next {
                    RepeatMode::None => "Повтор: выкл",
                    RepeatMode::Playlist => "Повтор: плейлист",
                    RepeatMode::Track => "Повтор: трек",
                };
                self.show_toast(cx, msg);
                self.sync_ui(cx);
            }
        }
        if tapped(self.ui.view(cx, ids!(btn_np_offline)), actions) {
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
        // Custom GPU SeekBar action
        let seek_uid = self.ui.widget(cx, ids!(np_seek)).widget_uid();
        if let SeekBarAction::Seeked(val) = actions.find_widget_action(seek_uid).cast() {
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

        // Flat PortalList Row Taps
        let search_entries = LISTS.read().search_entries.clone();
        self.handle_flat_list_actions(cx, actions, ids!(search_list), search_entries);

        let library_entries = LISTS.read().library_entries.clone();
        self.handle_flat_list_actions(cx, actions, ids!(library_list), library_entries);

        let queue_entries = LISTS.read().queue_entries.clone();
        self.handle_flat_list_actions(cx, actions, ids!(queue_list), queue_entries);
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
