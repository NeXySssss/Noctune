use crate::runtime;
use makepad_widgets::*;
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use noctune_api::{
    load_saved_auth, AudioQuality, LandingResponse,
    Playlist, SearchResponse, Track, TrackLyrics,
};
use noctune_audio::{DjConfig, DjSetMode, DjTransitionStyle, EqSettings};
use noctune_cache::RepeatMode;
use noctune_core::{AiPlaylistRequest, BpmBand, EnergyArc, CoreNotification, JamRole, ListeningStatsReport};

mod studio;
mod preferences;
mod queue_screen;
mod choices;
mod metrics;
mod karaoke;
mod carousel;
mod winter;
use winter::{DrawWinter, Winter};
use preferences::{EqSlider, REDUCE_MOTION};

app_main!(App);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MobileTab {
    Studio,
    Home,
    Stats,
    Jam,
    Search,
    Library,
    Queue,
    DjMix,
    Equalizer,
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
    cover_url: Option<String>,
    is_liked: bool,
    can_like: bool,
    action: EntryAction,
}

#[derive(Clone, Debug)]
struct CardEntry {
    title: String,
    subtitle: String,
    cover_url: Option<String>,
    action: EntryAction,
}

#[derive(Clone, Debug)]
enum EntryAction {
    FiledPlaylist { owner_uid: u64, kind: u64, title: String },
    Folder(String),
    WavePreset { seeds: Vec<String>, title: String },
    PlayTrackInList { tracks: Arc<Vec<Track>>, index: usize },
    OpenPlaylist { owner_uid: u64, kind: u64, title: String },
    Artist(String),
    Album(String),
    JumpQueue { index: usize, revision: u64 },
}

#[derive(Default)]
struct MobileListsState {
    editorial_cards: Arc<Vec<CardEntry>>,
    playlist_cards: Arc<Vec<CardEntry>>,
    search_entries: Arc<Vec<ListEntry>>,
    library_entries: Arc<Vec<ListEntry>>,
    queue_entries: Arc<Vec<ListEntry>>,
    queue_show_played: bool,
    queue_has_current: bool,
    active_line: Option<usize>,
    opened_playlist: Option<(String, Vec<Track>)>,
    library_empty_message: &'static str,
    choice_entries: Arc<Vec<choices::ChoiceEntry>>,
    search_resp: Option<SearchResponse>,
    search_in_progress: bool,
    search_failed: bool,
    landing: Option<LandingResponse>,
    lyrics: Option<TrackLyrics>,
    lyrics_track_id: Option<String>,
    previous_line: Option<usize>,
    lyrics_loading: bool,
    lyrics_failed: bool,
    blend: f32,
    cover_paths: HashMap<String, PathBuf>,
    cover_requests: HashMap<String, std::time::Instant>,
    queue_index: usize,
    current_track_id: Option<String>,
    hourly_counts: [u32; 24],
    progress_frac: f32,
    seek_dragging: bool,
    seek_preview_frac: f32,
}

static WAVE_VISIBLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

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
        "custom" => "Свои",
        "bass" => "Бас",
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

    set_type_default() do #(DrawWinter::script_shader(vm)){
        ..mod.draw.DrawQuad
        mode: 0.0
        glow: 0.0
        tint: #xffffff
        pixel: fn() {
            let p = self.pos * 2.0 - vec2(1.0,1.0)
            let r = length(p)
            if self.mode > 5.5 {
                let edge = mix(r, max(abs(p.y), abs(p.x)*2.0-p.y), step(6.5,self.mode))
                return self.tint * (1.0 - smoothstep(0.78,1.0,edge))
            }
            if self.mode < 0.5 {
                let alpha = (1.0-smoothstep(0.32,1.0,r))*self.glow
                return vec4(alpha,alpha,alpha,alpha)
            }
            if self.mode < 1.5 {
                let sag = sin(self.pos.x*6.283185)
                let wire = 1.0-smoothstep(0.1,1.1,abs(self.pos.y*self.rect_size.y-2.0-8.0*sag*sag))
                return vec4(0.32,0.30,0.25,0.86)*wire
            }
            let socket = (1.0-smoothstep(0.12,0.20,abs(p.x)))*(1.0-smoothstep(0.15,0.23,abs(p.y+0.48)))
            let metal = vec4(0.35,0.32,0.26,1.0)*socket
            if self.mode > 4.5 { return metal }
            let narrow = step(2.5,self.mode)
            let cone = step(3.5,self.mode)
            let shape = length(vec2(p.x*(1.0+narrow*0.28+cone*p.y),p.y*(1.0-narrow*0.22)))
            let glass = 1.0-smoothstep(0.24,0.34,shape)
            let halo = (1.0-smoothstep(0.14,1.0,r))*0.52*self.glow
            let lit = mix(vec4(0.18,0.18,0.20,1.0),self.tint,self.glow)
            let bulb = mix(self.tint*halo,lit,glass)
            return mix(bulb,metal,socket)
        }
    }
    let WinterBase = #(Winter::register_widget(vm))
    let WinterLayer = set_type_default() do WinterBase{width: Fill height: Fill}

    // Layered animated wave on the home screen.
    set_type_default() do #(DrawWaveOrb::script_shader(vm)){
        ..mod.draw.DrawQuad
        drift: #x00000000
        spin: #x00000000

        pixel: fn() {
            let uv = self.pos * 2.0 - vec2(1.0, 1.0)
            let p = vec2(uv.x * max(self.rect_size.x / max(self.rect_size.y, 1.0), 0.84) * 0.80, uv.y + 0.11)
            let radius = length(p)
            let n = p / max(radius, 0.025)
            let x2 = n.x*n.x - n.y*n.y
            let y2 = 2.0*n.x*n.y
            let s4 = 2.0*x2*y2*self.drift.x + (x2*x2-y2*y2)*self.drift.y
            let c3 = (x2*n.x-y2*n.y)*self.drift.z + (x2*n.y+y2*n.x)*self.drift.w
            let r = radius + 0.055*s4 + 0.037*c3
            let heat = 1.0 - smoothstep(0.17, 0.73, r + 0.075 * (y2*self.drift.x + x2*self.drift.y))
            let rim = mix(vec3(0.62, 0.02, 0.52), vec3(1.0, 0.16, 0.18), 0.5 + 0.45 * (n.y*self.spin.x+n.x*self.spin.y))
            let core = mix(vec3(1.0, 0.52, 0.08), vec3(1.0, 0.79, 0.15), 0.5 + 0.5*(n.x*self.drift.x+n.y*self.drift.y))
                let mask = (1.0 - smoothstep(0.42, 0.94, r)) * (1.0 - smoothstep(0.62, 1.0, abs(uv.y)))
                let col = mix(rim, core, heat) * mask
                return vec4(col.x, col.y, col.z, mask)
            }
        }
        let WaveOrbBase = #(WaveOrb::register_widget(vm))
    let WaveOrb = set_type_default() do WaveOrbBase{
        width: Fill
        height: Fill
    }

    set_type_default() do #(DrawHourBar::script_shader(vm)){
        ..mod.draw.DrawQuad
        pixel: fn() {
            let sdf = Sdf2d.viewport(self.pos * self.rect_size)
            let w = self.rect_size.x
            let h = self.rect_size.y
            sdf.box(0.0, 0.0, w, h, min(w, h) * 0.24)
            sdf.fill(#xb69618)
            return sdf.result
        }
    }
    let HourChartBase = #(HourChart::register_widget(vm))
    let HourChart = set_type_default() do HourChartBase{ width: Fill height: 68 }

    // A translucent fill sits behind the controls inside the mini-player capsule.
    set_type_default() do #(DrawProgressFill::script_shader(vm)){
        ..mod.draw.DrawQuad
        progress: 0.0
        pixel: fn() {
            let px = self.pos * self.rect_size
            let radius = self.rect_size.y * 0.5
            let dx = max(abs(px.x - self.rect_size.x * 0.5) - (self.rect_size.x * 0.5 - radius), 0.0)
            let edge = length(vec2(dx, px.y - radius))
            let mask = 1.0 - smoothstep(radius - 0.8, radius, edge)
            let fill = clamp(self.progress * self.rect_size.x - px.x + 0.5, 0.0, 1.0)
            let alpha = fill * mask * 0.22
            return vec4(alpha, alpha, alpha, alpha)
        }
    }

    let ProgressFillBase = #(ProgressFill::register_widget(vm))
    let ProgressFill = set_type_default() do ProgressFillBase{width: Fill height: Fill}

    // ===== APPLE MUSIC / YANDEX MUSIC SLIM GPU SEEKBAR =====
    set_type_default() do #(DrawSeekBar::script_shader(vm)){
        ..mod.draw.DrawQuad
        progress: 0.0
            accent: #xffcc00
        dragging: 0.0

        pixel: fn() {
            let sdf = Sdf2d.viewport(self.pos * self.rect_size)
            let w = self.rect_size.x
            let h = self.rect_size.y
            let cy = h * 0.5
            let pad = 7.0
            let track_w = max(w - pad * 2.0, 1.0)
            let track_h = mix(6.0, 9.0, self.dragging)
            let p = clamp(self.progress, 0.0, 1.0)
            let fill_w = max(track_w * p, track_h)

            // Unfilled track
            sdf.box(pad, cy - track_h * 0.5, track_w, track_h, track_h * 0.25)
            sdf.fill(#x2b2b36)

            // Filled track
            sdf.box(pad, cy - track_h * 0.5, fill_w, track_h, track_h * 0.25)
            sdf.fill(mix(self.accent, #xffffff, self.dragging))

            let cx = pad + track_w * p
            let thumb = mix(10.0, 14.0, self.dragging)
            sdf.box(cx - 5.0, cy - thumb, 10.0, thumb * 2.0, 2.0)
            sdf.fill(#x19151e)
            sdf.box(cx - 2.0, cy - thumb, 4.0, thumb * 2.0, 1.0)
            sdf.fill(mix(self.accent, #xffffff, self.dragging))

            return sdf.result
        }
    }

    let SeekBarBase = #(SeekBar::register_widget(vm))
    let SeekBar = set_type_default() do SeekBarBase{
        width: Fill
        height: 40.0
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
        Path{d: "M4 13h3v7H4zM10.5 5h3v15h-3zM17 9h3v11h-3z" fill: #xffdc30 stroke: false}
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
            fill: false stroke: #x919198 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconHomeOn = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1h-5.5v-6.5h-5V21H4a1 1 0 0 1-1-1z"
            fill: false stroke: #xffdc30 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconSearchOff = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M11 4a7 7 0 1 0 0 14a7 7 0 0 0 0-14zM20 20l-4.2-4.2"
            fill: false stroke: #x919198 stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconSearchOn = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{
            d: "M11 4a7 7 0 1 0 0 14a7 7 0 0 0 0-14zM20 20l-4.2-4.2"
            fill: false stroke: #xffdc30 stroke_width: 2.1 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconLibraryOff = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h10M4 18h7M17 11v7.5a2.5 2.5 0 1 1-2-2.45V11h5v-2h-3z"
            fill: false stroke: #x919198 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconLibraryOn = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h10M4 18h7M17 11v7.5a2.5 2.5 0 1 1-2-2.45V11h5v-2h-3z"
            fill: false stroke: #xffdc30 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconStatsOn = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{ d: "M4 20V13M10 20V4M16 20V9M22 20V15" fill: false stroke: #xffdc30 stroke_width: 2.4 stroke_linecap: "round" }
    }
    let IconStatsOff = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{ d: "M4 20V13M10 20V4M16 20V9M22 20V15" fill: false stroke: #x919198 stroke_width: 2.4 stroke_linecap: "round" }
    }
    let IconJamOn = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{ d: "M3 10V14M7.5 6V18M12 3V21M16.5 8V16M21 10V14" fill: false stroke: #xffdc30 stroke_width: 2.4 stroke_linecap: "round" }
    }
    let IconJamOff = Vector{
        width: 22 height: 22 viewbox: vec4(0 0 24 24)
        Path{ d: "M3 10V14M7.5 6V18M12 3V21M16.5 8V16M21 10V14" fill: false stroke: #x919198 stroke_width: 2.4 stroke_linecap: "round" }
    }
    let IconDjOff = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18zM12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z"
            fill: false stroke: #x919198 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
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
            fill: false stroke: #xffdc30 stroke_width: 1.9 stroke_linecap: "round" stroke_linejoin: "round"
        }
    }
    let IconSlidersOff = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{
            d: "M4 6h16M4 12h16M4 18h16M9 4v4M15 10v4M11 16v4"
            fill: false stroke: #x919198 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"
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
        Path{d: "M6 4h12a3 3 0 0 1 3 3v8a3 3 0 0 1-3 3h-7l-5 3v-3a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3zM7 9h10M7 13h6" fill: false stroke: #xb4b4c2 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    let IconLyricsOn = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M6 4h12a3 3 0 0 1 3 3v8a3 3 0 0 1-3 3h-7l-5 3v-3a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3zM7 9h10M7 13h6" fill: false stroke: #xffdc30 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    let IconShuffleOff = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5" fill: false stroke: #x9494a2 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    let IconShuffleOn = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5" fill: false stroke: #xffdc30 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    let IconShuffleViolet = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5" fill: false stroke: #xececef stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    let IconRepeatOff = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M17 2l4 4l-4 4M3 11V9a4 4 0 0 1 4-4h14M7 22l-4-4l4-4M21 13v2a4 4 0 0 1-4 4H3" fill: false stroke: #x9494a2 stroke_width: 1.7 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    let IconRepeatOn = Vector{
        width: 19 height: 19 viewbox: vec4(0 0 24 24)
        Path{d: "M17 2l4 4l-4 4M3 11V9a4 4 0 0 1 4-4h14M7 22l-4-4l4-4M21 13v2a4 4 0 0 1-4 4H3" fill: false stroke: #xffdc30 stroke_width: 2.0 stroke_linecap: "round" stroke_linejoin: "round"}
    }

    // ===== REUSABLE BUTTONS & SELECTABLE SEGMENTS (HALF-RADIUS FOR MAKEPAD SDF) =====
    // A real hit area is independent of labels, icons and the View cursor.
    set_type_default() do #(DrawPress::script_shader(vm)){
        ..mod.draw.DrawQuad
        amount: 0.0
        pixel: fn() {
            let px = (self.pos - vec2(0.5, 0.5)) * self.rect_size
            let half = self.rect_size * 0.5
            let radius = min(half.x, half.y)
            let d = length(max(abs(px) - half + vec2(radius), vec2(0.0)))
            let alpha = (1.0 - smoothstep(radius - 1.5, radius, d)) * self.amount * 0.14
            return vec4(alpha, alpha, alpha, alpha)
        }
    }
    let TouchPadBase = #(TouchPad::register_widget(vm))
    let TouchPad = set_type_default() do TouchPadBase{ width: Fill height: Fill }

    let GlassPill = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: Inset{left: 14 right: 14}
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x26242c
        draw_bg.border_radius: 8.0
        draw_bg.border_size: 0.0
        draw_bg.border_color: #x272729
        label := Label{
            padding: 0
            text: ""
            draw_text.color: #xe4e4ec
            draw_text.text_style: theme.font_regular{font_size: 12.5}
        }
        press_pad := TouchPad{}
    }

    let SubtleBtn = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: Inset{left: 10 right: 10}
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x29262f
        draw_bg.border_radius: 8.0
        draw_bg.border_size: 0.0
        draw_bg.border_color: #x35314b
        label := Label{
            padding: 0
            max_lines: 1 text_overflow: Ellipsis
            text: ""
            draw_text.color: #xf2f2f6
            draw_text.text_style: theme.font_bold{font_size: 13.5}
        }
        press_pad := TouchPad{}
    }

    let AccentBtn = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: Inset{left: 12 right: 12}
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #xffdd95
        draw_bg.border_radius: 8.0
        label := Label{
            padding: 0
            max_lines: 1 text_overflow: Ellipsis
            text: ""
            draw_text.color: #x08080a
            draw_text.text_style: theme.font_bold{font_size: 13.5}
        }
        press_pad := TouchPad{}
    }

    let GoldBtn = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: Inset{left: 11 right: 11}
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x302918
        draw_bg.border_radius: 8.0
        draw_bg.border_size: 0.0
        draw_bg.border_color: #x43371c
        label := Label{
            padding: 0
            max_lines: 1 text_overflow: Ellipsis
            text: ""
            draw_text.color: #xffdc30
            draw_text.text_style: theme.font_bold{font_size: 13.5}
        }
        press_pad := TouchPad{}
    }

    let VioletBtn = RoundedView{
        flow: Overlay
        width: Fit height: 48
        padding: Inset{left: 11 right: 11}
        align: Center
        cursor: MouseCursor.Hand
        draw_bg.color: #x26242c
        draw_bg.border_radius: 8.0
        draw_bg.border_size: 0.0
        draw_bg.border_color: #x28282b
        label := Label{
            padding: 0
            max_lines: 1 text_overflow: Ellipsis
            text: ""
            draw_text.color: #xececef
            draw_text.text_style: theme.font_bold{font_size: 13.5}
        }
        press_pad := TouchPad{}
    }

    // Selectable Segmented Choice Button (idle dark <-> active white)
    let SegBtn = View{
        width: Fill height: 48
        flow: Overlay
        align: Center
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000

        idle := RoundedView{
            visible: true
            width: Fill height: Fill
            align: Center
            padding: Inset{left: 7 right: 7}
            draw_bg.color: #x29262f
            draw_bg.border_radius: 8.0
            draw_bg.border_size: 0.0
            draw_bg.border_color: #x272729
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
            padding: Inset{left: 7 right: 7}
            draw_bg.color: #x514128
            draw_bg.border_radius: 8.0
            lbl := Label{
                padding: 0
                max_lines: 1
                text_overflow: Ellipsis
                text: ""
                draw_text.color: #xffedc2
                draw_text.text_style: theme.font_bold{font_size: 12.5}
            }
        }
        press_pad := TouchPad{}
    }

    // Primary text tabs with a shared baseline and a separate 48dp hit area.
    let SegChip = View{
        width: Fit height: 48
        flow: Overlay
        align: Center
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000

        idle := RoundedView{
            visible: true
            width: Fit height: 48
            padding: Inset{left: 3 right: 3}
            align: Center
            draw_bg.color: #x00000000
            draw_bg.border_radius: 10.0
            draw_bg.border_size: 0.0
            draw_bg.border_color: #x24242e
            lbl := Label{
                padding: 0
                text: ""
                draw_text.color: #xb8b8c6
                draw_text.text_style: theme.font_regular{font_size: 10.5}
            }
        }
        active := RoundedView{
            visible: false flow: Overlay
            width: Fit height: 48
            padding: Inset{left: 3 right: 3}
            align: Center
            draw_bg.color: #x00000000
            draw_bg.border_radius: 10.0
            lbl := Label{
                padding: 0
                text: ""
                draw_text.color: #xffda8c
                draw_text.text_style: theme.font_bold{font_size: 10.5}
            }
            View{
                width: Fill height: Fill align: Align{x: 0.5 y: 1.0}
                RoundedView{width: 32 height: 4 draw_bg.color: #xffda8c draw_bg.border_radius: 1.0}
            }
        }
        press_pad := TouchPad{}
    }

    // ===== YANDEX MUSIC / APPLE MUSIC CAROUSEL CARD (148x148 ROUNDED ARTWORK) =====
    let RankingRow = View{
        width: Fill height: Fit
        flow: Right spacing: 8
        align: Align{y: 0.5}
        place := Label{
            width: 22 padding: 0 text: ""
            draw_text.color: #x99999f
            draw_text.text_style: theme.font_regular{font_size: 13.0}
        }
        caption := Label{
            width: Fill padding: 0 text: ""
            max_lines: 2 text_overflow: Ellipsis
            draw_text.color: #xfafafa
            draw_text.text_style: theme.font_bold{font_size: 14.0}
        }
        count := Label{
            width: Fit padding: 0 text: ""
            draw_text.color: #xffdc30
            draw_text.text_style: theme.font_bold{font_size: 14.0}
        }
    }

    let ShelfCard = View{
        width: 148 height: 196 flow: Overlay
        margin: Inset{right: 12}
        View{
            width: 148 height: 196
            flow: Down spacing: 7
            show_bg: true
            draw_bg.color: #x00000000
            art_wrap := RoundedView{
                width: 148 height: 148
                draw_bg.color: #x18181a
                draw_bg.border_radius: 8.0
                draw_bg.border_size: 1.0
                draw_bg.border_color: #x20202a
                art := Image{
                    width: 148 height: 148
                    fit: ImageFit.CropToFill
                    draw_bg.border_radius: 8.0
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
                    draw_text.color: #x99999f
                    draw_text.text_style: theme.font_regular{font_size: 11.5}
                }
            }
        }
        press_pad := TouchPad{}
    }
    let IconMore = Vector{
        width: 20 height: 20 viewbox: vec4(0 0 24 24)
        Path{d: "M5 12h0.1M12 12h0.1M19 12h0.1" fill: false stroke: #xdcd9e4 stroke_width: 2.8 stroke_linecap: "round"}
    }
    // The same record motif is used for missing artwork and the empty library.
    let Record = Vector{
        width: 44 height: 44 viewbox: vec4(0 0 120 120)
        Path{d: "M60 2a58 58 0 1 0 0 116a58 58 0 1 0 0-116Z" fill: #x372e46 stroke: false}
        Path{d: "M60 8a52 52 0 0 1 49 35L83 52A24 24 0 0 0 60 36ZM60 112A52 52 0 0 1 11 77L37 68A24 24 0 0 0 60 84Z" fill: #xa88be0 stroke: false}
        Path{d: "M15 60A45 45 0 0 1 46 17M105 60A45 45 0 0 1 74 103M24 60A36 36 0 0 1 46 27M96 60A36 36 0 0 1 74 93" fill: false stroke: #x79638f stroke_width: 2 stroke_linecap: "round"}
        Path{d: "M60 39a21 21 0 1 0 0 42a21 21 0 1 0 0-42Z" fill: #xffda8c stroke: false}
        Path{d: "M60 55a5 5 0 1 0 0 10a5 5 0 1 0 0-10Z" fill: #x221a2b stroke: false}
    }
    let Horizon = Vector{
        width: 44 height: 44 viewbox: vec4(0 0 48 48)
        Path{d: "M10 0H38Q48 0 48 10V38Q48 48 38 48H10Q0 48 0 38V10Q0 0 10 0Z" fill: #x773e57 stroke: false}
        Path{d: "M28 6a13 13 0 1 0 0 26a13 13 0 1 0 0-26Z" fill: #xffcf81 stroke: false}
        Path{d: "M0 15Q12 14 23 25T48 32V38Q48 48 38 48H10Q0 48 0 38Z" fill: #xff856f stroke: false}
        Path{d: "M0 37Q14 39 28 28T48 20V38Q48 48 38 48H10Q0 48 0 38Z" fill: #x402649 stroke: false}
    }
    let Pulse = Vector{
        width: 44 height: 44 viewbox: vec4(0 0 48 48)
        Path{d: "M10 0H38Q48 0 48 10V38Q48 48 38 48H10Q0 48 0 38V10Q0 0 10 0Z" fill: #x194e52 stroke: false}
        Path{d: "M8 22V30M16 14V35M24 7V41M32 17V33M40 20V26" fill: false stroke: #x92e4c4 stroke_width: 5 stroke_linecap: "round"}
    }
    let IconArtwork = Vector{
        width: 21 height: 21 viewbox: vec4(0 0 24 24)
        Path{d: "M9 17V5l11-2v12M9 17a3 2 0 1 1-3-2a3 2 0 0 1 3 2zM20 15a3 2 0 1 1-3-2a3 2 0 0 1 3 2z" fill: false stroke: #xffd58d stroke_width: 1.6 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    let TrackAction = View{
        width: 48 height: 48 flow: Overlay align: Center cursor: MouseCursor.Hand
        press_pad := TouchPad{}
    }
    let FlatTrackRow = RoundedView{
        width: Fill height: 72
        margin: Inset{left: 10 right: 10}
        padding: Inset{left: 6 right: 2}
        flow: Right align: Align{y: 0.5}
        draw_bg.color: #x00000000 draw_bg.border_radius: 8.0
        main := View{
            width: Fill height: Fill flow: Overlay cursor: MouseCursor.Hand
            row_content := View{
                width: Fill height: Fill flow: Right spacing: 10
                align: Align{y: 0.5}
                cover_wrap := RoundedView{
                    width: 48 height: 48 flow: Overlay align: Center
                    draw_bg.color: #x00000000 draw_bg.border_radius: 6.0
                    disc := View{width: Fit height: Fit Record{}}
                    horizon := View{visible: false width: Fit height: Fit Horizon{}}
                    pulse := View{visible: false width: Fit height: Fit Pulse{}}
                    cover := Image{
                        width: 48 height: 48 fit: ImageFit.CropToFill
                        draw_bg.border_radius: 6.0
                    }
                }
                info := View{
                    width: Fill height: Fit flow: Down spacing: 4
                    title := Label{
                        width: Fill padding: 0 max_lines: 2 text_overflow: Ellipsis
                        text: "" draw_text.color: #xfff8ff
                        draw_text.text_style: theme.font_bold{font_size: 13.5}
                    }
                    subtitle := Label{
                        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                        text: "" draw_text.color: #xc3bfca
                        draw_text.text_style: theme.font_regular{font_size: 11.5}
                    }
                }
                meta := Label{
                    width: Fit padding: 0 text: ""
                    draw_text.color: #xbcb8c6
                    draw_text.text_style: theme.font_regular{font_size: 12.0}
                }
            }
            row_pad := TouchPad{ long_press_menu: true }
        }
        like_hit := TrackAction{
            press_pad.a11y_name: "Отметить трек сердечком"
            heart_off := View{ visible: true width: Fit height: Fit IconHeartOutline{} }
            heart_on := View{ visible: false width: Fit height: Fit IconHeartFilled{} }
        }
        more_hit := TrackAction{ press_pad.a11y_name: "Действия с треком или плейлистом" IconMore{} }
    }
    let ActiveTrackRow = FlatTrackRow{
        draw_bg.color: #x342a3c
        main.row_content.info.title.draw_text.color: #xffdd95
    }
    // ===== GROUPED COLLECTION ROW (iOS INSET LIST) =====
    let CollectionRow = View{
        width: Fill height: 58 flow: Overlay
        content := View{
            width: Fill height: 58
            padding: Inset{left: 14 right: 14}
            flow: Right spacing: 12
            align: Align{y: 0.5}
            show_bg: true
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
                    draw_text.color: #x99999f
                    draw_text.text_style: theme.font_regular{font_size: 12.0}
                }
            }
            IconChevronRight{}
        }
        press_pad := TouchPad{}
    }
    let EmptyRow = View{
        width: Fill height: Fit
        flow: Down spacing: 14
        padding: Inset{left: 24 right: 24 top: 44 bottom: 36}
        align: Align{x: 0.5}
        Record{width: 100 height: 100}
        empty_label := Label{
            width: Fill padding: 0
            align: Align{x: 0.5}
            text: "Пока пусто"
            draw_text.color: #xc3bfca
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

    // Stable icon bounds prevent the label jumping when a tab becomes active.
        let SectionTitle = Label{
        width: Fill padding: Inset{top: 16 bottom: 4} text: ""
        draw_text.color: #xf7f7f8 draw_text.text_style: theme.font_bold{font_size: 18.5}
    }
    let Note = Label{
        width: Fill padding: 0 text: ""
        draw_text.color: #xa0a0a6 draw_text.text_style: theme.font_regular{font_size: 12.0}
    }
    let Preference = View{
        width: Fill height: 56 flow: Overlay cursor: MouseCursor.Hand
        row := View{
            width: Fill height: Fill flow: Right align: Align{y: 0.5} spacing: 8
            name := Label{ width: Fill padding: 0 max_lines: 2 text_overflow: Ellipsis
                text: "" draw_text.color: #xfff8ff draw_text.text_style: theme.font_regular{font_size: 14.0} }
            value := Label{
                width: 100 padding: 0 max_lines: 2 text_overflow: Ellipsis align: Align{x: 1.0}
                text: "" draw_text.color: #xc3bfca draw_text.text_style: theme.font_bold{font_size: 12.5}
            }
            disclosure := View{ width: Fit height: Fit IconChevronRight{} }
        }
        press_pad := TouchPad{}
    }
    let TogglePreference = Preference{
        row.value.visible: false
        row.disclosure.visible: false
        switch_decoration := View{
            width: Fill height: Fill flow: Right align: Align{x: 1.0 y: 0.5}
            switch_off := RoundedView{
                width: 48 height: 28 align: Align{x: 0.0 y: 0.5}
                padding: Inset{left: 5}
                draw_bg.color: #x403b47 draw_bg.border_radius: 7.0
                draw_bg.border_size: 1.0 draw_bg.border_color: #x938b9c
                RoundedView{ width: 16 height: 16 draw_bg.color: #xc3b9cb draw_bg.border_radius: 4.0 }
            }
            switch_on := RoundedView{
                visible: false width: 48 height: 28 align: Align{x: 1.0 y: 0.5}
                padding: Inset{right: 4}
                draw_bg.color: #xffdd95 draw_bg.border_radius: 7.0
                RoundedView{ width: 20 height: 20 draw_bg.color: #x422e0a draw_bg.border_radius: 5.0 }
            }
        }
        // Keep the decorative switch outside hit-testing.
        row.padding: Inset{right: 60}
    }

    let SettingsGroup = RoundedView{
        width: Fill height: Fit flow: Down spacing: 0
        padding: Inset{left: 14 right: 12 top: 3 bottom: 3}
        draw_bg.color: #x1d1922 draw_bg.border_radius: 10.0
    }
    let SettingsHeading = Label{
        width: Fill padding: Inset{left: 6 top: 14 bottom: 3} text: ""
        draw_text.color: #xffdb94 draw_text.text_style: theme.font_bold{font_size: 13.0}
    }
    let FaderBase = #(EqSlider::register_widget(vm))
    let EqFader = set_type_default() do FaderBase{width: Fill height: 48}
    let Band = View{
        width: Fill height: 80 flow: Down spacing: 0
        View{
            width: Fill height: 28 flow: Right align: Align{y: 0.5}
            padding: Inset{left: 10 right: 10}
            freq := Label{ width: Fill padding: 0 text: "" draw_text.color: #xf7eefb draw_text.text_style: theme.font_bold{font_size: 13.0} }
            db := Label{ width: Fit padding: 0 text: "0" draw_text.color: #xffdd95 draw_text.text_style: theme.font_bold{font_size: 13.0} }
        }
        View{
            width: Fill height: 48 flow: Right align: Align{y: 0.5}
            less := View{ flow: Overlay align: Center width: 48 height: 48
                RoundedView{width: 36 height: 36 draw_bg.color: #x302a39 draw_bg.border_radius: 9.0 align: Center Label{padding: 0 text: "−" draw_text.color: #xfff8ff draw_text.text_style: theme.font_bold{font_size: 16.0}}}
                press_pad := TouchPad{a11y_name: "Уменьшить на 0,5 дБ"} }
            slider := EqFader{}
            more := View{ flow: Overlay align: Center width: 48 height: 48
                RoundedView{width: 36 height: 36 draw_bg.color: #x302a39 draw_bg.border_radius: 9.0 align: Center Label{padding: 0 text: "+" draw_text.color: #xfff8ff draw_text.text_style: theme.font_bold{font_size: 16.0}}}
                press_pad := TouchPad{a11y_name: "Увеличить на 0,5 дБ"} }
        }
    }

    let NavMarker = RoundedView{
        width: 54 height: 30 align: Center
        draw_bg.color: #x00000000 draw_bg.border_radius: 8.0
    }
    let NavState = View{
        width: Fill height: 58 flow: Down spacing: 4 align: Center
    }
    let NavCaption = Label{
        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
        align: Align{x: 0.5}
        text: "" draw_text.color: #xc3bfca
        draw_text.text_style: theme.font_bold{font_size: 10.5}
    }

    let TabItem = View{
        width: Fill height: 64
        flow: Overlay
        align: Center
        show_bg: true
        cursor: MouseCursor.Hand
        draw_bg.color: #x00000000
    }

    mod.widgets.EditorialCarouselBase = #(EditorialCarousel::register_widget(vm))
    mod.widgets.EditorialCarousel = set_type_default() do mod.widgets.EditorialCarouselBase{
        width: Fill height: 198
        list := PortalList{
            width: Fill height: 198
            flow: Right
            spacing: 0
            padding: Inset{left: 16 right: 16}
            Card := ShelfCard{}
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
            Card := ShelfCard{}
        }
    }

    mod.widgets.SearchListBase = #(SearchList::register_widget(vm))
    mod.widgets.SearchList = set_type_default() do mod.widgets.SearchListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill
            spacing: 0
            scroll_bar: ScrollBar{}
            Item := FlatTrackRow{}
            ActiveItem := ActiveTrackRow{}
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
            Item := FlatTrackRow{}
            ActiveItem := ActiveTrackRow{}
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
            Item := FlatTrackRow{}
            ActiveItem := ActiveTrackRow{}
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
            Line := View{ width: Fill height: Fit flow: Overlay LyricRow{} press_pad := TouchPad{} }

            Empty := CachedView{EmptyRow{}}
        }
    }

    let IconBack = Vector{
        width: 24 height: 24 viewbox: vec4(0 0 24 24)
        Path{d: "M20 12H4M11 5l-7 7 7 7" fill: false stroke: #xfff8ff stroke_width: 1.8 stroke_linecap: "round" stroke_linejoin: "round"}
    }
    let ScreenBar = View{
        width: Fill height: 64 flow: Right spacing: 4
        align: Align{y: 0.5}
        padding: Inset{left: 6 right: 8}
    }
    let HeaderIcon = View{
        width: 48 height: 48 flow: Overlay align: Center cursor: MouseCursor.Hand
        press_pad := TouchPad{}
    }
    let ScreenTitle = Label{
        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
        text: "" draw_text.color: #xfff8ff
        draw_text.text_style: theme.font_regular{font_size: 21.0}
    }
    let ScreenKicker = Label{
        width: Fit padding: 0 max_lines: 1 text_overflow: Ellipsis
        text: "" draw_text.color: #xfff8ff
        draw_text.text_style: theme.font_bold{font_size: 15.0}
    }

    let DjSwitchRow = TogglePreference{}
    let ChoiceButton = ButtonFlat{
        width: Fill height: 54
        margin: 0 padding: Inset{left: 16 right: 16}
        align: Align{x: 0.0 y: 0.5}
        label_walk: Walk{width: Fill height: Fit}
        draw_bg +: {
            border_radius: 5.0 border_size: 0.0
            color: #x2a2630 color_hover: #x393440 color_down: #x45404d
            color_2: #x2a2630 color_2_hover: #x393440 color_2_down: #x45404d
        }
        draw_text +: {
            max_lines: 2 text_overflow: Ellipsis
            color: #xfff8ff color_hover: #xfff8ff color_down: #xfff8ff
            text_style: theme.font_bold{font_size: 13.0}
        }
    }
    let ShadeOption = View{
        width: Fill height: 56 flow: Overlay
        select := ChoiceButton{padding: Inset{left: 54 right: 8}}
        View{width: Fill height: Fill align: Align{y: 0.5} padding: Inset{left: 12}
            sample := RoundedView{width: 30 height: 30 draw_bg.color: #xffffff draw_bg.border_radius: 7.5
                draw_bg.border_size: 1.0 draw_bg.border_color: #x85798c}
        }
    }
    let ChoiceListBase = #(choices::ChoiceList::register_widget(vm))
    let ChoiceList = set_type_default() do ChoiceListBase{
        width: Fill height: Fill
        list := PortalList{
            width: Fill height: Fill spacing: 4
            scroll_bar: ScrollBar{}
            Shade := ShadeOption{}
            Option := ChoiceButton{}
            Current := ChoiceButton{
                draw_bg +: {
                    color: #x514128 color_2: #x514128
                    color_hover: #x5c4a30 color_2_hover: #x5c4a30
                }
                draw_text +: { color: #xffedc2 color_hover: #xffedc2 }
            }
            Destructive := ChoiceButton{
                draw_bg +: { color: #x52282e color_2: #x52282e }
                draw_text +: { color: #xffdada color_hover: #xffdada }
            }
        }
    }

    // The moving cards share typography and cover geometry with the resting player.
    let MiniCard = View{
        width: Fill height: Fill
        flow: Right spacing: 6
        align: Align{y: 0.5}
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
                draw_text.text_style: theme.font_bold{font_size: 12.5}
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
    let ArtCard = View{
        width: Fill height: Fill flow: Overlay align: Center
        np_placeholder := View{
            width: Fill height: Fill align: Center flow: Overlay
            show_bg: true
            draw_bg +: {
                pixel: fn() {
                    let p = (self.pos - vec2(0.5, 0.5)) * self.rect_size / min(self.rect_size.x, self.rect_size.y)
                    let r = length(p)
                    let angle = atan2(p.y, p.x)
                    let edge = 0.445 + 0.026 * cos(12.0 * angle)
                    let ink = mix(vec3(0.73, 0.59, 0.99), vec3(1.0, 0.61, 0.49), self.pos.y)
                    let col = mix(ink, vec3(0.115, 0.082, 0.145), 1.0 - smoothstep(0.39, 0.395, r))
                    let grooves = (0.5 + 0.5 * cos(r * 260.0)) * 0.055
                    let vinyl = col + vec3(grooves) * (1.0 - smoothstep(0.38, 0.39, r))
                    let label = mix(vec3(1.0, 0.85, 0.55), vinyl, smoothstep(0.141, 0.147, r))
                    let alpha = 1.0 - smoothstep(edge, edge + 0.006, r)
                    return vec4(mix(vec3(0.13, 0.09, 0.17), label, smoothstep(0.023, 0.029, r)) * alpha, alpha)
                }
            }
        }
        np_cover := Image{
            width: Fill height: Fill
            fit: ImageFit.Smallest
            draw_bg.border_radius: 12.0
        }
    }
    let CaptionCard = View{
        width: Fill height: Fit
        flow: Down spacing: 4
        np_title := Label{
            width: Fill padding: 0
            max_lines: 3 text_overflow: Ellipsis
            text: ""
            draw_text.color: #xffffff
            draw_text.text_style: theme.font_bold{font_size: 18.0}
        }
        np_artist := Label{
            width: Fill padding: 0
            max_lines: 1 text_overflow: Ellipsis
            text: ""
            draw_text.color: #xccc1d0
            draw_text.text_style: theme.font_regular{font_size: 14.5}
        }
    }

    let app = startup() do #(App::script_component(vm)){
        ui: Root{
            main_window := Window{
                pass.clear_color: #x000000
                window.inner_size: vec2(412, 860)
                window.title: "Noctune"
                body +: {
                    width: Fill height: Fill
                    flow: Overlay

                    // ===== OBSIDIAN #050507 APP SHELL =====
                    shell_view := SolidView{
                        width: Fill height: Fill
                        flow: Down spacing: 0
                        draw_bg.color: #x100e13
                        padding: Inset{
                            top: mod.widgets.SAFE_INSET_PAD_TOP
                            right: mod.widgets.SAFE_INSET_PAD_RIGHT
                            bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM
                            left: mod.widgets.SAFE_INSET_PAD_LEFT
                        }

                        light_strip := View{ new_batch: true visible: false width: Fill height: 44 WinterLayer{bulbs: true} }

                        // ===== MAIN CONTENT AREA =====
                        content_area := View{
                            new_batch: true
                            width: Fill height: Fill
                            flow: Overlay

                            page_studio := ScrollYView{
                                visible: false width: Fill height: Fill flow: Down
                                View{
                                    width: Fill height: Fit flow: Down spacing: 14
                                    padding: Inset{left: 16 right: 16 top: 12 bottom: 30}
                                    View{ width: Fill height: Fit flow: Right spacing: 6
                                        studio_back := SubtleBtn{ width: Fill height: 48 label.text: "Назад" }
                                        studio_switch := VioletBtn{ width: Fill height: 48 label.text: "Сменить режим" }
                                    }
                                    studio_title := Label{ width: Fill padding: 0 text: "Микшер волны" max_lines: 4 text_overflow: Ellipsis draw_text.color: #xf5f5f5 draw_text.text_style: theme.font_bold{font_size: 26.0} }
                                    Label{
                                        width: Fill padding: 0 max_lines: 2
                                        text: "Повторное нажатие на жанр снимает выбор."
                                        draw_text.color: #x99999f
                                        draw_text.text_style: theme.font_regular{font_size: 13.0}
                                    }
                                    ai_options := View{
                                        width: Fill height: Fit flow: Down spacing: 10
                                        RoundedView{
                                            width: Fill height: 52 align: Align{y: 0.5} padding: Inset{left: 12 right: 12}
                                            draw_bg.color: #x232325 draw_bg.border_radius: 10.0
                                            ai_prompt := TextInput{
                                                width: Fill height: 36
                                                padding: Inset{left: 2 right: 2 top: 8 bottom: 0}
                                                empty_text: "Настроение, артист, жанр или BPM"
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
                                                    color_empty: #xbcb7c5
                                                }
                                                draw_cursor +: { color: #xffdc30 }
                                            }
                                        }
                                        View{ width: Fill height: Fit flow: Right spacing: 6
                                            example_drive := SubtleBtn{ width: Fill height: 48 label.text: "Драйв 90-х" }
                                            example_focus := SubtleBtn{ width: Fill height: 48 label.text: "Без слов" }
                                        }
                                        View{ width: Fill height: Fit flow: Right spacing: 6
                                            example_run := SubtleBtn{ width: Fill height: 48 label.text: "Спорт 130+" }
                                            example_indie := SubtleBtn{ width: Fill height: 48 label.text: "Инди" }
                                        }
                                        Label{
                                            padding: 0 text: "Доля своей музыки"
                                            draw_text.color: #xbbbcc1
                                            draw_text.text_style: theme.font_bold{font_size: 14.0}
                                        }
                                        View{
                                            width: Fill height: 48 flow: Right spacing: 4
                                            opt_balance_0 := SegBtn{ height: 48 idle.lbl.text: "Новая" active.lbl.text: "Новая" }
                                            opt_balance_1 := SegBtn{ height: 48 idle.lbl.text: "35%" active.lbl.text: "35%" }
                                            opt_balance_2 := SegBtn{ height: 48 idle.lbl.text: "70%" active.lbl.text: "70%" }
                                            opt_balance_3 := SegBtn{ height: 48 idle.lbl.text: "100%" active.lbl.text: "100%" }
                                        }
                                        Label{
                                            padding: 0 text: "Количество треков"
                                            draw_text.color: #xbbbcc1
                                            draw_text.text_style: theme.font_bold{font_size: 14.0}
                                        }
                                        View{
                                            width: Fill height: 48 flow: Right spacing: 4
                                            opt_length_0 := SegBtn{ height: 48 idle.lbl.text: "15" active.lbl.text: "15" }
                                            opt_length_1 := SegBtn{ height: 48 idle.lbl.text: "25" active.lbl.text: "25" }
                                            opt_length_2 := SegBtn{ height: 48 idle.lbl.text: "40" active.lbl.text: "40" }
                                            opt_length_3 := SegBtn{ height: 48 idle.lbl.text: "60" active.lbl.text: "60" }
                                        }
                                        Label{
                                            padding: 0 text: "Динамика"
                                            draw_text.color: #xbbbcc1
                                            draw_text.text_style: theme.font_bold{font_size: 14.0}
                                        }
                                        View{
                                            width: Fill height: 48 flow: Right spacing: 4
                                            opt_arc_0 := SegBtn{ height: 48 idle.lbl.text: "Волна" active.lbl.text: "Волна" }
                                            opt_arc_1 := SegBtn{ height: 48 idle.lbl.text: "Разгон" active.lbl.text: "Разгон" }
                                        }
                                        View{
                                            width: Fill height: 48 flow: Right spacing: 4
                                            opt_arc_2 := SegBtn{ height: 48 idle.lbl.text: "Ровно" active.lbl.text: "Ровно" }
                                            opt_arc_3 := SegBtn{ height: 48 idle.lbl.text: "Спад" active.lbl.text: "Спад" }
                                        }
                                        Label{
                                            padding: 0 text: "Темп · BPM"
                                            draw_text.color: #xbbbcc1
                                            draw_text.text_style: theme.font_bold{font_size: 14.0}
                                        }
                                        View{
                                            width: Fill height: 48 flow: Right spacing: 4
                                            opt_tempo_0 := SegBtn{ height: 48 idle.lbl.text: "Любой" active.lbl.text: "Любой" }
                                            opt_tempo_1 := SegBtn{ height: 48 idle.lbl.text: "<105" active.lbl.text: "<105" }
                                        }
                                        View{
                                            width: Fill height: 48 flow: Right spacing: 4
                                            opt_tempo_2 := SegBtn{ height: 48 idle.lbl.text: "105–130" active.lbl.text: "105–130" }
                                            opt_tempo_3 := SegBtn{ height: 48 idle.lbl.text: "130+" active.lbl.text: "130+" }
                                        }
                                    }
                                    mix_options := View{
                                        width: Fill height: Fit flow: Down spacing: 10
                                        Label{
                                            padding: 0 text: "Характер"
                                            draw_text.color: #xbbbcc1
                                            draw_text.text_style: theme.font_bold{font_size: 14.0}
                                        }
                                        View{
                                            width: Fill height: 48 flow: Right spacing: 4
                                            opt_diversity_0 := SegBtn{ height: 48 idle.lbl.text: "Любой" active.lbl.text: "Любой" }
                                            opt_diversity_1 := SegBtn{ height: 48 idle.lbl.text: "Любимое" active.lbl.text: "Любимое" }
                                        }
                                        View{
                                            width: Fill height: 48 flow: Right spacing: 4
                                            opt_diversity_2 := SegBtn{ height: 48 idle.lbl.text: "Новое" active.lbl.text: "Новое" }
                                            opt_diversity_3 := SegBtn{ height: 48 idle.lbl.text: "Хиты" active.lbl.text: "Хиты" }
                                        }
                                        Label{
                                            padding: 0 text: "Язык"
                                            draw_text.color: #xbbbcc1
                                            draw_text.text_style: theme.font_bold{font_size: 14.0}
                                        }
                                        View{
                                            width: Fill height: 48 flow: Right spacing: 4
                                            opt_lang_0 := SegBtn{ height: 48 idle.lbl.text: "Любой" active.lbl.text: "Любой" }
                                            opt_lang_1 := SegBtn{ height: 48 idle.lbl.text: "Русский" active.lbl.text: "Русский" }
                                        }
                                        View{
                                            width: Fill height: 48 flow: Right spacing: 4
                                            opt_lang_2 := SegBtn{ height: 48 idle.lbl.text: "Другой" active.lbl.text: "Другой" }
                                            opt_lang_3 := SegBtn{ height: 48 idle.lbl.text: "Без слов" active.lbl.text: "Без слов" }
                                        }
                                        Label{
                                            padding: 0 text: "Настроение"
                                            draw_text.color: #xbbbcc1
                                            draw_text.text_style: theme.font_bold{font_size: 14.0}
                                        }
                                        View{
                                            width: Fill height: 48 flow: Right spacing: 4
                                            opt_mood_0 := SegBtn{ height: 48 idle.lbl.text: "Любое" active.lbl.text: "Любое" }
                                            opt_mood_1 := SegBtn{ height: 48 idle.lbl.text: "Грустнее" active.lbl.text: "Грустнее" }
                                            opt_mood_2 := SegBtn{ height: 48 idle.lbl.text: "Веселее" active.lbl.text: "Веселее" }
                                        }
                                        Label{
                                            padding: 0 text: "Энергия"
                                            draw_text.color: #xbbbcc1
                                            draw_text.text_style: theme.font_bold{font_size: 14.0}
                                        }
                                        View{
                                            width: Fill height: 48 flow: Right spacing: 4
                                            opt_energy_0 := SegBtn{ height: 48 idle.lbl.text: "Любая" active.lbl.text: "Любая" }
                                            opt_energy_1 := SegBtn{ height: 48 idle.lbl.text: "Спокойно" active.lbl.text: "Спокойно" }
                                            opt_energy_2 := SegBtn{ height: 48 idle.lbl.text: "Бодрее" active.lbl.text: "Бодрее" }
                                        }
                                        SettingsGroup{
                                        mix_private := TogglePreference{ row.name.text: "Инкогнито" press_pad.a11y_name: "Инкогнито" }
                                        mix_child := TogglePreference{ row.name.text: "Детский режим" press_pad.a11y_name: "Детский режим" }
                                        }
                                    }
                                    SettingsGroup{
                                        reduce_ai := TogglePreference{ row.name.text: "Меньше ИИ-треков" press_pad.a11y_name: "Меньше ИИ-треков" }
                                        clean := TogglePreference{ row.name.text: "Без мата" press_pad.a11y_name: "Без мата" }
                                        anchor := TogglePreference{ row.name.text: "По текущему треку" press_pad.a11y_name: "По текущему треку" }
                                    }
                                    genres_title := Label{ width: Fill padding: 0 text: "Жанры и станции" max_lines: 4 text_overflow: Ellipsis draw_text.color: #xf5f5f5 draw_text.text_style: theme.font_bold{font_size: 19.0} }
                                    RoundedView{
                                        width: Fill height: 52 align: Align{y: 0.5} padding: Inset{left: 12 right: 12}
                                        draw_bg.color: #x232325 draw_bg.border_radius: 10.0
                                        station_query := TextInput{
                                            width: Fill height: 36
                                            padding: Inset{left: 2 right: 2 top: 8 bottom: 0}
                                            empty_text: "Поиск по названию или тегу"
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
                                                color_empty: #xbcb7c5
                                            }
                                            draw_cursor +: { color: #xffdc30 }
                                        }
                                    }
                                    View{ width: Fill height: Fit flow: Right spacing: 6
                                        station_find := SubtleBtn{ width: Fill height: 48 label.text: "Найти" }
                                        station_reset := SubtleBtn{ width: Fill height: 48 label.text: "Снять всё" }
                                    }
                                    chosen := Label{ width: Fill padding: 0 text: "" max_lines: 4 text_overflow: Ellipsis draw_text.color: #xf5f5f5 draw_text.text_style: theme.font_bold{font_size: 14.0} }
                                    station_0 := SubtleBtn{ width: Fill height: 48 label.text: "" }
                                    station_1 := SubtleBtn{ width: Fill height: 48 label.text: "" }
                                    station_2 := SubtleBtn{ width: Fill height: 48 label.text: "" }
                                    station_3 := SubtleBtn{ width: Fill height: 48 label.text: "" }
                                    station_pages := View{ width: Fill height: Fit flow: Right spacing: 6
                                        station_prev := SubtleBtn{ width: Fill height: 48 label.text: "Назад" }
                                        station_next := SubtleBtn{ width: Fill height: 48 label.text: "Дальше" }
                                    }
                                    station_total := Label{ width: Fill padding: 0 text: "" max_lines: 4 text_overflow: Ellipsis draw_text.color: #xf5f5f5 draw_text.text_style: theme.font_bold{font_size: 14.0} }
                                    studio_restart := SubtleBtn{ width: Fill height: 48 label.text: "Моя волна заново" }
                                    studio_start := AccentBtn{ width: Fill height: 48 label.text: "Запустить микс" }
                                    studio_status := Label{ width: Fill padding: 0 text: "" max_lines: 4 text_overflow: Ellipsis draw_text.color: #xf5f5f5 draw_text.text_style: theme.font_bold{font_size: 14.0} }
                                    ai_result := View{
                                        width: Fill height: Fit flow: Down spacing: 10
                                        result_open := VioletBtn{ width: Fill height: 48 label.text: "Открыть треки" }
                                        result_save := SubtleBtn{ width: Fill height: 48 label.text: "Сохранить в плейлисты" }
                                    }
                                    wave_extras := View{
                                        width: Fill height: Fit flow: Down spacing: 10
                                        last_station := SubtleBtn{ width: Fill height: 48 label.text: "Продолжить волну" }
                                        Label{
                                            padding: 0 text: "Нейромузыка"
                                            draw_text.color: #xf5f5f5
                                            draw_text.text_style: theme.font_bold{font_size: 19.0}
                                        }
                                        View{
                                            width: Fill height: Fit flow: Right spacing: 6
                                            gen_focus := SubtleBtn{ width: Fill height: 48 label.text: "Вдохновение" }
                                            gen_relax := SubtleBtn{ width: Fill height: 48 label.text: "Спокойствие" }
                                        }
                                        View{
                                            width: Fill height: Fit flow: Right spacing: 6
                                            gen_energy := SubtleBtn{ width: Fill height: 48 label.text: "Бодрость" }
                                            gen_lucky := SubtleBtn{ width: Fill height: 48 label.text: "Мне повезёт" }
                                        }
                                        presets_title := Label{ width: Fill padding: 0 text: "Пресеты и недавние" max_lines: 4 text_overflow: Ellipsis draw_text.color: #xf5f5f5 draw_text.text_style: theme.font_bold{font_size: 19.0} }
                                        preset_next := SubtleBtn{ width: Fill height: 48 label.text: "Выберите волну" }
                                        preset_play := SubtleBtn{ width: Fill height: 48 label.text: "Слушать выбранную волну" }
                                        RoundedView{
                                            width: Fill height: 52 align: Align{y: 0.5} padding: Inset{left: 12 right: 12}
                                            draw_bg.color: #x232325 draw_bg.border_radius: 10.0
                                            preset_name := TextInput{
                                                width: Fill height: 36
                                                padding: Inset{left: 2 right: 2 top: 8 bottom: 0}
                                                empty_text: "Название текущей волны"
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
                                                    color_empty: #xbcb7c5
                                                }
                                                draw_cursor +: { color: #xffdc30 }
                                            }
                                        }
                                        preset_save := SubtleBtn{ width: Fill height: 48 label.text: "Сохранить текущую волну" }
                                        rooms_title := Label{ width: Fill padding: 0 text: "Волна на двоих" max_lines: 4 text_overflow: Ellipsis draw_text.color: #xf5f5f5 draw_text.text_style: theme.font_bold{font_size: 19.0} }
                                        View{ width: Fill height: Fit flow: Right spacing: 6
                                            room_create := SubtleBtn{ width: Fill height: 48 label.text: "Создать" }
                                            room_reload := SubtleBtn{ width: Fill height: 48 label.text: "Обновить" }
                                        }
                                        RoundedView{
                                            width: Fill height: 52 align: Align{y: 0.5} padding: Inset{left: 12 right: 12}
                                            draw_bg.color: #x232325 draw_bg.border_radius: 10.0
                                            room_input := TextInput{
                                                width: Fill height: 36
                                                padding: Inset{left: 2 right: 2 top: 8 bottom: 0}
                                                empty_text: "Ссылка на совместную волну"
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
                                                    color_empty: #xbcb7c5
                                                }
                                                draw_cursor +: { color: #xffdc30 }
                                            }
                                        }
                                        room_join := SubtleBtn{ width: Fill height: 48 label.text: "Войти по ссылке" }
                                        room_info := Label{ width: Fill padding: 0 text: "" max_lines: 4 text_overflow: Ellipsis draw_text.color: #xf5f5f5 draw_text.text_style: theme.font_bold{font_size: 14.0} }
                                        View{ width: Fill height: Fit flow: Right spacing: 6
                                            room_next := SubtleBtn{ width: Fill height: 48 label.text: "Комнаты" }
                                            room_play := VioletBtn{ width: Fill height: 48 label.text: "Слушать" }
                                        }
                                    }
                                }
                            }

                            page_stats := ScrollYView{
                                visible: false
                                width: Fill height: Fill
                                flow: Down
                                View{
                                    width: Fill height: Fit
                                    padding: Inset{left: 18 right: 18 top: 12 bottom: 32}
                                    flow: Down spacing: 14
                                    btn_stats_back := GlassPill{ height: 48 label.text: "Назад" }
                                    stats_heading := Label{
                                        width: Fill padding: 0 text: "Статистика"
                                        max_lines: 1 text_overflow: Ellipsis
                                        draw_text.color: #xfafafa
                                        draw_text.text_style: theme.font_bold{font_size: 31.0}
                                    }
                                    View{
                                        width: Fill height: 48
                                        flow: Right spacing: 5
                                        range_0 := SegBtn{ height: 48 idle.lbl.text: "7 дней" active.lbl.text: "7 дней" }
                                        range_1 := SegBtn{ height: 48 idle.lbl.text: "30 дней" active.lbl.text: "30 дней" }
                                        range_2 := SegBtn{ height: 48 idle.lbl.text: "Всё время" active.lbl.text: "Всё время" }
                                    }
                                    RoundedView{
                                        width: Fill height: Fit
                                        padding: Inset{left: 16 right: 16 top: 16 bottom: 16}
                                        draw_bg.color: #xffdc30
                                        draw_bg.border_radius: 16.0
                                        flow: Down spacing: 10
                                        stats_hours := Label{
                                            width: Fill padding: 0 text: "Загрузка…"
                                            max_lines: 1 text_overflow: Ellipsis
                                            draw_text.color: #x242426
                                            draw_text.text_style: theme.font_bold{font_size: 42.0}
                                        }
                                        stats_counts := Label{
                                            width: Fill padding: 0 text: ""
                                            max_lines: 3 text_overflow: Ellipsis
                                            draw_text.color: #x212123
                                            draw_text.text_style: theme.font_bold{font_size: 14.0}
                                        }
                                        HourChart{}
                                        View{
                                            width: Fill height: Fit flow: Right
                                            Label{ padding: 0 text: "00" draw_text.color: #x343436 }
                                            Filler{}
                                            Label{ padding: 0 text: "06" draw_text.color: #x343436 }
                                            Filler{}
                                            Label{ padding: 0 text: "12" draw_text.color: #x343436 }
                                            Filler{}
                                            Label{ padding: 0 text: "18" draw_text.color: #x343436 }
                                            Filler{}
                                            Label{ padding: 0 text: "23" draw_text.color: #x343436 }
                                        }
                                        stats_details := Label{
                                            width: Fill padding: 0 text: ""
                                            max_lines: 3 text_overflow: Ellipsis
                                            draw_text.color: #xb69618
                                            draw_text.text_style: theme.font_bold{font_size: 13.0}
                                        }
                                    }
                                    stats_rankings := View{
                                        visible: false width: Fill height: Fit
                                        flow: Down spacing: 14
                                        heading_tracks := Label{
                                            width: Fill padding: 0 text: "Топ треков"
                                            max_lines: 1 text_overflow: Ellipsis
                                            draw_text.color: #xfafafa
                                            draw_text.text_style: theme.font_bold{font_size: 19.0}
                                        }
                                        RoundedView{
                                            width: Fill height: Fit
                                            padding: Inset{left: 16 right: 16 top: 16 bottom: 16}
                                            draw_bg.color: #x161618
                                            draw_bg.border_radius: 10.0
                                            flow: Down spacing: 10
                                            rank_tracks_0 := RankingRow{}
                                            rank_tracks_1 := RankingRow{}
                                            rank_tracks_2 := RankingRow{}
                                            rank_tracks_3 := RankingRow{}
                                            rank_tracks_4 := RankingRow{}
                                            rank_tracks_5 := RankingRow{}
                                            rank_tracks_6 := RankingRow{}
                                            rank_tracks_7 := RankingRow{}
                                            rank_tracks_8 := RankingRow{}
                                            rank_tracks_9 := RankingRow{}
                                        }
                                        heading_artists := Label{
                                            width: Fill padding: 0 text: "Топ артистов"
                                            max_lines: 1 text_overflow: Ellipsis
                                            draw_text.color: #xfafafa
                                            draw_text.text_style: theme.font_bold{font_size: 19.0}
                                        }
                                        RoundedView{
                                            width: Fill height: Fit
                                            padding: Inset{left: 16 right: 16 top: 16 bottom: 16}
                                            draw_bg.color: #x161618
                                            draw_bg.border_radius: 10.0
                                            flow: Down spacing: 10
                                            rank_artists_0 := RankingRow{}
                                            rank_artists_1 := RankingRow{}
                                            rank_artists_2 := RankingRow{}
                                            rank_artists_3 := RankingRow{}
                                            rank_artists_4 := RankingRow{}
                                            rank_artists_5 := RankingRow{}
                                            rank_artists_6 := RankingRow{}
                                            rank_artists_7 := RankingRow{}
                                            rank_artists_8 := RankingRow{}
                                            rank_artists_9 := RankingRow{}
                                        }
                                        heading_skips := Label{
                                            width: Fill padding: 0 text: "Часто пропускаете"
                                            max_lines: 1 text_overflow: Ellipsis
                                            draw_text.color: #xfafafa
                                            draw_text.text_style: theme.font_bold{font_size: 19.0}
                                        }
                                        RoundedView{
                                            width: Fill height: Fit
                                            padding: Inset{left: 16 right: 16 top: 16 bottom: 16}
                                            draw_bg.color: #x161618
                                            draw_bg.border_radius: 10.0
                                            flow: Down spacing: 10
                                            rank_skips_0 := RankingRow{}
                                            rank_skips_1 := RankingRow{}
                                            rank_skips_2 := RankingRow{}
                                            rank_skips_3 := RankingRow{}
                                            rank_skips_4 := RankingRow{}
                                            rank_skips_5 := RankingRow{}
                                            rank_skips_6 := RankingRow{}
                                            rank_skips_7 := RankingRow{}
                                        }
                                        heading_hours := Label{
                                            width: Fill padding: 0 text: "По часам"
                                            max_lines: 1 text_overflow: Ellipsis
                                            draw_text.color: #xfafafa
                                            draw_text.text_style: theme.font_bold{font_size: 19.0}
                                        }
                                        RoundedView{
                                            width: Fill height: Fit
                                            padding: Inset{left: 16 right: 16 top: 16 bottom: 16}
                                            draw_bg.color: #x161618
                                            draw_bg.border_radius: 10.0
                                            flow: Down spacing: 10
                                            rank_hours_0 := Label{
                                                width: Fill padding: 0 text: ""
                                                max_lines: 2 text_overflow: Ellipsis
                                                draw_text.color: #xf5f5f5
                                                draw_text.text_style: theme.font_bold{font_size: 13.0}
                                            }
                                            rank_hours_1 := Label{
                                                width: Fill padding: 0 text: ""
                                                max_lines: 2 text_overflow: Ellipsis
                                                draw_text.color: #xf5f5f5
                                                draw_text.text_style: theme.font_bold{font_size: 13.0}
                                            }
                                            rank_hours_2 := Label{
                                                width: Fill padding: 0 text: ""
                                                max_lines: 2 text_overflow: Ellipsis
                                                draw_text.color: #xf5f5f5
                                                draw_text.text_style: theme.font_bold{font_size: 13.0}
                                            }
                                            rank_hours_3 := Label{
                                                width: Fill padding: 0 text: ""
                                                max_lines: 2 text_overflow: Ellipsis
                                                draw_text.color: #xf5f5f5
                                                draw_text.text_style: theme.font_bold{font_size: 13.0}
                                            }
                                            rank_hours_4 := Label{
                                                width: Fill padding: 0 text: ""
                                                max_lines: 2 text_overflow: Ellipsis
                                                draw_text.color: #xf5f5f5
                                                draw_text.text_style: theme.font_bold{font_size: 13.0}
                                            }
                                            rank_hours_5 := Label{
                                                width: Fill padding: 0 text: ""
                                                max_lines: 2 text_overflow: Ellipsis
                                                draw_text.color: #xf5f5f5
                                                draw_text.text_style: theme.font_bold{font_size: 13.0}
                                            }
                                            rank_hours_6 := Label{
                                                width: Fill padding: 0 text: ""
                                                max_lines: 2 text_overflow: Ellipsis
                                                draw_text.color: #xf5f5f5
                                                draw_text.text_style: theme.font_bold{font_size: 13.0}
                                            }
                                            rank_hours_7 := Label{
                                                width: Fill padding: 0 text: ""
                                                max_lines: 2 text_overflow: Ellipsis
                                                draw_text.color: #xf5f5f5
                                                draw_text.text_style: theme.font_bold{font_size: 13.0}
                                            }
                                        }
                                    }
                                    btn_tracking := SubtleBtn{ width: Fill height: 48 label.text: "Сбор статистики" }
                                    stats_note := Label{
                                        width: Fill padding: 0 text: "Только на этом устройстве"
                                        max_lines: 1 text_overflow: Ellipsis
                                        draw_text.color: #x99999f
                                        draw_text.text_style: theme.font_bold{font_size: 12.0}
                                    }
                                }
                            }

                            page_jam := ScrollYView{
                                visible: false
                                width: Fill height: Fill
                                flow: Down
                                View{
                                    width: Fill height: Fit
                                    padding: Inset{left: 18 right: 18 top: 12 bottom: 32}
                                    flow: Down spacing: 14
                                    jam_heading := Label{
                                        width: Fill padding: 0 text: "Noctune Jam"
                                        max_lines: 1 text_overflow: Ellipsis
                                        draw_text.color: #xfafafa
                                        draw_text.text_style: theme.font_bold{font_size: 31.0}
                                    }
                                    jam_role := Label{
                                        width: Fill padding: 0 text: "Слушайте вместе"
                                        max_lines: 1 text_overflow: Ellipsis
                                        draw_text.color: #xffdc30
                                        draw_text.text_style: theme.font_bold{font_size: 16.0}
                                    }
                                    jam_lobby := View{
                                        width: Fill height: Fit flow: Down spacing: 10
                                        btn_host := AccentBtn{ width: Fill height: 48 label.text: "Создать комнату" }
                                        btn_lan := SubtleBtn{ width: Fill height: 48 label.text: "Создать в локальной сети" }
                                        join_title := Label{
                                            width: Fill padding: 0 text: "Войти по коду или адресу"
                                            max_lines: 1 text_overflow: Ellipsis
                                            draw_text.color: #xfafafa
                                            draw_text.text_style: theme.font_bold{font_size: 15.0}
                                        }
                                        RoundedView{
                                            width: Fill height: Fit
                                            padding: Inset{left: 16 right: 16 top: 16 bottom: 16}
                                            draw_bg.color: #x161618
                                            draw_bg.border_radius: 10.0
                                            flow: Down spacing: 10
                                            jam_input := TextInput{
                                                width: Fill height: 36
                                                padding: Inset{left: 2 right: 2 top: 8 bottom: 0}
                                                empty_text: "NOCT-XXXX-XXXX или ws://…"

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
                                                    color_empty: #xaaa6bf
                                                }
                                                draw_cursor +: { color: #xffdc30 }
                                            }
                                        }
                                        btn_join := VioletBtn{ width: Fill height: 48 label.text: "Присоединиться" }
                                    }
                                    jam_live := View{
                                        width: Fill height: Fit flow: Down spacing: 12
                                        visible: false
                                        RoundedView{
                                            width: Fill height: Fit
                                            padding: Inset{left: 16 right: 16 top: 16 bottom: 16}
                                            draw_bg.color: #xececef
                                            draw_bg.border_radius: 16.0
                                            flow: Down spacing: 10
                                            jam_address := Label{
                                                width: Fill padding: 0 text: ""
                                                max_lines: 3 text_overflow: Ellipsis
                                                draw_text.color: #x122c51
                                                draw_text.text_style: theme.font_bold{font_size: 23.0}
                                            }
                                            jam_connections := Label{
                                                width: Fill padding: 0 text: ""
                                                max_lines: 2 text_overflow: Ellipsis
                                                draw_text.color: #x122c51
                                                draw_text.text_style: theme.font_bold{font_size: 13.0}
                                            }
                                            View{
                                                width: Fill height: 72
                                                show_bg: true
                                                draw_bg +: {
                                                    pixel: fn() {
                                                        let u = self.pos.x
                                                        let v = self.pos.y
                                                        let blue = vec3(0.718, 0.827, 1.0)
                                                        let a = 0.53 + 0.32 * sin(u * 4.7 + 0.55)
                                                        let b = 0.60 - 0.24 * cos(u * 4.8)
                                                        let first = mix(blue, vec3(0.10, 0.34, 0.43), smoothstep(a, a + 0.02, v))
                                                        let second = mix(first, vec3(0.30, 0.53, 0.76), smoothstep(b, b + 0.02, v))
                                                        let edge = smoothstep(0.0, 0.06, u) * (1.0 - smoothstep(0.94, 1.0, u))
                                                        let col = mix(blue, second, edge * (1.0 - smoothstep(0.87, 1.0, v)))
                                                        return vec4(col.x, col.y, col.z, 1.0)
                                                    }
                                                }
                                            }
                                        }
                                        jam_status := Label{
                                            width: Fill padding: 0 text: ""
                                            max_lines: 4 text_overflow: Ellipsis
                                            draw_text.color: #x99999f
                                            draw_text.text_style: theme.font_bold{font_size: 13.0}
                                        }
                                        btn_jam_queue := AccentBtn{ width: Fill height: 52 label.text: "Общая очередь" }
                                        btn_leave := SubtleBtn{ width: Fill height: 52 label.text: "Выйти" label.draw_text.color: #xffa6bb }
                                        jam_help := Label{
                                            width: Fill padding: 0 text: ""
                                            max_lines: 4 text_overflow: Ellipsis
                                            draw_text.color: #xbbbcc1
                                            draw_text.text_style: theme.font_bold{font_size: 13.0}
                                        }
                                    }
                                    btn_enable_jam := SubtleBtn{ width: Fill height: 48 label.text: "Включить Jam" }
                                }
                            }

                            // --- TAB 0: HOME (UNIFIED SCROLL + LIVING WAVE ORB) ---
                            page_home := ScrollYView{
                                visible: true
                                width: Fill height: Fill
                                flow: Down spacing: 0

                                View{
                                    width: Fill height: Fit
                                    flow: Down spacing: 0
                                    padding: Inset{top: 6 bottom: 28}

                                    View{
                                        width: Fill height: 62
                                        padding: Inset{left: 20 right: 16}
                                        flow: Right align: Align{y: 0.5}
                                        brand := Label{
                                            width: Fill padding: 0 text: "Noctune" draw_text.color: #xffdc30 draw_text.text_style: theme.font_bold{font_size: 21.0}
                                        }
                                        shortcut_stats := TabItem{
                                            width: Fit height: 48
                                            View{ width: Fit height: Fit flow: Right spacing: 6 align: Center
                                                IconStatsOn{}
                                                Label{ padding: 0 text: "Итоги" draw_text.color: #xffffff draw_text.text_style: theme.font_bold{font_size: 12.0} }
                                            }
                                            press_pad := TouchPad{}
                                        }

                                    }
                                    wave_stage := View{
                                        width: Fill height: 352
                                        flow: Overlay
                                        align: Center
                                        show_bg: true
                                        cursor: MouseCursor.Hand
                                        draw_bg.color: #x000000

                                        CachedView{width: Fill height: Fill dpi_factor: 0.75 wave_orb := WaveOrb{}}


                                        View{
                                            width: Fill height: Fill
                                            flow: Down spacing: 14
                                            align: Center
                                            padding: Inset{top: 18 bottom: 14}

                                            wave_tap_center := View{
                                                width: Fit height: Fit
                                                flow: Down spacing: 22
                                                align: Center
                                                cursor: MouseCursor.Hand

                                                wave_title_lbl := Label{
                                                    padding: 0 text: "Моя волна"
                                                    draw_text.color: #xffffff
                                                    draw_text.text_style: theme.font_bold{font_size: 32.0}
                                                }
                                                wave_play_disc := RoundedView{
                                                    width: 80 height: 80 align: Center flow: Overlay
                                                    draw_bg.color: #xffdc30 draw_bg.border_radius: 20.0
                                                    wave_pad := TouchPad{a11y_name: "Моя волна, воспроизведение или пауза"}
                                                    wave_play_ico := View{ visible: true width: Fit height: Fit IconPlayDark{ width: 36 height: 36 } }
                                                    wave_pause_ico := View{ visible: false width: Fit height: Fit IconPauseDark{ width: 32 height: 32 } }
                                                }
                                            }

                                            wave_sub_lbl := Label{
                                                visible: false
                                                padding: 0
                                                max_lines: 1 text_overflow: Ellipsis
                                                text: "Бесконечный поток под ваш вкус"
                                                draw_text.color: #xebe6e0
                                                draw_text.text_style: theme.font_regular{font_size: 12.5}
                                            }

                                            wave_resume := RoundedView{
                                                visible: false width: Fill height: 58
                                                margin: Inset{left: 20 right: 20}
                                                flow: Right align: Align{y: 0.5}
                                                padding: Inset{left: 14 right: 5}
                                                draw_bg.color: #x1e1e21ed draw_bg.border_radius: 14.5
                                                btn_wave_resume := TabItem{
                                                    height: 54
                                                    View{
                                                        width: Fill height: Fit flow: Right spacing: 12 align: Align{y: 0.5}
                                                        IconPlayWhite{width: 18 height: 18}
                                                        View{
                                                            width: Fill height: Fit flow: Down spacing: 3
                                                            resume_title := Label{
                                                                width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                                                draw_text.color: #xffffff draw_text.text_style: theme.font_bold{font_size: 13.0}
                                                            }
                                                            resume_artist := Note{max_lines: 1 text_overflow: Ellipsis}
                                                        }
                                                    }
                                                    press_pad := TouchPad{}
                                                }
                                                btn_wave_like := TabItem{
                                                    width: 48 height: 52
                                                    liked := View{visible: false width: Fit height: Fit IconHeartFilled{}}
                                                    unliked := View{width: Fit height: Fit IconHeartOutline{}}
                                                    press_pad := TouchPad{}
                                                }
                                            }
                                            btn_wave_tune := RoundedView{
                                                flow: Overlay
                                                width: Fit height: 48
                                                padding: Inset{left: 15 right: 15}
                                                align: Center
                                                cursor: MouseCursor.Hand
                                                draw_bg.color: #x151517cc
                                                draw_bg.border_radius: 11.0
                                                draw_bg.border_size: 1.0
                                                draw_bg.border_color: #x363644
                                                Label{
                                                    padding: 0
                                                    text: "Настроить волну"
                                                    draw_text.color: #xf2f2f6
                                                    draw_text.text_style: theme.font_regular{font_size: 12.5}
                                                }
                                                press_pad := TouchPad{}
                                            }
                                        }
                                    }

                                    // Section 1: "Для вас" (hidden until loaded so zero blank gap!)
                                    editorial_section := View{
                                        visible: false
                                        width: Fill height: Fit
                                        flow: Down spacing: 0
                                        View{
                                            width: Fill height: Fit
                                            padding: Inset{left: 16 right: 16 top: 6 bottom: 12}
                                            Label{
                                                padding: 0
                                                text: "Для вас"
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
                                        draw_bg.color: #x161618
                                        draw_bg.border_radius: 7.0
                                        draw_bg.border_size: 1.0
                                        draw_bg.border_color: #x1e1e26

                                        row_home_likes := CollectionRow{
                                            content.icon_box +: { draw_bg.color: #x2c141c IconHeartFilled{} }
                                            content.body.title.text: "Мне нравится"
                                            content.body.sub.text: "Любимые треки"
                                        }
                                        View{ width: Fill height: 1 padding: Inset{left: 64} SolidView{ width: Fill height: 1 draw_bg.color: #x1c1c24 } }
                                        go_ai := CollectionRow{
                                            content.icon_box +: { draw_bg.color: #x372e46 IconArtwork{} }
                                            content.body.title.text: "Плейлист с ИИ"
                                            content.body.sub.text: "Создать по описанию"
                                            press_pad.a11y_name: "Создать плейлист с ИИ"
                                        }
                                        SolidView{ width: Fill height: 1 draw_bg.color: #x1c1c24 }
                                        row_home_dj := CollectionRow{
                                            content.icon_box +: { draw_bg.color: #x28200f IconDjGold{} }
                                            content.body.title.text: "DJ-сет"
                                            content.body.sub.text: "Плавные переходы"
                                        }
                                        View{ width: Fill height: 1 padding: Inset{left: 64} SolidView{ width: Fill height: 1 draw_bg.color: #x1c1c24 } }
                                        row_home_smart := CollectionRow{
                                            content.icon_box +: { draw_bg.color: #x1d172c IconShuffleViolet{} }
                                            content.body.title.text: "Умный микс"
                                            content.body.sub.text: "Любимое и новое"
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

                                ScreenBar{
                                    padding: Inset{left: 16 right: 16}
                                    ScreenTitle{ text: "Поиск" draw_text.text_style: theme.font_bold{font_size: 25.0} }

                                }

                                RoundedView{
                                    width: Fill height: 56
                                    margin: Inset{left: 16 right: 16 top: 0 bottom: 4}
                                    padding: Inset{left: 12 right: 7}
                                    flow: Right spacing: 8
                                    align: Align{y: 0.5}
                                    draw_bg.color: #x292431
                                    draw_bg.border_radius: 14.0
                                    draw_bg.border_size: 0.0
                                    draw_bg.border_color: #x23232e

                                    IconSearchOff{}
                                    search_input := TextInput{
                                        width: Fill height: 48
                                        padding: Inset{left: 2 right: 2 top: 0 bottom: 0}
                                        empty_text: "Трек, артист или альбом"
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
                                            color_empty: #xbcb7c5
                                        }
                                        draw_cursor +: { color: #xffdc30 }
                                    }
                                    clear_search := HeaderIcon{
                                        visible: false
                                        Vector{
                                            width: 24 height: 24 viewbox: vec4(0 0 24 24)
                                            Path{d: "M6 6L18 18M6 18L18 6" fill: false stroke: #xf4ecfc stroke_width: 2 stroke_linecap: "round"}
                                        }
                                        press_pad.a11y_name: "Очистить"
                                    }
                                }

                                View{
                                    width: Fill height: 58
                                    flow: Right spacing: 0
                                    padding: Inset{left: 12 right: 12}
                                    filter_0 := SegChip{ idle.lbl.text: "Треки" active.lbl.text: "Треки" press_pad.a11y_name: "Треки" }
                                    Filler{}
                                    filter_1 := SegChip{ idle.lbl.text: "Артисты" active.lbl.text: "Артисты" press_pad.a11y_name: "Артисты" }
                                    Filler{}
                                    filter_2 := SegChip{ idle.lbl.text: "Альбомы" active.lbl.text: "Альбомы" press_pad.a11y_name: "Альбомы" }
                                    Filler{}
                                    filter_3 := SegChip{ idle.lbl.text: "Плейлисты" active.lbl.text: "Плейлисты" press_pad.a11y_name: "Плейлисты" }
                                }
                                search_list := mod.widgets.SearchList{}
                            }

                            // --- TAB 2: LIBRARY ---
                            page_library := View{
                                visible: false
                                width: Fill height: Fill
                                flow: Down spacing: 0

                                ScreenBar{
                                    padding: Inset{left: 16 right: 16}
                                    btn_lib_back := HeaderIcon{
                                        visible: false IconBack{} press_pad.a11y_name: "Назад"
                                    }
                                    lib_header_label := ScreenTitle{ text: "Медиатека" draw_text.text_style: theme.font_bold{font_size: 23.0} }
                                }

                                View{
                                    width: Fill height: 58
                                    padding: Inset{left: 12 right: 12 top: 0 bottom: 10}
                                    flow: Right spacing: 0
                                    btn_lib_likes := SegChip{ idle.lbl.text: "Любимые" active.lbl.text: "Любимые" press_pad.a11y_name: "Любимые" }
                                    Filler{}
                                    btn_lib_playlists := SegChip{ idle.lbl.text: "Плейлисты" active.lbl.text: "Плейлисты" press_pad.a11y_name: "Плейлисты" }
                                    Filler{}
                                    btn_lib_offline := SegChip{ idle.lbl.text: "Офлайн" active.lbl.text: "Офлайн" press_pad.a11y_name: "Офлайн" }
                                    Filler{}
                                    btn_lib_history := SegChip{ idle.lbl.text: "История" active.lbl.text: "История" press_pad.a11y_name: "История" }
                                }

                                folder_controls := RoundedView{
                                    visible: false width: Fill height: Fit
                                    margin: Inset{left: 16 right: 16 bottom: 10}
                                    padding: Inset{left: 12 right: 4 top: 4 bottom: 4}
                                    draw_bg.color: #x161618 draw_bg.border_radius: 10.0
                                    flow: Down spacing: 4
                                    folder_name := TextInput{
                                        width: Fill height: 48
                                        padding: Inset{left: 4 right: 4 top: 12 bottom: 0}
                                        empty_text: "Название папки"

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
                                            color_empty: #x99999f
                                        }
                                        draw_cursor +: { color: #xffdc30 }
                                    }
                                    btn_folder_save := AccentBtn{ width: Fill height: 48 label.text: "Создать папку" }
                                }
                                remove_empty_folder := SubtleBtn{
                                    visible: false width: Fill height: 46
                                    margin: Inset{left: 16 right: 16 bottom: 8}
                                    label.text: "Удалить пустую папку" label.draw_text.color: #xffa6bb
                                }
                                library_controls := View{
                                    width: Fill height: Fit
                                    padding: Inset{left: 16 right: 16 top: 0 bottom: 10}
                                    flow: Right spacing: 8
                                    btn_lib_play := AccentBtn{
                                        width: Fill height: 48 padding: 0 label.text: ""
                                        View{width: Fit height: Fit flow: Right spacing: 4 align: Align{y: 0.5}
                                            IconPlayDark{}
                                            Label{padding: 0 text: "Слушать" draw_text.color: #x19121d draw_text.text_style: theme.font_bold{font_size: 13.0}}
                                        }
                                        press_pad.a11y_name: "Слушать"
                                    }
                                    btn_lib_mix := SubtleBtn{ width: Fill height: 48 label.text: "Режимы" press_pad.a11y_name: "Режимы воспроизведения" }
                                }

                                library_list := mod.widgets.LibraryList{}
                            }

                            // Queue belongs to playback. Setup and destructive actions have their own surfaces.
                            page_queue := View{
                                visible: false width: Fill height: Fill flow: Down
                                ScreenBar{
                                    btn_queue_back := HeaderIcon{
                                        IconBack{} press_pad.a11y_name: "Назад"
                                    }
                                    ScreenTitle{ text: "Очередь" }
                                    btn_queue_dj := HeaderIcon{
                                        width: 80
                                        Label{ padding: 0 text: "Сведение" draw_text.color: #xffe1a6 draw_text.text_style: theme.font_bold{font_size: 12.0} }
                                        press_pad.a11y_name: "Настройки сведения"
                                    }
                                    btn_queue_more := HeaderIcon{
                                        IconMore{} press_pad.a11y_name: "Действия с очередью"
                                    }
                                }

                                queue_now := View{
                                    visible: false width: Fill height: Fit
                                    flow: Down spacing: 8
                                    padding: Inset{left: 16 right: 16 top: 10 bottom: 14}
                                    queue_now_state := ScreenKicker{ text: "Сейчас играет" }
                                    RoundedView{
                                        width: Fill height: 72 flow: Right align: Align{y: 0.5}
                                        draw_bg.color: #x302a25 draw_bg.border_radius: 10.0
                                        padding: Inset{left: 14 right: 8}
                                        btn_queue_player := View{
                                            width: Fill height: Fill flow: Overlay
                                            View{
                                                width: Fill height: Fill flow: Right spacing: 12 align: Align{y: 0.5}
                                                RoundedView{
                                                    width: 44 height: 44 flow: Overlay align: Center
                                                    draw_bg.color: #x514128 draw_bg.border_radius: 9.0
                                                    IconArtwork{}
                                                    queue_now_cover := Image{
                                                        visible: false width: 44 height: 44
                                                        fit: ImageFit.CropToFill draw_bg.border_radius: 9.0
                                                    }
                                                }
                                                View{
                                                    width: Fill height: Fit flow: Down spacing: 4
                                                    queue_now_title := Label{
                                                        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                                        text: "" draw_text.color: #xfffff4
                                                        draw_text.text_style: theme.font_bold{font_size: 15.0}
                                                    }
                                                    queue_now_artist := Label{
                                                        width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                                        text: "" draw_text.color: #xd7c9b9
                                                        draw_text.text_style: theme.font_regular{font_size: 13.0}
                                                    }
                                                }
                                            }
                                            press_pad := TouchPad{ a11y_name: "Открыть текущий трек в плеере" }
                                        }
                                        btn_queue_transport := HeaderIcon{
                                            queue_play_icon := View{ visible: true width: Fit height: Fit IconPlayWhite{} }
                                            queue_pause_icon := View{ visible: false width: Fit height: Fit IconPauseWhite{} }
                                            press_pad.a11y_name: "Воспроизвести или поставить на паузу"
                                        }
                                    }
                                }

                                queue_form := RoundedView{
                                    visible: false width: Fill height: Fit
                                    margin: Inset{left: 16 right: 16 bottom: 12}
                                    padding: Inset{left: 14 right: 14 top: 16 bottom: 12}
                                    draw_bg.color: #x252129 draw_bg.border_radius: 10.0
                                    flow: Down spacing: 8
                                    ScreenKicker{ text: "Сохранить как плейлист" }
                                    queue_name := TextInput{
                                        width: Fill height: 52
                                        padding: Inset{left: 12 right: 12 top: 13}
                                        empty_text: "Название плейлиста"
                                        return_key_type: Done
                                    }
                                    View{
                                        width: Fill height: Fit flow: Right spacing: 8
                                        Filler{}
                                        btn_cancel_queue := GlassPill{ label.text: "Отмена" }
                                        btn_confirm_queue := AccentBtn{ label.text: "Сохранить" }
                                    }
                                }

                                View{
                                    width: Fill height: 44 flow: Right align: Align{y: 0.5}
                                    padding: Inset{left: 16 right: 16}
                                    queue_list_title := ScreenKicker{ width: Fill text: "Далее" }
                                    queue_count_label := Note{ width: Fit text: "" }
                                }
                                SolidView{ width: Fill height: 1 draw_bg.color: #x302c35 }
                                btn_queue_upcoming := GlassPill{
                                    visible: false width: Fill
                                    margin: Inset{left: 16 right: 16 top: 6 bottom: 6}
                                    label.text: "Вернуться к следующим трекам"
                                }
                                queue_list := mod.widgets.QueueList{}
                            }

                            page_dj := View{
                                visible: false width: Fill height: Fill flow: Down
                                ScreenBar{
                                    btn_dj_back := HeaderIcon{
                                        IconBack{} press_pad.a11y_name: "К очереди"
                                    }
                                    ScreenTitle{ text: "DJ-сведение" }
                                }
                                dj_guest_help := Note{
                                    visible: false padding: Inset{left: 16 right: 16 top: 20}
                                    text: "Сведением управляет ведущий Jam."
                                }
                                dj_body := ScrollYView{
                                    width: Fill height: Fill flow: Down
                                    View{
                                        width: Fill height: Fit flow: Down spacing: 10
                                        padding: Inset{left: 16 right: 16 top: 8 bottom: 24}
                                        Note{ text: "Настройте, как один трек переходит в другой." }
                                        RoundedView{
                                            width: Fill height: Fit flow: Down
                                            padding: Inset{left: 12 right: 12 top: 2 bottom: 2}
                                            draw_bg.color: #x211e26 draw_bg.border_radius: 10.0
                                            btn_dj_toggle := DjSwitchRow{
                                                row.name.text: "Автосведение"
                                                press_pad.a11y_name: "Автоматическое сведение"
                                            }
                                            SolidView{ width: Fill height: 1 draw_bg.color: #x35313b }
                                            btn_dj_style := Preference{
                                                row.name.text: "Тип перехода"
                                                row.value.text: "Авто"
                                            }
                                            SolidView{ width: Fill height: 1 draw_bg.color: #x35313b }
                                            btn_dj_mode := Preference{
                                                row.name.text: "Начало"
                                                row.value.text: "В середине"
                                            }
                                            SolidView{ width: Fill height: 1 draw_bg.color: #x35313b }
                                            btn_seconds := Preference{
                                                row.name.text: "Длительность"
                                                row.value.width: 64
                                                row.value.text: "8 с"
                                            }
                                            SolidView{ width: Fill height: 1 draw_bg.color: #x35313b }
                                            btn_dj_bpm := DjSwitchRow{
                                                row.name.text: "Выровнять темп"
                                                press_pad.a11y_name: "Синхронизация темпа"
                                            }
                                        }
                                        SectionTitle{ text: "Очередь" }
                                        btn_dj_mix_now := AccentBtn{ width: Fill label.text: "Свести со следующим треком" }
                                        btn_sort_mix := SubtleBtn{ width: Fill label.text: "Подобрать порядок треков" }
                                        dj_status_label := Note{ text: "" }
                                    }
                                }
                            }

                            // --- TAB 4: SETTINGS (UNCLIPPED INNER WRAPPER + CRISP 14pt CARDS) ---
                            page_settings := View{
                                visible: false width: Fill height: Fill flow: Down
                                ScreenBar{
                                    padding: Inset{left: 16 right: 16}
                                    ScreenTitle{ text: "Настройки" draw_text.text_style: theme.font_bold{font_size: 24.0} }
                                }
                                ScrollYView{
                                    width: Fill height: Fill flow: Down
                                    View{
                                        width: Fill height: Fit
                                        flow: Down spacing: 6
                                        padding: Inset{left: 16 right: 16 top: 8 bottom: 28}

                                    // Account Card
                                    RoundedView{
                                        width: Fill height: Fit
                                        padding: Inset{left: 16 right: 14 top: 14 bottom: 14}
                                        flow: Right spacing: 10
                                        align: Align{y: 0.5}
                                        draw_bg.color: #x161618
                                        draw_bg.border_radius: 7.0
                                        draw_bg.border_size: 1.0
                                        draw_bg.border_color: #x1e1e26

                                        View{
                                            width: Fill height: Fit
                                            flow: Down spacing: 3
                                            Label{
                                                padding: 0
                                                text: "Яндекс ID"
                                                draw_text.color: #x99999f
                                                draw_text.text_style: theme.font_regular{font_size: 11.5}
                                            }
                                            account_label := Label{
                                                width: Fill padding: 0
                                                max_lines: 1 text_overflow: Ellipsis
                                                text: "Мой профиль"
                                                draw_text.color: #xffffff
                                                draw_text.text_style: theme.font_bold{font_size: 15.0}
                                            }
                                        }
                                        btn_account_action := SubtleBtn{ height: 48 label.text: "Выйти" }
                                    }

                                    SettingsHeading{text: "Звук"}
                                    SettingsGroup{
                                        pref_quality := Preference{ row.name.text: "Качество" row.value.text: "FLAC" press_pad.a11y_name: "Качество" }
                                        SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                                        btn_norm_toggle := TogglePreference{ row.name.text: "Выровнять громкость" press_pad.a11y_name: "Выровнять громкость" }
                                        SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                                        pref_fade := Preference{ row.name.text: "Кроссфейд" row.value.text: "Выкл" press_pad.a11y_name: "Кроссфейд" }
                                        SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                                        open_eq := Preference{ row.name.text: "Эквалайзер" row.value.text: "Ровно" press_pad.a11y_name: "Эквалайзер" }
                                    }
                                    SettingsHeading{text: "Оформление"}
                                    SettingsGroup{
                                        pref_accent := Preference{ row.name.text: "Акцент" row.value.text: "Золото" press_pad.a11y_name: "Акцент" }
                                        SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                                        pref_bg := Preference{ row.name.text: "Фон" row.value.text: "Чёрный" press_pad.a11y_name: "Фон" }
                                        SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                                        pref_reset_colors := Preference{ row.name.text: "Цвета по умолчанию" row.value.text: "Сбросить" press_pad.a11y_name: "Цвета по умолчанию" }
                                        SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                                        pref_motion := TogglePreference{ row.name.text: "Меньше движения" press_pad.a11y_name: "Меньше движения" }
                                    }
                                    motion_hint := Note{visible: false text: "Снег и анимация кота приостановлены."}
                                    SettingsHeading{text: "Текст песен"}
                                    SettingsGroup{
                                        pref_follow := TogglePreference{ row.name.text: "Следить за текстом" press_pad.a11y_name: "Следить за текстом" }
                                        SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                                        pref_offset := Preference{ row.name.text: "Сдвиг текста" row.value.text: "0 мс" press_pad.a11y_name: "Сдвиг текста" }
                                    }
                                    SettingsHeading{text: "Память"}
                                    SettingsGroup{
                                        pref_offline := Preference{ row.name.text: "Загрузки" row.value.text: "—" press_pad.a11y_name: "Загрузки" }
                                        SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                                        pref_budget := Preference{ row.name.text: "Лимит обложек" row.value.text: "1 ГБ" press_pad.a11y_name: "Лимит обложек" }
                                        SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                                        pref_clear := Preference{ row.name.text: "Очистить кэш" row.value.text: "—" press_pad.a11y_name: "Очистить кэш" }
                                    }
                                    Note{text: "Очистка кэша не удаляет скачанную музыку."}
                                    SettingsHeading{text: "Устройства и данные"}
                                    SettingsGroup{
                                        pref_ynison := TogglePreference{ row.name.text: "Устройства Яндекса" press_pad.a11y_name: "Устройства Яндекса" }
                                        SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                                        pref_stats := TogglePreference{ row.name.text: "История для итогов" press_pad.a11y_name: "История для итогов" }
                                        SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                                        pref_measure := TogglePreference{ row.name.text: "Диагностика" press_pad.a11y_name: "Диагностика" }
                                    }
                                    device_info := Note{visible: false max_lines: 3 text_overflow: Ellipsis}
                                    SettingsHeading{text: "Зимние эффекты"}
                                    SettingsGroup{
                                        pref_snow := TogglePreference{ row.name.text: "Снег" press_pad.a11y_name: "Снег" }
                                        SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                                        pref_lights := TogglePreference{ row.name.text: "Гирлянда" press_pad.a11y_name: "Гирлянда" }
                                        SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                                        pref_cat := TogglePreference{ row.name.text: "Кот чинит лампочки" press_pad.a11y_name: "Кот чинит лампочки" }
                                        SolidView{width: Fill height: 1 draw_bg.color: #x342f39}
                                        pref_coat := Preference{ row.name.text: "Окрас кота" row.value.text: "Рыжий" press_pad.a11y_name: "Окрас кота" }
                                    }
                                    Note{text: "Гирлянда работает с 15 декабря по 15 января. Касайтесь лампочек, чтобы разбить или заменить их. Рыбка возвращает кота."}
                                    SettingsHeading{text: "Фоновый плеер"}
                                    SettingsGroup{
                                        pref_notifications := Preference{ row.name.text: "Уведомления" row.value.text: "Android" press_pad.a11y_name: "Уведомления" }
                                    }
                                    service_info := Note{text: "Запустите музыку, чтобы проверить работу службы."}
                                    SettingsHeading{text: "Android Auto"}
                                    Note{text: "Подключите телефон к автомобилю и выберите Noctune в списке медиаприложений."}
                                    Note{text: "Noctune  ·  0.8.1"}
                                }
                            }
                            }
                            page_eq := ScrollYView{
                                visible: false width: Fill height: Fill flow: Down
                                View{
                                    width: Fill height: Fit padding: Inset{left: 16 right: 16 top: 16 bottom: 36}
                                    flow: Down spacing: 6
                                    View{ width: Fill height: 48 flow: Right align: Align{y: 0.5} spacing: 12
                                        btn_eq_back := GlassPill{ height: 48 label.text: "Назад" }
                                        Label{padding: 0 text: "Эквалайзер" draw_text.color: #xffffff draw_text.text_style: theme.font_bold{font_size: 18.5}}
                                    }
                                    SettingsGroup{
                                        pref_eq := TogglePreference{ row.name.text: "Обработка звука" press_pad.a11y_name: "Обработка звука" }
                                        pref_preset := Preference{ row.name.text: "Пресет" row.value.text: "Ровно" press_pad.a11y_name: "Пресет эквалайзера" }
                                    }
                                    eq_plot := HourChart{ equalizer: true height: 64 }
                                    Note{text: "Диапазон частот"}
                                    View{ width: Fill height: Fit flow: Right spacing: 4
                                    range_eq_0 := SegBtn{ height: 48 idle.lbl.text: "16+" active.lbl.text: "16+" }
                                    range_eq_1 := SegBtn{ height: 48 idle.lbl.text: "100+" active.lbl.text: "100+" }
                                    range_eq_2 := SegBtn{ height: 48 idle.lbl.text: "630+" active.lbl.text: "630+" }
                                    range_eq_3 := SegBtn{ height: 48 idle.lbl.text: "4k+" active.lbl.text: "4k+" }
                                    }
                                    band_0 := Band{ slider.slot: 0 }
                                    band_1 := Band{ slider.slot: 1 }
                                    band_2 := Band{ slider.slot: 2 }
                                    band_3 := Band{ slider.slot: 3 }
                                    band_4 := Band{ slider.slot: 4 }
                                    band_5 := Band{ slider.slot: 5 }
                                    band_6 := Band{ slider.slot: 6 }
                                    band_7 := Band{ slider.slot: 7 }
                                    band_pre := Band{ freq.text: "Предусиление" slider.slot: 8 }
                                    btn_eq_reset := SubtleBtn{ width: Fill height: 48 label.text: "Сбросить эквалайзер" }
                                }
                            }
                        }

                        mini_player := RoundedView{
                            new_batch: true visible: false
                            width: Fill height: 60
                            margin: Inset{left: 10 right: 10 top: 4 bottom: 8}
                            flow: Overlay
                            draw_bg.color: #x232325
                            draw_bg.border_radius: 15.0
                            mini_progress := ProgressFill{}
                            View{
                                width: Fill height: 60
                                padding: Inset{left: 9 right: 6}
                                flow: Right spacing: 2
                                align: Align{y: 0.5}

                                mini_open_hit := View{
                                    width: Fill height: Fill flow: Overlay clip_x: true
                                    mini_current := MiniCard{}
                                    mini_neighbor := MiniCard{visible: false}
                                    press_pad := TouchPad{pull_player: true swipe_tracks: true}
                                }
                                btn_mini_like := TabItem{
                                    width: 48 height: 48
                                    liked := View{visible: false width: Fit height: Fit IconHeartFilled{}}
                                    unliked := View{width: Fit height: Fit IconHeartOutline{}}
                                    press_pad := TouchPad{ a11y_name: "Отметить трек сердечком" }
                                }
                                btn_mini_play := View{
                                    flow: Overlay
                                    width: 48 height: 48
                                    align: Center
                                    show_bg: true
                                    cursor: MouseCursor.Hand
                                    draw_bg.color: #x00000000
                                    mini_ico_play := View{ visible: true width: Fit height: Fit IconPlayWhite{} }
                                    mini_ico_pause := View{ visible: false width: Fit height: Fit IconPauseWhite{} }
                                    press_pad := TouchPad{}
                                }
                                btn_mini_next := View{
                                    flow: Overlay
                                    width: 48 height: 48
                                    align: Center
                                    show_bg: true
                                    cursor: MouseCursor.Hand
                                    draw_bg.color: #x00000000
                                    IconNext{}
                                    press_pad := TouchPad{ a11y_name: "Следующий трек" }
                                }
                            }


                        }

                        // Thin 1px hairline above bottom bar
                        SolidView{ width: Fill height: 1 draw_bg.color: #x18181a }

                        // Material-style destination indicator, separate from the label.
                        bottom_nav := SolidView{
                            new_batch: true
                            width: Fill height: 70
                            padding: Inset{left: 4 right: 4 top: 2 bottom: 2}
                            flow: Right align: Align{y: 0.5}
                            draw_bg.color: #x201d25
                            nav_home := TabItem{
                                idle := NavState{
                                    visible: false
                                    marker := NavMarker{ IconHomeOff{} }
                                    caption := NavCaption{ text: "Главная" }
                                }
                                selected := NavState{
                                    visible: true
                                    marker := NavMarker{ draw_bg.color: #x514128 IconHomeOn{} }
                                    caption := NavCaption{ text: "Главная" draw_text.color: #xffedc2 }

                                }
                                press_pad := TouchPad{ a11y_name: "Главная" }
                            }
                            nav_search := TabItem{
                                idle := NavState{
                                    visible: true
                                    marker := NavMarker{ IconSearchOff{} }
                                    caption := NavCaption{ text: "Поиск" }
                                }
                                selected := NavState{
                                    visible: false
                                    marker := NavMarker{ draw_bg.color: #x514128 IconSearchOn{} }
                                    caption := NavCaption{ text: "Поиск" draw_text.color: #xffedc2 }

                                }
                                press_pad := TouchPad{ a11y_name: "Поиск" }
                            }
                            nav_library := TabItem{
                                idle := NavState{
                                    visible: true
                                    marker := NavMarker{ IconLibraryOff{} }
                                    caption := NavCaption{ text: "Медиа" }
                                }
                                selected := NavState{
                                    visible: false
                                    marker := NavMarker{ draw_bg.color: #x514128 IconLibraryOn{} }
                                    caption := NavCaption{ text: "Медиа" draw_text.color: #xffedc2 }

                                }
                                press_pad := TouchPad{ a11y_name: "Медиатека" }
                            }
                            nav_jam := TabItem{
                                idle := NavState{
                                    visible: true
                                    marker := NavMarker{ IconJamOff{} }
                                    caption := NavCaption{ text: "Jam" }
                                }
                                selected := NavState{
                                    visible: false
                                    marker := NavMarker{ draw_bg.color: #x514128 IconJamOn{} }
                                    caption := NavCaption{ text: "Jam" draw_text.color: #xffedc2 }

                                }
                                press_pad := TouchPad{ a11y_name: "Jam" }
                            }
                            nav_settings := TabItem{
                                idle := NavState{
                                    visible: true
                                    marker := NavMarker{ IconSlidersOff{} }
                                    caption := NavCaption{ text: "Опции" }
                                }
                                selected := NavState{
                                    visible: false
                                    marker := NavMarker{ draw_bg.color: #x514128 IconSlidersOn{} }
                                    caption := NavCaption{ text: "Опции" draw_text.color: #xffedc2 }

                                }
                                press_pad := TouchPad{ a11y_name: "Настройки" }
                            }
                        }
                    }

                    track_actions := SolidView{
                        visible: false
                        width: Fill height: Fill
                        flow: Down
                        draw_bg.color: #x00000099
                        actions_scrim := View{
                            flow: Overlay
                            width: Fill height: Fill show_bg: true
                            draw_bg.color: #x00000000
                            press_pad := TouchPad{}
                        }
                        RoundedView{
                            width: Fill height: Fit
                            flow: Down spacing: 6
                            draw_bg.border_radius: 14.0
                            draw_bg.color: #x211e26
                            padding: Inset{
                                top: 20
                                bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 12.0
                                left: mod.widgets.SAFE_INSET_PAD_LEFT + 18.0
                                right: mod.widgets.SAFE_INSET_PAD_RIGHT + 18.0
                            }
                            View{
                                width: Fill height: Fit flow: Down spacing: 8
                                action_title := Label{
                                    width: Fill padding: 0 max_lines: 2 text_overflow: Ellipsis
                                    text: "" draw_text.color: #xffffff
                                    draw_text.text_style: theme.font_bold{font_size: 21.0}
                                }
                                action_artist := Label{
                                    width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                    text: "" draw_text.color: #xb7b4cd
                                    draw_text.text_style: theme.font_regular{font_size: 15.0}
                                }
                                btn_send_jam := VioletBtn{ visible: false width: Fill height: 50 label.text: "Добавить в Jam" }
                                btn_next_up := AccentBtn{ width: Fill height: 50 label.text: "Играть следующим" }
                                btn_append := SubtleBtn{ width: Fill height: 50 label.text: "В конец очереди" }
                                btn_track_like := SubtleBtn{ visible: false width: Fill height: 50 label.text: "В избранное" }
                                btn_save_track := SubtleBtn{ width: Fill height: 50 label.text: "Скачать для офлайна" }
                                btn_remove_entry := SubtleBtn{ width: Fill height: 50 label.text: "Убрать из очереди" label.draw_text.color: #xff9eaf }
                                btn_actions_back := GlassPill{ width: Fill height: 48 label.text: "Отмена" }
                            }
                        }
                    }

                    // ===== FULLSCREEN NOW PLAYING + APPLE MUSIC KARAOKE =====
                    player_shade := SolidView{
                        visible: false width: Fill height: Fill
                        draw_bg.color: #x00000077
                        TouchPad{}
                    }
                    now_playing_overlay := View{
                        visible: false
                        width: Fill height: Fill
                        flow: Down spacing: 8
                        show_bg: true
                        draw_bg +: {
                            pixel: fn() {
                                let uv = self.pos
                                let d = length((uv - vec2(0.5, 0.28)) * vec2(1.0, 1.25))
                                let glow = exp(-d * d * 2.4)
                                let base = vec3(0.025, 0.025, 0.036)
                                let warm = vec3(0.135, 0.094, 0.125)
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

                        // Drag down even while lyrics are visible.
                        drag_handle := View{
                            width: Fill height: 26 flow: Overlay
                            align: Center
                            handle_pad := TouchPad{pull_player: true}
                            RoundedView{ width: 38 height: 4 draw_bg.color: #x3c3c48 draw_bg.border_radius: 1.0 }
                        }

                        // Explicit audio and lyrics controls; compact artwork uses the remaining space.
                        View{
                            width: Fill height: 48
                            flow: Right spacing: 8
                            align: Align{y: 0.5}
                            btn_np_close := View{
                                flow: Overlay
                                width: 48 height: 48
                                align: Center
                                show_bg: true
                                cursor: MouseCursor.Hand
                                draw_bg.color: #x00000000
                                IconChevronDown{width: 26 height: 26}
                                press_pad := TouchPad{ a11y_name: "Свернуть плеер" }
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
                            np_eq := GlassPill{ height: 48 width: 48 padding: 0 draw_bg.color: #x00000000 label.text: "EQ" press_pad.a11y_name: "Эквалайзер" }
                            btn_np_lyrics := View{
                                flow: Overlay
                                width: 48 height: 48
                                align: Center
                                show_bg: true
                                cursor: MouseCursor.Hand
                                draw_bg.color: #x00000000
                                np_lyrics_off := View{ visible: true width: Fit height: Fit IconLyricsOff{width: 24 height: 24} }
                                np_lyrics_on := View{ visible: false width: Fit height: Fit IconLyricsOn{width: 24 height: 24} }
                                press_pad := TouchPad{ a11y_name: "Текст песни" }
                            }
                        }

                        // The stage gets the remaining height after transport and safe insets.
                        View{
                            width: Fill height: Fill
                            flow: Overlay
                            align: Center

                            np_cover_stage := RoundedView{
                                flow: Overlay
                                visible: true
                                width: Fill height: Fill
                                draw_bg.color: #x00000000
                                draw_bg.border_radius: 12.0
                                draw_bg.border_size: 0.0
                                draw_bg.border_color: #x272729
                                align: Center
                                clip_x: true
                                art_current := ArtCard{}
                                art_neighbor := ArtCard{visible: false}
                                press_pad := TouchPad{pull_player: true swipe_tracks: true}
                            }

                            np_lyrics_stage := View{
                                visible: false
                                width: Fill height: Fill
                                flow: Down
                                    lyrics_list := mod.widgets.LyricsList{}
                                    lyrics_return := GlassPill{visible: false height: 48 label.text: "К текущей строке"}
                                    lyrics_retry := GlassPill{visible: false height: 48 label.text: "Повторить"}
                            }
                        }

                        // Track Title + Artist + Heart
                        View{
                            width: Fill height: Fit
                            flow: Right spacing: 12
                            align: Align{y: 0.5}
                            caption_clip := View{
                                width: Fill height: Fit flow: Overlay clip_x: true
                                caption_current := CaptionCard{}
                                caption_neighbor := CaptionCard{visible: false}
                            }
                            btn_np_like := View{
                                flow: Overlay
                                width: 48 height: 48
                                align: Center
                                show_bg: true
                                cursor: MouseCursor.Hand
                                draw_bg.color: #x00000000
                                np_heart_off := View{ visible: true width: Fit height: Fit IconHeartOutline{width: 26 height: 26} }
                                np_heart_on := View{ visible: false width: Fit height: Fit IconHeartFilled{width: 26 height: 26} }
                                press_pad := TouchPad{ a11y_name: "Отметить трек сердечком" }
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
                                np_pos_label := Label{ padding: 0 text: "0:00" draw_text.color: #x99999f draw_text.text_style: theme.font_regular{font_size: 11.5} }
                                Filler{}
                                np_dur_label := Label{ padding: 0 text: "0:00" draw_text.color: #x99999f draw_text.text_style: theme.font_regular{font_size: 11.5} }
                            }
                        }

                        // Main Transport Controls
                        View{
                            width: Fill height: 68
                            flow: Right spacing: 0
                            align: Align{y: 0.5}

                            btn_np_shuffle := View{
                                flow: Overlay
                                width: Fill height: 48
                                align: Center
                                show_bg: true
                                cursor: MouseCursor.Hand
                                draw_bg.color: #x00000000
                                np_shuf_off := View{ visible: true width: Fit height: Fit IconShuffleOff{} }
                                np_shuf_on := View{ visible: false width: Fit height: Fit IconShuffleOn{} }
                                press_pad := TouchPad{ a11y_name: "Перемешивание" }
                            }
                            btn_np_prev := View{
                                flow: Overlay
                                width: Fill height: 50
                                align: Center
                                show_bg: true
                                cursor: MouseCursor.Hand
                                draw_bg.color: #x00000000
                                IconPrev{width: 32 height: 32}
                                press_pad := TouchPad{ a11y_name: "Предыдущий трек" }
                            }
                            btn_np_play := RoundedView{
                                flow: Overlay
                                width: 76 height: 60
                                align: Center
                                cursor: MouseCursor.Hand
                                draw_bg.color: #xffda8c
                                draw_bg.border_radius: 10.0
                                np_ico_play := View{ visible: true width: Fit height: Fit IconPlayDark{width: 34 height: 34} }
                                np_ico_pause := View{ visible: false width: Fit height: Fit IconPauseDark{width: 34 height: 34} }
                                press_pad := TouchPad{ a11y_name: "Воспроизведение или пауза" }
                            }
                            btn_np_next := View{
                                flow: Overlay
                                width: Fill height: 50
                                align: Center
                                show_bg: true
                                cursor: MouseCursor.Hand
                                draw_bg.color: #x00000000
                                IconNext{width: 32 height: 32}
                                press_pad := TouchPad{ a11y_name: "Следующий трек" }
                            }
                            btn_np_repeat := View{
                                flow: Overlay
                                width: Fill height: 48
                                align: Center
                                show_bg: true
                                cursor: MouseCursor.Hand
                                draw_bg.color: #x00000000
                                np_rep_off := View{ visible: true width: Fit height: Fit IconRepeatOff{} }
                                np_rep_on := View{ visible: false width: Fit height: Fit IconRepeatOn{} }
                                press_pad := TouchPad{ a11y_name: "Повтор" }
                            }
                        }

                        View{
                            width: Fill height: 48 flow: Right spacing: 4
                            btn_np_queue := SubtleBtn{ draw_bg.color: #x49395f label.draw_text.color: #xf3e7ff padding: 0 width: Fill height: 48 label.text: "Очередь" press_pad.a11y_name: "Очередь" }
                            btn_np_offline := SubtleBtn{ padding: 0 width: Fill height: 48 label.text: "Скачать" press_pad.a11y_name: "Сохранить для офлайна" }
                            btn_np_more := HeaderIcon{ show_bg: true draw_bg.color: #x00000000  IconMore{width: 26 height: 26} press_pad.a11y_name: "Действия с треком" }
                        }
                    }

                    // ===== CLEAN MINIMAL AUTH OVERLAY =====
                    // Subtle transient toast pill
                        toast_bar := RoundedView{
                            visible: false
                            width: Fill height: Fit
                            margin: Inset{left: 16 right: 16 top: mod.widgets.SAFE_INSET_PAD_TOP + 40.0 bottom: 2}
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

                        snow_layer := View{
                            new_batch: true
                        visible: false width: Fill height: Fill
                        padding: Inset{top: mod.widgets.SAFE_INSET_PAD_TOP bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 68.0}
                        WinterLayer{bulbs: false}
                    }
                    auth_overlay := SolidView{
                        visible: false
                        width: Fill height: Fill
                        flow: Down spacing: 16
                        align: Center
                        draw_bg.color: #x000000
                        padding: Inset{left: 22 right: 22 top: 48 bottom: 32}

                        RoundedView{
                            width: Fill height: Fit
                            padding: Inset{left: 20 right: 20 top: 24 bottom: 24}
                            flow: Down spacing: 14
                            draw_bg.color: #x161618
                            draw_bg.border_radius: 8.5
                            draw_bg.border_size: 1.0
                            draw_bg.border_color: #x22222c

                            Label{
                                padding: 0
                                text: "Noctune"
                                draw_text.color: #xffffff
                                draw_text.text_style: theme.font_bold{font_size: 24.0}
                            }
                            Label{
                                width: Fill padding: 0
                                text: "Подтвердите вход в Яндексе и вернитесь в Noctune. Пароль остаётся у Яндекса."
                                draw_text.color: #xc3c3c9
                                draw_text.text_style: theme.font_regular{font_size: 13.0}
                            }
                            btn_login := AccentBtn{ width: Fill height: 50 label.text: "Войти через Яндекс" }
                            login_hint := Label{
                                width: Fill padding: 0 text: ""
                                draw_text.color: #xffd426
                                draw_text.text_style: theme.font_bold{font_size: 15.0}
                            }
                            btn_local := SubtleBtn{ visible: false width: Fill height: 48 label.text: "Открыть скачанные треки" }
                            btn_open_oauth := SubtleBtn{ visible: false width: Fill height: 48 label.text: "Открыть Яндекс ещё раз" }
                            auth_error := Label{
                                width: Fill padding: 0
                                text: ""
                                draw_text.color: #xff453a
                                draw_text.text_style: theme.font_regular{font_size: 12.5}
                            }
                        }
                    }
                    choice_sheet := SolidView{
                        visible: false width: Fill height: Fill
                        flow: Down draw_bg.color: #x000000a6
                        choice_scrim := View{
                            width: Fill height: Fill flow: Overlay
                            press_pad := TouchPad{}
                        }
                        choice_panel := RoundedView{
                            width: Fill height: 420
                            flow: Down spacing: 8
                            draw_bg.color: #x211e26 draw_bg.border_radius: 12.0
                            padding: Inset{
                                top: 0 bottom: mod.widgets.SAFE_INSET_PAD_BOTTOM + 12.0
                                left: mod.widgets.SAFE_INSET_PAD_LEFT + 16.0
                                right: mod.widgets.SAFE_INSET_PAD_RIGHT + 16.0
                            }
                            choice_grip := View{
                                width: Fill height: 32 flow: Overlay align: Center
                                RoundedView{width: 36 height: 4 draw_bg.color: #x9d94a6 draw_bg.border_radius: 1.0}
                                press_pad := TouchPad{pull_player: true}
                            }
                            choice_title := Label{
                                width: Fill padding: 0 max_lines: 1 text_overflow: Ellipsis
                                text: "" draw_text.color: #xfff8ff
                                draw_text.text_style: theme.font_bold{font_size: 17.0}
                            }
                            choice_hint := Note{}
                            choice_list := ChoiceList{}
                            choice_cancel := ChoiceButton{
                                height: 48 align: Center label_align: Align{x: 0.5} text: "Отмена"
                                draw_bg +: { color: #x3a3149 color_2: #x3a3149 }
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
    drift: Vec4f,
    #[live]
    spin: Vec4f,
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
    time: f32,
    #[rust]
    active: f32,
    #[rust]
    last_time: f64,
    #[rust]
    animating: bool,
    #[rust]
    next_frame: NextFrame,
    #[rust]
    area: Area,
}

impl Widget for WaveOrb {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        if matches!(event, Event::Background | Event::Pause) {
            self.animating = false;
            self.last_time = 0.0;
        }
        if let Event::NextFrame(ne) = event {
            if self.animating && ne.set.contains(&self.next_frame) {
                let area = self.area.rect(cx);
                if area.pos.y + area.size.y <= 0.0 {
                    self.animating = false;
                    return;
                }
                if REDUCE_MOTION.load(std::sync::atomic::Ordering::Relaxed) || !WAVE_VISIBLE.load(std::sync::atomic::Ordering::Relaxed) {
                    self.animating = false;
                    return;
                }
                let dt = (ne.time - self.last_time).clamp(0.0, 0.05) as f32;
                self.last_time = ne.time;
                let playing = runtime::get_core().is_some_and(|c| c.state.read().is_playing);
                let target = if playing { 1.0 } else { 0.0 };
                self.active += (target - self.active) * (1.0 - (-6.0 * dt).exp());
                self.time += dt * (0.50 + self.active * 0.56);
                self.area.redraw(cx);
                self.next_frame = cx.new_next_frame();
            }
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        if !self.animating && !REDUCE_MOTION.load(std::sync::atomic::Ordering::Relaxed) && WAVE_VISIBLE.load(std::sync::atomic::Ordering::Relaxed) {
            self.animating = true;
            self.next_frame = cx.new_next_frame();
        }
        // One set of phase rotations per frame instead of trigonometry per pixel.
        let t = self.time;
        self.draw_bg.drift = vec4f(t.cos(), t.sin(), (1.3*t).cos(), (1.3*t).sin());
        self.draw_bg.spin = vec4f((0.37*t).cos(), (0.37*t).sin(), 0.0, 0.0);
        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        self.draw_bg.draw_abs(cx, rect);
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawHourBar {
    #[deref]
    draw_super: DrawQuad,
}

#[derive(Script, ScriptHook, Widget)]
pub struct HourChart {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawHourBar,
    #[live]
    equalizer: bool,
    #[rust]
    area: Area,
}

impl Widget for HourChart {
    fn handle_event(&mut self, _cx: &mut Cx, _event: &Event, _scope: &mut Scope) {}

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        if self.equalizer {
            let eq = runtime::get_core().map(|core| core.state.read().settings.eq.clone()).unwrap_or_default();
            cx.begin_turtle(walk, self.layout);
            let rect = cx.turtle().rect();
            let pitch = rect.size.x / 32.0;
            for i in 0..32 {
                let mut bar = rect;
                bar.pos.x += (i as f64 + 0.1)*pitch;
                bar.size.x = pitch*0.8;
                let gain = eq.gains_db.get(i).copied().unwrap_or_default().clamp(-12.0,12.0);
                let height = gain as f64 / 12.0 * (rect.size.y * 0.5 - 2.0);
                bar.pos.y += rect.size.y*0.5-height.max(0.0)-1.0;
                bar.size.y = height.abs()+2.0;
                self.draw_bg.draw_abs(cx, bar);
            }
            cx.end_turtle_with_area(&mut self.area);
            return DrawStep::done();
        }
        let counts = LISTS.read().hourly_counts;
        let peak = counts.iter().copied().max().unwrap_or(0).max(1) as f64;
        cx.begin_turtle(walk, self.layout);
        let rect = cx.turtle().rect();
        let pitch = rect.size.x / 24.0;
        for (i, count) in counts.iter().enumerate() {
            if *count == 0 { continue; }
            let mut bar = rect;
            bar.size.x = pitch * 0.68;
            bar.size.y = (rect.size.y * *count as f64 / peak).max(2.0);
            bar.pos.x += pitch * (i as f64 + 0.16);
            bar.pos.y += rect.size.y - bar.size.y;
            self.draw_bg.draw_abs(cx, bar);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

// Mini-player playback fill
#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawProgressFill {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    progress: f32,
}

#[derive(Script, ScriptHook, Widget)]
pub struct ProgressFill {
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[redraw]
    #[live]
    draw_bg: DrawProgressFill,
    #[rust]
    area: Area,
}

impl Widget for ProgressFill {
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

use crate::gestures::{classify_motion, pull_destination, pull_offset, Axis, Contact};

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawPress {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    amount: f32,
}

#[derive(Script, ScriptHook, Widget)]
pub struct TouchPad {
    #[redraw]
    #[live]
    feedback: DrawPress,
    #[rust]
    fade: Option<(NextFrame, std::time::Instant)>,
    #[uid]
    uid: WidgetUid,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[live]
    pull_player: bool,
    #[live]
    swipe_tracks: bool,
    #[live]
    long_press_menu: bool,
    #[live]
    a11y_name: makepad_platform::ArcStringMut,
    #[rust]
    axis: Axis,
    #[area]
    #[redraw]
    #[rust]
    area: Area,
    #[rust]
    origin: Option<(f64, f64)>,
    #[rust]
    travel: f64,
}

impl Widget for TouchPad {
    fn semantics(&self, _cx: &Cx, node: &mut makepad_platform::a11y_tree::Node) {
        use makepad_platform::a11y_tree::{Actions, Role, States};
        let name: &str = self.a11y_name.as_ref();
        if !name.is_empty() {
            node.role = Role::Button;
            makepad_platform::a11y::set_string(&mut node.name, name);
            node.actions = Actions::PRESS;
            node.states = States::FOCUSABLE;
        }
    }

    fn handle_action(
        &mut self,
        cx: &mut Cx,
        action: &makepad_platform::a11y_tree::ActionRequest,
        _scope: &mut Scope,
    ) -> makepad_platform::a11y_tree::ActionResult {
        use makepad_platform::a11y_tree::{ActionResult, Actions};
        let name: &str = self.a11y_name.as_ref();
        if !name.is_empty() && action.action == Actions::PRESS {
            cx.widget_action(self.uid, Contact::Tap);
            return ActionResult::Handled;
        }
        ActionResult::Unhandled
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        if let (Event::NextFrame(ne), Some((frame, start))) = (event, &self.fade) {
            if ne.set.contains(frame) {
                let t = (start.elapsed().as_secs_f32() / 0.16).min(1.0);
                self.feedback.amount = (1.0 - t).powi(2);
                self.fade = (t < 1.0).then(|| (cx.new_next_frame(), *start));
                self.area.redraw(cx);
            }
        }
        match event.hits(cx, self.area) {
            Hit::FingerDown(fe) => {
                self.fade = None;
                let size = self.area.rect(cx).size;
                if !self.pull_player && size.y <= 80.0 && size.x >= 24.0 {
                    self.feedback.amount = 1.0;
                    self.area.redraw(cx);
                }
                self.axis = Axis::Pending;
                self.origin = Some((fe.abs.x, fe.abs.y));
                self.travel = 0.0;
            }
            Hit::FingerMove(fe) => {
                if let Some((x,y)) = self.origin {
                    let (dx, dy) = (fe.abs.x - x, fe.abs.y - y);
                    self.travel = self.travel.max(dx.hypot(dy));
                    if self.travel > 12.0 && self.feedback.amount > 0.0 {
                        self.feedback.amount = 0.0;
                        self.area.redraw(cx);
                    }
                    if self.pull_player && !REDUCE_MOTION.load(std::sync::atomic::Ordering::Relaxed) {
                        self.axis.update(dx, dy);
                        if self.axis == Axis::Vertical {
                            cx.widget_action(self.uid, Contact::Pull(dy.round() as i32));
                        } else if self.axis == Axis::Horizontal && self.swipe_tracks {
                            cx.widget_action(self.uid, Contact::DragX(dx.round() as i32));
                        }
                    }
                }
            }
            Hit::FingerLongPress(_) => {
                if self.long_press_menu && self.origin.is_some() && self.travel <= 12.0 {
                    self.origin = None;
                    cx.widget_action(self.uid, Contact::LongPress);
                }
            }
            Hit::FingerUp(fe) => {
                if self.feedback.amount > 0.0 {
                    if fe.cancelled || fe.is_sweep || REDUCE_MOTION.load(std::sync::atomic::Ordering::Relaxed) {
                        self.feedback.amount = 0.0;
                    } else {
                        self.fade = Some((cx.new_next_frame(), std::time::Instant::now()));
                    }
                    self.area.redraw(cx);
                }
                if fe.cancelled || fe.is_sweep {
                    if self.origin.take().is_some() {
                        match self.axis {
                            Axis::Vertical => cx.widget_action(self.uid, Contact::Release(0)),
                            Axis::Horizontal if self.swipe_tracks => cx.widget_action(self.uid, Contact::DropX(0)),
                            _ => {}
                        }
                    }
                    return;
                }
                if let Some((x,y)) = self.origin.take() {
                    let dx = fe.abs.x-x;
                    let dy = fe.abs.y-y;
                    let action = match self.axis {
                        Axis::Vertical => Contact::Release(dy.round() as i32),
                        Axis::Horizontal if self.swipe_tracks => {
                            Contact::DropX(if dx.abs() > dy.abs() * 1.5 { dx.round() as i32 } else { 0 })
                        }
                        Axis::Horizontal if dx.abs() <= dy.abs() * 1.5 => Contact::None,
                        _ => classify_motion(dx, dy, self.travel.max(dx.hypot(dy)), fe.is_over),
                    };
                    if action != Contact::None && (action != Contact::Tap || fe.was_tap()) {
                        cx.widget_action(self.uid, action);
                    }
                }
            }
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        cx.begin_turtle(walk, self.layout);
        if self.feedback.amount > 0.0 {
            let rect = cx.turtle().rect();
            self.feedback.draw_abs(cx, rect);
        }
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
    accent: Vec4f,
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
            self.draw_bg.accent = srgb(ACCENT.load(std::sync::atomic::Ordering::Relaxed));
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

fn contact(target: WidgetRef, actions: &Actions) -> Contact {
    actions.find_widget_action(target.widget_uid()).cast()
}

fn tapped(target: WidgetRef, actions: &Actions, cx: &mut Cx) -> bool {
    match contact(target.widget(cx, ids!(press_pad)), actions) {
        Contact::Tap => true,
        Contact::None => target.as_view().finger_up(actions)
            .map(|fe| fe.is_over && fe.was_tap()).unwrap_or(false),
        _ => false,
    }
}

fn set_seg_active(ui: &WidgetRef, cx: &mut Cx, id: &[LiveId], active: bool) {
    let seg = ui.view(cx, id);
    seg.view(cx, ids!(idle)).set_visible(cx, !active);
    seg.view(cx, ids!(active)).set_visible(cx, active);
}

fn set_tab_visual(ui: &WidgetRef, cx: &mut Cx, id: &[LiveId], active: bool) {
    let tab = ui.view(cx, id);
    tab.view(cx, ids!(idle)).set_visible(cx, !active);
    tab.view(cx, ids!(selected)).set_visible(cx, active);
}

// Only materialize covers for visible rows. Failed fetches can retry after a short cooldown.
fn visible_cover(url: &str) -> Option<PathBuf> {
    let now = std::time::Instant::now();
    {
        let mut lists = LISTS.write();
        if let Some(path) = lists.cover_paths.get(url) { return Some(path.clone()); }
        if lists.cover_requests.get(url).is_some_and(|t| now.duration_since(*t).as_secs() < 15) {
            return None;
        }
        if lists.cover_requests.len() >= 512 {
            lists.cover_requests.retain(|_, t| now.duration_since(*t).as_secs() < 15);
            if lists.cover_requests.len() >= 512 { return None; }
        }
        lists.cover_requests.insert(url.to_owned(), now);
    }
    if let Some(core) = runtime::get_core() {
        let url = url.to_owned();
        runtime::tokio_rt().spawn_blocking(move || core.request_cover(url));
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
                let cover = card.cover_url.as_deref().and_then(visible_cover);
                    item.widget(cx, ids!(art_wrap.art)).set_visible(cx, cover.is_some());
                    if let Some(ref p) = cover {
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
                    let active = {
                    let lists = LISTS.read();
                    match &entry.action {
                        EntryAction::JumpQueue { index, .. } => *index == lists.queue_index,
                        EntryAction::PlayTrackInList { tracks, index } => tracks.get(*index)
                            .is_some_and(|t| Some(&t.id) == lists.current_track_id.as_ref()),
                        _ => false,
                    }
                };
                let tmpl = if active {
                        id!(ActiveItem)
                    } else {
                        id!(Item)
                    };
                    let item = list.item(cx, item_id, tmpl);
                    item.label(cx, ids!(info.title)).set_text(cx, &entry.title);
                    item.label(cx, ids!(info.subtitle))
                        .set_text(cx, &entry.subtitle);
                    let meta = item.label(cx, ids!(main.row_content.meta));
                    let show_meta = !entry.meta.is_empty()
                        && (!entry.can_like || cx.turtle().rect().size.x >= 390.0);
                    meta.set_visible(cx, show_meta);
                    meta.set_text(cx, &entry.meta);
                    if entry.is_ai {
                        item.label(cx, ids!(info.subtitle))
                            .set_text(cx, &format!("AI · {}", entry.subtitle));
                    }
                    item.view(cx, ids!(more_hit)).set_visible(cx, entry.can_like
                        || matches!(entry.action, EntryAction::FiledPlaylist { .. }));
                    let wide = cx.turtle().rect().size.x >= 390.0;
                    item.view(cx, ids!(like_hit))
                        .set_visible(cx, entry.can_like && wide
                            && !matches!(entry.action, EntryAction::JumpQueue { .. }));
                    item.view(cx, ids!(like_hit.heart_off))
                        .set_visible(cx, !entry.is_liked);
                    item.view(cx, ids!(like_hit.heart_on))
                        .set_visible(cx, entry.is_liked);
                    let cover = entry.cover_url.as_deref().and_then(visible_cover);
                    // Stable artwork while scrolling and recycling portal rows.
                    let motif = entry.title.bytes().fold(0u32, |acc, b|
                        acc.wrapping_mul(31).wrapping_add(b as u32)) % 3;
                    for (n, id) in [ids!(cover_wrap.disc), ids!(cover_wrap.horizon),
                        ids!(cover_wrap.pulse)].into_iter().enumerate() {
                        item.view(cx, id).set_visible(cx, cover.is_none() && n == motif as usize);
                    }
                    item.widget(cx, ids!(cover_wrap.cover)).set_visible(cx, cover.is_some());
                    if let Some(ref p) = cover {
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
        let (entries, message) = {
            let lists = LISTS.read();
            let message = if lists.search_in_progress {
                "Ищем…"
            } else if lists.search_failed {
                "Не удалось найти музыку. Повторите поиск с клавиатуры"
            } else if lists.search_resp.is_some() {
                "В этой категории ничего не найдено"
            } else {
                "Начните вводить название или имя артиста"
            };
            (lists.search_entries.clone(), message)
        };
        draw_flat_list(
            &mut self.view,
            cx,
            scope,
            walk,
            &entries,
            message,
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
        let (entries, message) = {
            let lists = LISTS.read();
            (lists.library_entries.clone(), lists.library_empty_message)
        };
        draw_flat_list(&mut self.view, cx, scope, walk, &entries, message)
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
        let (entries, visible, message) = {
            let state = LISTS.read();
            (
                state.queue_entries.clone(),
                queue_screen::visible_queue_range(
                    state.queue_entries.len(), state.queue_index, state.queue_has_current,
                    state.queue_show_played,
                ),
                if state.queue_show_played {
                    "Пока нет сыгранных треков"
                } else if state.queue_has_current {
                    "Следующих треков нет"
                } else {
                    "Очередь пуста. Включите трек или добавьте его через меню ⋯."
                },
            )
        };
        draw_flat_list(&mut self.view, cx, scope, walk, &entries[visible], message)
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
        let data = LISTS.read();
        let lines = data.lyrics.as_ref().map(|l| l.lines.as_slice()).unwrap_or_default();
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
                            .set_text(cx, if data.lyrics_loading {"Загружаем текст…"} else if data.lyrics_failed {"Не удалось загрузить текст"} else {"Текст для этого трека не найден"});
                        item.draw_all_unscoped(cx);
                    }
                } else {
                    list.set_item_range(cx, 0, lines.len());
                    while let Some(item_id) = list.next_visible_item(cx) {
                        let Some(line) = lines.get(item_id) else {
                            continue;
                        };
                        let item = list.item(cx, item_id, id!(Line));
                        let label = item.label(cx, ids!(line));
                        label.set_text(cx, &line.text);
                        let weight = if !data.lyrics.as_ref().is_some_and(|l| l.synced) {0.86}
                            else if data.active_line == Some(item_id) {data.blend}
                            else if data.previous_line == Some(item_id) {1.0-data.blend}
                            else {0.0};
                        let c = 0.46 + weight * 0.54;
                        label.set_text_color(cx, vec4f(c,c,c,1.0));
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
    lib_positions: [(usize, f64); 4],
    #[rust]
    studio: Studio,
    #[rust]
    now_playing_open: bool,
    #[rust]
    slide: Option<PlayerSlide>,
    #[rust]
    carousel: Option<carousel::Swipe>,
    #[rust]
    pull_height: Option<f64>,
    #[rust]
    lyrics_open: bool,
    #[rust]
    karaoke: karaoke::Karaoke,
    #[rust]
    tick_timer: Timer,
    #[rust]
    search_timer: Timer,
    #[rust]
    auth_flow: Option<crate::login::Login>,
    #[rust]
    local_access: bool,
    #[rust]
    confirm_url: Option<String>,
    #[rust]
    media_started: bool,
    #[rust]
    playback_stamp: Option<(u64, usize, Option<String>, bool, bool, bool, usize, usize, usize, usize, usize, Option<PathBuf>)>,
    #[rust]
    suspended: bool,
    #[rust]
    metrics: metrics::Metrics,
    #[rust]
    local_date: Option<chrono::NaiveDate>,
    #[rust]
    palette: Option<(u32, u32)>,
    #[rust]
    storage: Option<std::sync::mpsc::Receiver<preferences::StorageReport>>,
    #[rust]
    covers_since_trim: usize,
    #[rust]
    eq_origin: Option<MobileTab>,
    #[rust]
    eq_from_player: bool,
    #[rust]
    choice_open: bool,
    #[rust]
    choice_height: f64,
    #[rust]
    sheet_motion: Option<choices::SheetMotion>,
    #[rust]
    last_cover_path: Option<PathBuf>,
    #[rust]
    toast_ticks: u32,
    #[rust]
    stats_days: Option<i64>,
    #[rust]
    stats_busy: bool,
    #[rust]
    queue_origin: Option<MobileTab>,
    #[rust]
    queue_from_player: bool,
    #[rust]
    queue_form_open: bool,
    #[rust]
    queue_show_played: bool,
    #[rust]
    search_filter: usize,
    #[rust]
    search_requested: Option<std::sync::mpsc::Receiver<Option<SearchResponse>>>,
    #[rust]
    return_to_search: bool,
    #[rust]
    folder: Option<String>,
    #[rust]
    moving_playlist: Option<String>,
    #[rust]
    pending_track: Option<(Track, Option<(usize, u64)>)>,
    #[rust]
    confirm_download_removal: bool,
    #[rust]
    service_status: Option<bool>,
    #[rust]
    queue_snapshot: Option<u64>,
    #[rust]
    wave_owner: Option<u64>,
    #[rust]
    wave_preview: Option<Track>,
    #[rust]
    wave_read: Option<std::sync::mpsc::Receiver<Option<Track>>>,
}

struct PlayerSlide {
    frame: NextFrame,
    start: std::time::Instant,
    from: f64,
    height: f64,
}

fn slide_offset(progress: f64, height: f64) -> f64 {
    let t = progress.clamp(0.0, 1.0);
    height * (1.0 - t * t * (3.0 - 2.0 * t))
}

// Invert smoothstep so releasing a direct drag never jumps to a new position.
fn slide_progress(offset: f64, height: f64) -> f64 {
    0.5 - (((2.0 * offset / height - 1.0).clamp(-1.0, 1.0)).asin() / 3.0).sin()
}

impl PlayerSlide {
    fn progress(&self, opening: bool) -> f64 {
        let elapsed = self.start.elapsed().as_secs_f64() / 0.24;
        (self.from + if opening { elapsed } else { -elapsed }).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod transition_tests {
    use super::{slide_offset, slide_progress};

    #[test]
    fn slide_is_bounded_and_reversible() {
        assert_eq!(slide_offset(-0.2, 600.0), 600.0);
        assert_eq!(slide_offset(1.2, 600.0), 0.0);
        for i in 0..100 {
            let t = f64::from(i) / 100.0;
            assert!((slide_progress(slide_offset(t, 600.0), 600.0) - t).abs() < 1e-8);
            assert!(slide_offset(t, 600.0) >= slide_offset(t + 0.01, 600.0));
            assert!((slide_offset(t, 600.0) + slide_offset(1.0 - t, 600.0) - 600.0).abs() < 1e-8);
        }
    }
}

#[derive(Default)]
struct Studio {
    ai: bool,
    request: AiPlaylistRequest,
    anchor: bool,
    busy: bool,
    saving: bool,
    result: Option<(String, Vec<Track>)>,
    status: String,
    last_wave: Option<noctune_api::RotorLastWave>,
    stations: Vec<noctune_api::RotorStationItem>,
    loading: bool,
    query: String,
    page: usize,
    selected: Vec<(String, String)>,
    diversity: usize,
    language: usize,
    mood: usize,
    energy: usize,
    room: usize,
    preset: usize,
}

impl Studio {
    fn matches(&self) -> impl Iterator<Item = &noctune_api::RotorStationItem> {
        self.stations.iter().filter(|item| self.query.is_empty()
            || item.station.name.to_lowercase().contains(&self.query)
            || item.seed().to_lowercase().contains(&self.query))
    }
}

fn tint(cx: &mut Cx, mut widget: WidgetRef, color: Vec4f) {
    script_apply_eval!(cx, widget, {draw_bg +: {color: #(color)}});
}

fn srgb(rgb: u32) -> Vec4f {
    vec4f(((rgb >> 16) & 255) as f32 / 255.0, ((rgb >> 8) & 255) as f32 / 255.0,
        (rgb & 255) as f32 / 255.0, 1.0)
}

static ACCENT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0xffcc00);

impl App {
    fn apply_palette(&mut self, cx: &mut Cx, accent: &str, bg: &str) {
        use noctune_cache::palette::{ACCENT_PRESETS, BG_PRESETS};
        let tone = ACCENT_PRESETS.iter().find(|p| p.id == accent).unwrap_or(&ACCENT_PRESETS[0]);
        let base = BG_PRESETS.iter().find(|p| p.id == bg).unwrap_or(&BG_PRESETS[0]);
        let key = (tone.primary_hex, base.outer_hex);
        if self.palette == Some(key) { return; }
        self.palette = Some(key);
        ACCENT.store(tone.primary_hex, std::sync::atomic::Ordering::Relaxed);
        for id in [ids!(shell_view), ids!(wave_stage), ids!(auth_overlay)] {
            let item = self.ui.widget(cx, id);
            tint(cx, item, srgb(base.outer_hex));
        }
        let item = self.ui.widget(cx, ids!(mini_player));
        tint(cx, item, srgb(base.input_hex));
        let nav = self.ui.widget(cx, ids!(bottom_nav));
        tint(cx, nav, srgb(base.island_hex));
        for id in [ids!(wave_play_disc) as &[LiveId], ids!(btn_np_play), ids!(btn_lib_play),
            ids!(btn_login), ids!(btn_host)] {
            let item = self.ui.widget(cx, id);
            tint(cx, item, srgb(tone.primary_hex));
        }
        let brand = self.ui.label(cx, ids!(brand));
        brand.set_text_color(cx, srgb(tone.primary_hex));
    }

    fn move_player(&self, cx: &mut Cx, offset: f64) {
        let player = self.ui.widget(cx, ids!(now_playing_overlay));
        let mut walk = player.walk(cx);
        // Opposite margins translate without shrinking the lyrics or recomputing line breaks.
        walk.margin.top = offset;
        walk.margin.bottom = -offset;
        player.as_view().set_walk(cx, walk);
    }

    fn finish_slide(&mut self, cx: &mut Cx) {
        self.slide = None;
        self.pull_height = None;
        self.move_player(cx, 0.0);
        self.ui.view(cx, ids!(player_shade)).set_visible(cx, false);
        self.ui.view(cx, ids!(shell_view)).set_visible(cx, !self.now_playing_open);
        self.ui.view(cx, ids!(now_playing_overlay)).set_visible(cx, self.now_playing_open);
        self.ui.redraw(cx);
    }

    fn slide_player(&mut self, cx: &mut Cx, opening: bool) {
        let (from, height) = if let Some(slide) = &self.slide {
            (slide.progress(self.now_playing_open), slide.height)
        } else {
            let source = if opening { ids!(shell_view) } else { ids!(now_playing_overlay) };
            (if opening { 0.0 } else { 1.0 }, self.ui.widget(cx, source).area().rect(cx).size.y)
        };
        self.settle_player(cx, opening, from, height);
    }

    fn settle_player(&mut self, cx: &mut Cx, opening: bool, from: f64, height: f64) {
        self.clear_carousel(cx);
        self.now_playing_open = opening;
        if height <= 1.0 || self.suspended || REDUCE_MOTION.load(std::sync::atomic::Ordering::Relaxed) {
            self.finish_slide(cx);
            return;
        }
        self.ui.view(cx, ids!(shell_view)).set_visible(cx, true);
        self.ui.view(cx, ids!(player_shade)).set_visible(cx, true);
        self.ui.view(cx, ids!(now_playing_overlay)).set_visible(cx, true);
        self.move_player(cx, slide_offset(from, height));
        self.slide = Some(PlayerSlide {
            frame: cx.new_next_frame(), start: std::time::Instant::now(), from, height,
        });
    }

    fn pull_player(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let control = if self.now_playing_open { ids!(np_cover_stage.press_pad) }
            else { ids!(mini_open_hit.press_pad) };
        let mut action = contact(self.ui.widget(cx, control), actions);
        if self.now_playing_open && action == Contact::None {
            action = contact(self.ui.widget(cx, ids!(handle_pad)), actions);
        }
        let (Contact::Pull(dy) | Contact::Release(dy)) = action else {
            return self.pull_height.is_some();
        };
        let open = self.now_playing_open;
        let height = match self.pull_height {
            Some(height) => height,
            None => {
                let source = if open { ids!(now_playing_overlay) } else { ids!(shell_view) };
                let h = self.ui.widget(cx, source).area().rect(cx).size.y;
                if h <= 1.0 || (open && dy <= 0) || (!open && dy >= 0) { return true; }
                self.pull_height = Some(h);
                self.ui.view(cx, ids!(shell_view)).set_visible(cx, true);
                self.ui.view(cx, ids!(player_shade)).set_visible(cx, true);
                self.ui.view(cx, ids!(now_playing_overlay)).set_visible(cx, true);
                h
            }
        };
        let offset = pull_offset(open, f64::from(dy), height);
        if matches!(action, Contact::Release(_)) {
            self.pull_height = None;
            let target = pull_destination(open, f64::from(dy), height);
            self.settle_player(cx, target, slide_progress(offset, height), height);
            if target { self.sync_ui(cx); }
        } else {
            self.move_player(cx, offset);
        }
        true
    }

    fn go_back(&mut self, cx: &mut Cx) -> bool {
        if self.choice_open {
            self.close_choices(cx);
            return true;
        }
        if self.pull_height.is_some() {
            self.finish_slide(cx);
            return true;
        }
        if self.slide.is_some() {
            if self.now_playing_open { self.slide_player(cx, false); }
            return true;
        }
        if self.auth_flow.is_some() {
            self.finish_auth(cx, "Вход отменён");
        } else if self.pending_track.take().is_some() {
            self.ui.view(cx, ids!(track_actions)).set_visible(cx, false);
        } else if self.now_playing_open && self.lyrics_open {
            self.lyrics_open = false;
            self.ui.view(cx, ids!(np_cover_stage)).set_visible(cx, true);
            self.ui.view(cx, ids!(np_lyrics_stage)).set_visible(cx, false);
            self.sync_ui(cx);
        } else if self.now_playing_open {
            self.slide_player(cx, false);
        } else if self.tab == Some(MobileTab::Equalizer) {
            let origin = self.eq_origin.take().unwrap_or(MobileTab::Settings);
            self.set_tab(cx, origin);
            if self.eq_from_player {
                self.now_playing_open = true;
                self.ui.view(cx, ids!(shell_view)).set_visible(cx, false);
                self.ui.view(cx, ids!(now_playing_overlay)).set_visible(cx, true);
            }
        } else if self.tab == Some(MobileTab::DjMix) {
            self.set_tab(cx, MobileTab::Queue);
        } else if self.tab == Some(MobileTab::Queue) && self.queue_form_open {
            self.close_queue_form(cx);
        } else if self.tab == Some(MobileTab::Queue) && self.queue_show_played {
            self.show_played_queue(cx, false);
        } else if self.tab == Some(MobileTab::Queue) {
            let from_player = self.queue_from_player;
            self.set_tab(cx, self.queue_origin.unwrap_or(MobileTab::Home));
            if from_player {
                self.slide_player(cx, true);
                self.sync_ui(cx);
            }
        } else if self.tab == Some(MobileTab::Library) && self.ui.view(cx, ids!(btn_lib_back)).visible() {
            self.library_back(cx);
        } else if self.tab == Some(MobileTab::Search) && self.ui.view(cx, ids!(clear_search)).visible() {
            self.clear_search(cx);
        } else if self.tab != Some(MobileTab::Home) {
            self.set_tab(cx, MobileTab::Home);
        } else {
            return false;
        }
        true
    }

    fn play_library(&mut self, cx: &mut Cx, mode: choices::LibraryMode) {
        use choices::LibraryMode::*;
        if let Some(core) = runtime::get_core() {
            if core.state.read().jam.role == JamRole::Guest { return; }
            let opened = LISTS.read().opened_playlist.as_ref().map(|(_, t)| t.clone());
            let tracks = opened.unwrap_or_else(|| {
                let st = core.state.read();
                match self.active_lib_sub() {
                    LibrarySubTab::Likes => st.liked_tracks.clone(),
                    LibrarySubTab::Offline => st.offline_tracks.iter().map(|(t, _)| t.clone()).collect(),
                    LibrarySubTab::History => st.history_tracks.clone(),
                    LibrarySubTab::Playlists => Vec::new(),
                }
            });
            if tracks.is_empty() {
                self.show_toast(cx, "Здесь пока нет треков");
            } else {
                runtime::spawn(async move {
                    if mode == Random {
                        core.play_queue_shuffled(tracks).await;
                    } else if mode == Smart {
                        core.play_queue_smart_shuffle(tracks, None).await;
                    } else if mode == Dj {
                        core.play_queue_dj_mix(tracks, 0).await;
                    } else {
                        core.play_queue(tracks, 0, false).await;
                    }
                });
            }
        }
    }

    fn submit_search(&mut self, cx: &mut Cx) {
        let q = self.ui.text_input(cx, ids!(search_input)).text();
        let q = q.trim().to_string();
        self.reset_search_scroll(cx);
        if q.is_empty() {
            self.clear_search(cx);
            return;
        }
        if self.search_requested.is_some() || LISTS.read().search_resp.is_some() { return; }
        {
            let mut lists = LISTS.write();
            lists.search_resp = None;
            lists.search_in_progress = true;
            lists.search_failed = false;
        }
        self.rebuild_lists();
        self.ui.redraw(cx);
        let (tx, rx) = std::sync::mpsc::channel();
        self.search_requested = Some(rx);
        if let Some(client) = runtime::get_core().and_then(|core| core.client()) {
            runtime::spawn(async move {
                let _ = tx.send(client.search(&q, "all", 0).await.ok());
            });
        }
    }

    fn reset_search_scroll(&self, cx: &mut Cx) {
        let list = self.ui.portal_list(cx, ids!(search_list.list));
        list.stop_scrolling();
        list.set_first_id_and_scroll(0, 0.0);
    }

    fn clear_search(&mut self, cx: &mut Cx) {
        cx.stop_timer(self.search_timer);
        self.search_requested = None;
        self.ui.text_input(cx, ids!(search_input)).set_text(cx, "");
        self.ui.view(cx, ids!(clear_search)).set_visible(cx, false);
        cx.set_key_focus(Area::Empty);
        cx.hide_text_ime();
        {
            let mut lists = LISTS.write();
            lists.search_entries = Arc::default();
            lists.search_resp = None;
            lists.search_in_progress = false;
            lists.search_failed = false;
        }
        self.reset_search_scroll(cx);
        self.ui.redraw(cx);
    }

    fn discard_folder_input(&self, cx: &mut Cx) {
        self.ui.text_input(cx, ids!(folder_name)).set_text(cx, "");
        cx.set_key_focus(Area::Empty);
        cx.hide_text_ime();
    }

    fn library_back(&mut self, cx: &mut Cx) {
        self.discard_folder_input(cx);
        if self.moving_playlist.take().is_some() {
            self.set_tab(cx, MobileTab::Library);
            return;
        }
        if LISTS.read().opened_playlist.is_none() && self.folder.take().is_some() {
            self.set_tab(cx, MobileTab::Library);
            return;
        }
        if self.return_to_search {
            self.return_to_search = false;
            LISTS.write().opened_playlist = None;
            self.set_tab(cx, MobileTab::Search);
            return;
        }
        LISTS.write().opened_playlist = None;
        self.rebuild_lists();
        self.sync_ui(cx);
    }

    fn folder_row(name: String, subtitle: String, action: EntryAction) -> ListEntry {
        ListEntry {
            title: name, subtitle, action, meta: "›".into(),
            is_ai: false, can_like: false, is_liked: false, cover_url: None,
        }
    }

    fn active_lib_sub(&self) -> LibrarySubTab {
        self.lib_sub.unwrap_or(LibrarySubTab::Likes)
    }

    fn show_library_section(&mut self, cx: &mut Cx, section: LibrarySubTab) {
        let list = self.ui.portal_list(cx, ids!(library_list.list));
        self.discard_folder_input(cx);
        let old = self.active_lib_sub() as usize;
        if LISTS.read().opened_playlist.is_none() && self.folder.is_none() {
            if let Some(inner) = list.borrow() {
                self.lib_positions[old] = (inner.first_id(),inner.first_scroll());
            }
        }
        self.moving_playlist = None;
        self.folder = None;
        self.return_to_search = false;
        LISTS.write().opened_playlist = None;
        self.lib_sub = Some(section);
        self.rebuild_lists();
        let (index, offset) = self.lib_positions[section as usize];
        let max = LISTS.read().library_entries.len().saturating_sub(1);
        list.stop_scrolling();
        list.set_first_id_and_scroll(index.min(max),offset);
        self.sync_ui(cx);
    }

    fn set_tab(&mut self, cx: &mut Cx, tab: MobileTab) {
        if self.tab == Some(MobileTab::Search) && tab != MobileTab::Search {
            cx.stop_timer(self.search_timer);
            cx.set_key_focus(Area::Empty);
            cx.hide_text_ime();
        }
        let was_queue = matches!(self.tab, Some(MobileTab::Queue | MobileTab::DjMix));
        let is_queue = matches!(tab, MobileTab::Queue | MobileTab::DjMix);
        if is_queue && !was_queue {
            self.queue_origin = self.tab;
            self.queue_from_player = self.now_playing_open;
            self.show_played_queue(cx, false);
        } else if !is_queue {
            self.queue_from_player = false;
        }
        if tab != MobileTab::Queue {
            self.close_queue_form(cx);
        }
        self.tab = Some(tab);
        if tab == MobileTab::Settings {
            self.refresh_storage(false);
            if let Some(core) = runtime::get_core() {
                if core.state.read().settings.ynison_enabled {
                    runtime::spawn(async move { core.refresh_ynison(false).await; });
                }
            }
        }
        self.ui.view(cx, ids!(page_eq)).set_visible(cx, tab == MobileTab::Equalizer);
        WAVE_VISIBLE.store(tab == MobileTab::Home && !self.now_playing_open, std::sync::atomic::Ordering::Relaxed);
        self.ui.view(cx, ids!(page_dj)).set_visible(cx, tab == MobileTab::DjMix);
        let selected = if is_queue {
            self.queue_origin.unwrap_or(MobileTab::Home)
        } else { tab };
        let home = matches!(selected, MobileTab::Home | MobileTab::Studio | MobileTab::Stats);
        if tab == MobileTab::Search {
            let retry = {
                let lists = LISTS.read();
                lists.search_resp.is_none() && !lists.search_in_progress && !lists.search_failed
            };
            if retry && !self.ui.text_input(cx, ids!(search_input)).text().trim().is_empty() {
                cx.stop_timer(self.search_timer);
                self.search_timer = cx.start_timeout(0.35);
            }
            for (i, id) in [ids!(filter_0), ids!(filter_1), ids!(filter_2), ids!(filter_3)].into_iter().enumerate() {
                set_seg_active(&self.ui, cx, id, i == self.search_filter);
            }
        }
        if tab == MobileTab::Library {
            set_seg_active(&self.ui, cx, ids!(btn_lib_likes), self.active_lib_sub() == LibrarySubTab::Likes);
        }
        self.ui.view(cx, ids!(page_studio)).set_visible(cx, tab == MobileTab::Studio);
        self.ui.view(cx, ids!(page_stats)).set_visible(cx, tab == MobileTab::Stats);
        self.ui.view(cx, ids!(page_jam)).set_visible(cx, tab == MobileTab::Jam);
        if tab == MobileTab::Studio { self.sync_studio(cx); }
        if tab == MobileTab::Stats {
            self.request_stats(cx, self.stats_days);
        }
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

        set_tab_visual(&self.ui, cx, ids!(nav_home), home);
        set_tab_visual(&self.ui, cx, ids!(nav_search), selected == MobileTab::Search);

        set_tab_visual(&self.ui, cx, ids!(nav_library), selected == MobileTab::Library);
        set_tab_visual(&self.ui, cx, ids!(nav_settings), matches!(selected, MobileTab::Settings | MobileTab::Equalizer));
        set_tab_visual(
            &self.ui,
            cx,
            ids!(nav_jam),
            selected == MobileTab::Jam,
        );

        self.rebuild_lists();
        self.sync_ui(cx);
    }

    fn request_stats(&mut self, cx: &mut Cx, days: Option<i64>) {
        // The core response carries no period. Keep one request in flight.
        if self.stats_busy { return; }
        let Some(core) = runtime::get_core() else { return };
        self.stats_busy = true;
        self.stats_days = days;
        set_seg_active(&self.ui, cx, ids!(range_0), days == Some(7));
        set_seg_active(&self.ui, cx, ids!(range_1), days == Some(30));
        set_seg_active(&self.ui, cx, ids!(range_2), days.is_none());
        self.ui.label(cx, ids!(stats_hours)).set_text(cx, "…");
        self.ui.label(cx, ids!(stats_counts)).set_text(cx, "Обновляем статистику…");
        self.ui.label(cx, ids!(stats_details)).set_text(cx, "");
        LISTS.write().hourly_counts = [0; 24];
        self.ui.view(cx, ids!(stats_rankings)).set_visible(cx, false);
        self.ui.redraw(cx);
        core.load_listening_stats(days);
    }

    fn render_stats(&self, cx: &mut Cx, report: &ListeningStatsReport) {
        self.ui.view(cx, ids!(stats_rankings)).set_visible(cx, true);
        LISTS.write().hourly_counts = report.hourly_plays;
        let bpm = report.avg_bpm.map(|v| format!("{v:.0} BPM")).unwrap_or_else(|| "BPM —".into());
        self.ui.label(cx, ids!(stats_hours)).set_text(cx, &format!("{:.1} ч", report.total_hours).replace('.', ","));
        let counts = if report.total_plays == 0 && report.total_skips == 0 {
            "Пока нет прослушиваний за этот период".to_owned()
        } else {
            format!("Прослушиваний: {}   ·   Пропусков: {}", report.total_plays, report.total_skips)
        };
        self.ui.label(cx, ids!(stats_counts)).set_text(cx, &counts);
        self.ui.label(cx, ids!(stats_details)).set_text(cx,
            &format!("В среднем прослушано {}%   ·   {}", report.completion_pct, bpm));

        let tracks = report.top_tracks.iter().map(|t|
            (format!("{} — {}", t.title, t.artist), t.plays)).collect::<Vec<_>>();
        let artists = report.top_artists.iter().map(|a|
            (a.artist.clone(), a.plays)).collect::<Vec<_>>();
        let skips = report.most_skipped.iter().map(|t|
            (format!("{} — {}", t.title, t.artist), t.plays)).collect::<Vec<_>>();
        let hours = report.hourly_plays.chunks_exact(3).enumerate().map(|(i, counts)| {
            counts.iter().enumerate().map(|(j, n)| format!("{:02}ч  {}", 3*i+j, n))
                .collect::<Vec<_>>().join("    ·    ")
        }).collect::<Vec<_>>();
        let mut rows = |ids: &[&[LiveId]], values: &[(String, u32)]| {
            for (i, id) in ids.iter().enumerate() {
                let row = self.ui.view(cx, *id);
                row.set_visible(cx, i == 0 || i < values.len());
                if let Some((title, count)) = values.get(i) {
                    row.label(cx, ids!(place)).set_text(cx, &(i + 1).to_string());
                    row.label(cx, ids!(caption)).set_text(cx, title);
                    row.label(cx, ids!(count)).set_text(cx, &count.to_string());
                } else if i == 0 {
                    row.label(cx, ids!(place)).set_text(cx, "");
                    row.label(cx, ids!(caption)).set_text(cx, "Пока нет данных");
                    row.label(cx, ids!(count)).set_text(cx, "");
                }
            }
        };
        rows(&[ids!(rank_tracks_0), ids!(rank_tracks_1), ids!(rank_tracks_2), ids!(rank_tracks_3), ids!(rank_tracks_4), ids!(rank_tracks_5), ids!(rank_tracks_6), ids!(rank_tracks_7), ids!(rank_tracks_8), ids!(rank_tracks_9)], &tracks);
        rows(&[ids!(rank_artists_0), ids!(rank_artists_1), ids!(rank_artists_2), ids!(rank_artists_3), ids!(rank_artists_4), ids!(rank_artists_5), ids!(rank_artists_6), ids!(rank_artists_7), ids!(rank_artists_8), ids!(rank_artists_9)], &artists);
        rows(&[ids!(rank_skips_0), ids!(rank_skips_1), ids!(rank_skips_2), ids!(rank_skips_3), ids!(rank_skips_4), ids!(rank_skips_5), ids!(rank_skips_6), ids!(rank_skips_7)], &skips);
        let hour_labels = [ids!(rank_hours_0), ids!(rank_hours_1), ids!(rank_hours_2), ids!(rank_hours_3),
                           ids!(rank_hours_4), ids!(rank_hours_5), ids!(rank_hours_6), ids!(rank_hours_7)];
        for (id, value) in hour_labels.into_iter().zip(hours) {
            self.ui.label(cx, id).set_text(cx, &value);
        }
    }

    fn show_toast(&mut self, cx: &mut Cx, msg: &str) {
        self.toast_ticks = 16;
        self.ui.label(cx, ids!(toast_label)).set_text(cx, msg);
        self.ui.view(cx, ids!(toast_bar)).set_visible(cx, true);
        self.ui.redraw(cx);
    }

    fn rebuild_lists(&self) {
        if self.metrics.enabled { self.metrics.lists.set(self.metrics.lists.get()+1); }
        let Some(core) = runtime::get_core() else {
            return;
        };
        let _rt_guard = runtime::tokio_rt().enter();

        {
            let st = core.state.read();
            let mut lists = LISTS.write();
            // 1a. Editorial Shelf ("Для вас")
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
                                    cover_url: pl.cover_url(400),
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
                    cover_url: p.cover_url.clone(),
                    action: EntryAction::WavePreset {
                        seeds: p.seeds.clone(),
                        title: p.name.clone(),
                    },
                });
            }
            lists.editorial_cards = Arc::new(editorial);

            // 1b. Personal Playlists Shelf
            let mut pls = Vec::new();
            for pl in &st.playlists {
                pls.push(CardEntry {
                    title: pl.title.clone(),
                    subtitle: format!("{} треков", pl.track_count),
                    cover_url: pl.cover_url(400),
                    action: EntryAction::OpenPlaylist {
                        owner_uid: pl.owner_uid(),
                        kind: pl.kind,
                        title: pl.title.clone(),
                    },
                });
            }
            lists.playlist_cards = Arc::new(pls);

            // 2. Search list
            let mut search = Vec::new();
            if let Some(ref resp) = lists.search_resp {
                if let Some(trs) = resp.tracks.as_ref().filter(|_| self.search_filter == 0) {
                    let all_tracks = Arc::new(trs.results.clone());
                    for (i, t) in trs.results.iter().enumerate() {
                        search.push(ListEntry {
                            title: t.display_title(),
                            subtitle: t.artist_names(),
                            meta: fmt_time(t.duration_secs()),
                            is_ai: false,
                            cover_url: t.cover_url(200),

                            is_liked: st.liked_ids.contains(&t.id),
                            can_like: true,
                            action: EntryAction::PlayTrackInList {
                                tracks: Arc::clone(&all_tracks),
                                index: i,
                            },
                        });
                    }
                }
                if let Some(bucket) = resp.artists.as_ref().filter(|_| self.search_filter == 1) {
                    for artist in &bucket.results {
                        search.push(ListEntry {
                            title: artist.name.clone(),
                            subtitle: "Популярные треки".into(),
                            meta: "›".into(),
                            cover_url: artist.cover_url(200),
                            is_ai: false, is_liked: false, can_like: false,
                            action: EntryAction::Artist(artist.id.clone()),
                        });
                    }
                }
                if let Some(bucket) = resp.albums.as_ref().filter(|_| self.search_filter == 2) {
                    for album in &bucket.results {
                        search.push(ListEntry {
                            title: album.title.clone(),
                            subtitle: album.artist_names(),
                            meta: album.year.map(|y| y.to_string()).unwrap_or_default(),
                            cover_url: album.cover_url(200),
                            is_ai: false, is_liked: false, can_like: false,
                            action: EntryAction::Album(album.id.clone()),
                        });
                    }
                }
                if let Some(pls) = resp.playlists.as_ref().filter(|_| self.search_filter == 3) {
                    for pl in pls.results.iter() {
                        search.push(ListEntry {
                            title: pl.title.clone(),
                            subtitle: format!("Плейлист · {} треков", pl.track_count),
                            meta: String::new(),
                            is_ai: false,
                            cover_url: pl.cover_url(200),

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
            lists.search_entries = Arc::new(search);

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
                        cover_url: t.cover_url(200),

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
                                cover_url: t.cover_url(200),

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
                        let choosing = self.moving_playlist.is_some();
                        if !choosing && self.folder.is_none() {
                            for folder in &st.settings.folders {
                                let count = folder.items.iter().filter(|k| k.starts_with("pl:")).count();
                                let hint = format!("Папка · плейлистов: {count}");
                                lib.push(Self::folder_row(folder.name.clone(), hint, EntryAction::Folder(folder.id.clone())));
                            }
                        }
                        for pl in &st.playlists {
                            let key = format!("pl:{}:{}", pl.owner_uid(), pl.kind);
                            if choosing || st.settings.item_folder_id(&key) != self.folder.as_deref() { continue; }
                            lib.push(ListEntry {
                                title: pl.title.clone(),
                                subtitle: format!("{} треков", pl.track_count),
                                meta: String::new(),
                                is_ai: false,
                                cover_url: pl.cover_url(200),

                                is_liked: false,
                                can_like: false,
                                action: EntryAction::FiledPlaylist {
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
                                cover_url: t.cover_url(200),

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
                                cover_url: t.cover_url(200),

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
            lists.library_entries = Arc::new(lib);

            // 4. Queue list
            let mut queue = Vec::with_capacity(st.queue.len());
            for (i, t) in st.queue.iter().enumerate() {
                let is_ai = st.ai_injected_ids.contains(&t.id);
                queue.push(ListEntry {
                    title: t.display_title(),
                    subtitle: t.artist_names(),
                    meta: fmt_time(t.duration_secs()),
                    is_ai,
                    cover_url: t.cover_url(200),

                    is_liked: st.liked_ids.contains(&t.id),
                    can_like: true,
                    action: EntryAction::JumpQueue { index: i, revision: st.queue_revision },
                });
            }
            lists.queue_entries = Arc::new(queue);

            // Lyrics belong to the current track, not to the catalog.
        }

    }

    fn show_wave_preview(&self, cx: &mut Cx, track: Option<&Track>, liked: bool) {
        self.ui.view(cx, ids!(wave_resume)).set_visible(cx, track.is_some());
        if let Some(track) = track {
            self.ui.label(cx, ids!(resume_title)).set_text(cx, &track.display_title());
            self.ui.label(cx, ids!(resume_artist)).set_text(cx, &track.artist_names());
            self.ui.view(cx, ids!(btn_wave_like.liked)).set_visible(cx, liked);
            self.ui.view(cx, ids!(btn_wave_like.unliked)).set_visible(cx, !liked);
        }
    }

    fn tick_playback(&mut self, cx: &mut Cx) {
        #[cfg(target_os = "android")]
        if self.tab == Some(MobileTab::Settings) {
            let responding = crate::android_auto::service_responding();
            if self.service_status != Some(responding) {
                self.service_status = Some(responding);
                self.ui.label(cx, ids!(service_info)).set_text(cx, if responding {
                    "Служба плеера отвечает. Проверьте кнопки в панели мультимедиа."
                } else {
                    "Нет сигнала от службы. Запустите музыку и проверьте настройки уведомлений."
                });
            }
        }
        if let Some(result) = self.wave_read.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.wave_read = None;
            self.wave_preview = result;
            self.playback_stamp = None;
        }
        let Some(core) = runtime::get_core() else { return };
        let (stamp, duration) = {
            let st = core.state.read();
            ((st.queue_revision, st.queue_index, st.current_track.as_ref().map(|t| t.id.clone()),
              st.is_playing, st.is_buffering, st.dj_mixing, st.liked_ids.len(), st.playlists.len(),
              st.offline_tracks.len(), st.history_tracks.len(), st.liked_tracks.len(),
              st.current_cover_path.clone()), st.duration_secs)
        };
        if self.playback_stamp.as_ref() != Some(&stamp) {
            let catalog_changed = self.playback_stamp.as_ref().is_some_and(|old|
                (old.6, old.7, old.8, old.9, old.10) != (stamp.6, stamp.7, stamp.8, stamp.9, stamp.10));
            self.playback_stamp = Some(stamp);
            if catalog_changed { self.rebuild_lists(); }
            self.sync_ui(cx);
            return;
        }
        if matches!(self.tab, Some(MobileTab::Jam | MobileTab::Studio | MobileTab::DjMix)) {
            self.sync_ui(cx);
        }
        if duration <= 0.0 { return; }
        let pos = core.live_position_secs();
        let frac = (pos / duration).clamp(0.0, 1.0) as f32;
        {
            let mut l = LISTS.write();
            if l.seek_dragging || l.progress_frac == frac { return; }
            l.progress_frac = frac;
        }
        if self.now_playing_open {
            self.ui.label(cx, ids!(np_pos_label)).set_text(cx, &fmt_time(pos));
            self.ui.widget(cx, ids!(np_seek)).redraw(cx);
            if self.lyrics_open { self.sync_lyrics(cx, pos); }
        } else {
            self.ui.widget(cx, ids!(mini_progress)).redraw(cx);
        }
    }

    fn sync_ui(&mut self, cx: &mut Cx) {
        if self.metrics.enabled { self.metrics.syncs += 1; }
        let Some(core) = runtime::get_core() else {
            return;
        };
        let live_pos = core.live_position_secs();
        let mut st = core.state.read();
        if self.queue_snapshot != Some(st.queue_revision) ||
            LISTS.read().playlist_cards.is_empty() && !st.playlists.is_empty() {
            self.queue_snapshot = Some(st.queue_revision);
            drop(st);
            self.rebuild_lists();
            st = core.state.read();
        }
        {
            let mut lists = LISTS.write();
            lists.queue_index = st.queue_index;
            lists.current_track_id = st.current_track.as_ref().map(|t| t.id.clone());
        }
        let mut cover_request = None;
        let mut lyrics_request = None;
        self.apply_palette(cx, &st.settings.theme_accent, &st.settings.theme_bg);
        for (i, id) in [ids!(filter_0), ids!(filter_1), ids!(filter_2), ids!(filter_3)].into_iter().enumerate() {
            set_seg_active(&self.ui, cx, id, i == self.search_filter);
        }

        if self.tab == Some(MobileTab::Stats) {
            self.ui.label(cx, ids!(btn_tracking.label)).set_text(cx,
                if st.settings.modules.listening_stats { "Приостановить сбор статистики" }
                else { "Включить сбор статистики" });
        }
        if self.tab == Some(MobileTab::Jam) {
            let jam = &st.jam;
            let active = jam.role != JamRole::Off;
            let enabled = st.settings.modules.jam_enabled;
            self.ui.view(cx, ids!(jam_live)).set_visible(cx, active);
            self.ui.view(cx, ids!(jam_lobby)).set_visible(cx, enabled && !active);
            self.ui.view(cx, ids!(btn_enable_jam)).set_visible(cx, !active);
            self.ui.label(cx, ids!(btn_enable_jam.label)).set_text(cx,
                if enabled { "Отключить модуль Jam" } else { "Включить Jam" });
            self.ui.label(cx, ids!(jam_role)).set_text(cx, match jam.role {
                JamRole::Off if !enabled => "Модуль выключен",
                JamRole::Off => "Слушайте вместе",
                JamRole::Host => "Вы ведущий",
                JamRole::Guest => "Вы гость",
            });
            self.ui.label(cx, ids!(jam_address)).set_text(cx,
                if jam.room_code.is_empty() { &jam.room_url } else { &jam.room_code });
            self.ui.label(cx, ids!(jam_connections)).set_text(cx,
                &format!("Подключений: {}", jam.peer_count));
            self.ui.label(cx, ids!(jam_status)).set_text(cx,
                &format!("{}   ·   P2P: {}   ·   Реле: {}", jam.status, jam.p2p_peers, jam.relay_count));
            self.ui.label(cx, ids!(btn_leave.label)).set_text(cx,
                if jam.role == JamRole::Host { "Завершить Jam" } else { "Выйти из комнаты" });
            self.ui.label(cx, ids!(jam_help)).set_text(cx,
                if jam.role == JamRole::Host { "Передайте код или адрес только участникам комнаты." }
                else { "Чтобы предложить трек, нажмите ••• рядом с ним и выберите «Добавить в Jam»." });
        }



        // Home Wave Hero
        #[cfg(target_os = "android")]
        let wants_service = st.current_track.is_some() && (st.is_playing || st.is_buffering);
        let owner = st.account.as_ref().map(|a| a.account.uid);
        if self.wave_owner != owner {
            self.wave_owner = owner;
            self.wave_preview = None;
            self.wave_read = None;
            if owner.is_some() && !st.wave_active {
                let (tx, rx) = std::sync::mpsc::channel();
                self.wave_read = Some(rx);
                let player = core.clone();
                runtime::spawn(async move {
                    // Switching accounts or starting a station drops the old receiver.
                    let _ = tx.send(player.mobile_wave_preview().await);
                });
            }
        }
        if st.wave_active && owner.is_some() && st.current_track.is_some() {
            self.wave_read = None;
            self.wave_preview = st.current_track.clone();
        }
        let preview = self.wave_preview.as_ref().filter(|t| !st.wave_active
            && st.current_track.as_ref().is_none_or(|cur| cur.id != t.id));
        self.show_wave_preview(cx, preview, preview.is_some_and(|t| st.liked_ids.contains(&t.id)));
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
        self.ui.label(cx, ids!(wave_sub_lbl)).set_visible(cx, st.wave_active && !st.wave_title.is_empty() && st.wave_title != "Моя волна");
        self.ui
            .label(cx, ids!(row_home_likes.content.body.sub))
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

        // Mini-player + ProgressFill + Fullscreen Now Playing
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

            let saved = st.offline_tracks.iter().any(|(t, _)| t.id == tr.id);
            self.ui.label(cx, ids!(btn_np_offline.label)).set_text(cx,
                if saved { "Скачано" } else { "Скачать" });
            let mini_title = if st.dj_mixing {
                if let Some(ref nxt) = st.dj_next_track {
                    format!("{} › {}", tr.display_title(), nxt.display_title())
                } else {
                    tr.display_title()
                }
            } else {
                tr.display_title()
            };
            self.ui.label(cx, ids!(mini_current.mini_title)).set_text(cx, &mini_title);
            self.ui
                .label(cx, ids!(mini_current.mini_artist))
                .set_text(cx, &tr.artist_names());
            self.ui
                .view(cx, ids!(mini_ico_play))
                .set_visible(cx, !st.is_playing);
            self.ui
                .view(cx, ids!(mini_ico_pause))
                .set_visible(cx, st.is_playing);

            let is_liked = st.liked_ids.contains(&tr.id);
            self.ui.view(cx, ids!(btn_mini_like.liked)).set_visible(cx, is_liked);
            self.ui.view(cx, ids!(btn_mini_like.unliked)).set_visible(cx, !is_liked);

            // Fullscreen Now Playing
            self.ui
                .label(cx, ids!(caption_current.np_title))
                .set_text(cx, &tr.display_title());
            self.ui
                .label(cx, ids!(caption_current.np_artist))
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
                    "Аудио"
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
                cover_request = tr.cover_url(400);
            }
            self.ui.widget(cx, ids!(mini_current.mini_cover)).set_visible(cx, resolved_cover.is_some());
            self.ui.widget(cx, ids!(art_current.np_cover)).set_visible(cx, resolved_cover.is_some());
            self.ui.view(cx, ids!(art_current.np_placeholder)).set_visible(cx, resolved_cover.is_none());
            self.ui.widget(cx, ids!(queue_now_cover)).set_visible(cx, resolved_cover.is_some());
            if resolved_cover != self.last_cover_path && resolved_cover.is_some() {
                let mut loaded = false;
                if let Some(ref p) = resolved_cover {
                    if self
                        .ui
                        .image(cx, ids!(mini_current.mini_cover))
                        .load_image_file_by_path_async(cx, p)
                        .is_ok()
                    {
                        let _ = self
                            .ui
                            .image(cx, ids!(art_current.np_cover))
                            .load_image_file_by_path_async(cx, p);
                        let _ = self.ui
                            .image(cx, ids!(queue_now_cover))
                            .load_image_file_by_path_async(cx, p);
                        loaded = true;
                    }
                }
                if loaded {
                    self.last_cover_path = resolved_cover;
                }
            }

            if self.lyrics_open && self.now_playing_open {
                let need_fetch = LISTS.read().lyrics_track_id.as_deref() != Some(tr.id.as_str());
                if need_fetch {
                    {
                        let mut lists = LISTS.write();
                        lists.lyrics_track_id = Some(tr.id.clone());
                        lists.lyrics = None;
                        lists.lyrics_loading = true;
                        lists.lyrics_failed = false;
                        lists.active_line = None;
                    }
                    lyrics_request = Some(tr.id.clone());
                }
            }
        } else {
            self.ui.view(cx, ids!(mini_player)).set_visible(cx, false);
        }

        let guest = st.jam.role == JamRole::Guest;
        self.ui.view(cx, ids!(btn_np_more)).set_visible(cx, !guest);

        self.sync_queue_screen(cx, &st);

        // Library header & active subtab chip
        let library_empty_message = match self.active_lib_sub() {
            _ if self.moving_playlist.is_some() => "Назовите папку. Плейлист переместится после создания.",
            _ if LISTS.read().opened_playlist.is_some() => "В этой подборке нет доступных треков",
            LibrarySubTab::Likes => "Отметьте трек сердечком, чтобы он появился здесь",
            LibrarySubTab::Playlists => "Здесь появятся ваши плейлисты и папки",
            LibrarySubTab::Offline => "Скачайте трек через меню ⋯, чтобы слушать без интернета",
            LibrarySubTab::History => "Здесь появятся треки, которые вы слушали",
        };
        LISTS.write().library_empty_message = library_empty_message;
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

        self.ui.view(cx, ids!(library_controls)).set_visible(cx,
            !guest && !LISTS.read().library_entries.is_empty() && (opened_pl_title.is_some() || active_sub != LibrarySubTab::Playlists));
        let browsing = active_sub == LibrarySubTab::Playlists && opened_pl_title.is_none();
        let choosing = self.moving_playlist.is_some();
        let in_folder = self.folder.is_some() && !choosing;
        self.ui.view(cx, ids!(folder_controls)).set_visible(cx, browsing);
        let empty = st.settings.folders.iter().any(|f| Some(&f.id) == self.folder.as_ref() && f.items.is_empty());
        self.ui.view(cx, ids!(remove_empty_folder)).set_visible(cx, browsing && in_folder && empty);
        self.ui.label(cx, ids!(btn_folder_save.label)).set_text(cx,
            if in_folder { "Переименовать" } else { "Создать папку" });
        if let Some(pl_title) = opened_pl_title {
            self.ui.view(cx, ids!(btn_lib_back)).set_visible(cx, true);
            self.ui
                .label(cx, ids!(lib_header_label))
                .set_text(cx, &pl_title);
        } else {
            self.ui.view(cx, ids!(btn_lib_back)).set_visible(cx, browsing && (in_folder || choosing));
            let sub_lbl: String = match active_sub {
                LibrarySubTab::Playlists if choosing => "Новая папка".into(),
                LibrarySubTab::Playlists => st.settings.folders.iter()
                    .find(|f| Some(&f.id) == self.folder.as_ref()).map(|f| f.name.clone())
                    .unwrap_or_else(|| "Медиатека".into()),
                _ => "Медиатека".into(),
            };
            self.ui
                .label(cx, ids!(lib_header_label))
                .set_text(cx, &sub_lbl);
        }

        if self.tab == Some(MobileTab::Settings) {
            let acc_txt = if let Some(acc) = &st.account {
                let name = acc.account.display_name.as_deref().filter(|s| !s.is_empty())
                    .unwrap_or(&acc.account.login);
                name.to_owned()
            } else if self.local_access {
                "Без сети".into()
            } else {
                "Вы не вошли".into()
            };
            self.ui.label(cx, ids!(account_label)).set_text(cx, &acc_txt);
            self.ui.label(cx, ids!(btn_account_action.label)).set_text(cx,
                if st.account.is_some() { "Выйти" } else { "Войти" });
            self.ui.label(cx, ids!(device_info)).set_visible(cx, st.settings.ynison_enabled);
            if st.settings.ynison_enabled {
                let message = st.ynison.as_ref().map(|snap| {
                    let name = snap.active_device_name.as_deref().unwrap_or("Нет активного устройства");
                    format!("{name} · {} · устройств {}", if snap.paused { "Пауза" } else { "Играет" }, snap.device_count)
                }).unwrap_or_else(|| "Нет данных об устройствах Яндекса.".into());
                self.ui.label(cx, ids!(device_info)).set_text(cx, &message);
            }
        }

        self.sync_preferences(cx, &st.settings);
        self.season(cx, &st.settings);
        self.ui.label(cx, ids!(np_eq.label)).set_text(cx, if st.settings.eq.enabled {"EQ •"} else {"EQ"});

        // Cover lookups and service callbacks can take a write lock on the player.
        drop(st);
        if let Some(url) = cover_request { visible_cover(&url); }
        if let Some(id) = lyrics_request { self.request_lyrics(cx, &core, id); }
        #[cfg(target_os = "android")]
        {
            if wants_service && !self.media_started {
                if crate::android_auto::start_playback_service().is_err() {
                    self.show_toast(cx, "Android не разрешил управление в фоне");
                }
            }
            self.media_started = wants_service;
        }
        if self.now_playing_open && self.lyrics_open { self.sync_lyrics(cx, live_pos); }
        self.ui.redraw(cx);
    }

    fn finish_auth(&mut self, cx: &mut Cx, message: &str) {
        self.auth_flow = None;
        self.confirm_url = None;
        self.ui.label(cx, ids!(btn_login.label)).set_text(cx, "Войти через Яндекс");
        self.ui.label(cx, ids!(login_hint)).set_text(cx, "");
        self.ui.label(cx, ids!(auth_error)).set_text(cx, message);
        self.ui.view(cx, ids!(btn_open_oauth)).set_visible(cx, false);
    }

    fn open_login(&self, cx: &mut Cx, url: &str) {
        #[cfg(target_os = "android")]
        {
            use crate::android_auto::{Destination, open_activity};
            if open_activity(Destination::Login(url)).is_err() {
                self.ui.label(cx, ids!(auth_error)).set_text(cx, "Не удалось открыть браузер. Проверьте браузер по умолчанию.");
            }
        }
        #[cfg(not(target_os = "android"))]
        cx.open_url(url, OpenUrlInPlace::No);
    }

    fn poll_login(&mut self, cx: &mut Cx) {
        match self.auth_flow.as_mut().and_then(|login| login.next()) {
            Some(crate::login::Update::Confirm { url, code }) => {
                self.ui.label(cx, ids!(login_hint)).set_text(cx, &format!("Код подтверждения  {code}"));
                self.ui.view(cx, ids!(btn_open_oauth)).set_visible(cx, true);
                self.open_login(cx, &url);
                self.confirm_url = Some(url);
            }
            Some(crate::login::Update::Failed(message)) => self.finish_auth(cx, message),
            None => {}
        }
    }

    fn process_notifications(&mut self, cx: &mut Cx) {
        // Each submission owns its receiver. Dropping it also discards late failures.
        if let Some(rx) = &self.search_requested {
            let result = rx.try_recv();
            if !matches!(result, Err(std::sync::mpsc::TryRecvError::Empty)) {
                let response = result.unwrap_or_default();
                self.search_requested = None;
                {
                    let mut lists = LISTS.write();
                    lists.search_in_progress = false;
                    lists.search_failed = response.is_none();
                    lists.search_resp = response;
                }
                self.rebuild_lists();
                self.ui.redraw(cx);
            }
        }
        let notifs = runtime::drain_notifications();
        if notifs.is_empty() {
            return;
        }
        let mut need_rebuild = false;
        let mut sync = false;
        for n in notifs {
            if !matches!(&n, CoreNotification::CoverReady { .. }) { sync = true; }
            match n {
                CoreNotification::AuthReady(_) => {
                    self.local_access = false;
                    self.refresh_storage(false);
                    self.ui.view(cx, ids!(btn_local)).set_visible(cx, false);
                    self.finish_auth(cx, "");
                    self.ui.view(cx, ids!(auth_overlay)).set_visible(cx, false);
                    self.ui.label(cx, ids!(auth_error)).set_text(cx, "");
                    need_rebuild = true;
                }
                CoreNotification::AuthRequired(err) => {
                    self.local_access = err.is_some() && load_saved_auth().is_some()
                        && runtime::get_core().is_some_and(|c| !c.state.read().offline_tracks.is_empty());
                    self.ui.view(cx, ids!(btn_local)).set_visible(cx, self.local_access);
                    self.finish_auth(cx, "");
                    self.ui.view(cx, ids!(auth_overlay)).set_visible(cx, true);
                    self.ui
                        .label(cx, ids!(auth_error))
                        .set_text(cx, err.as_deref().unwrap_or(""));
                }
                CoreNotification::LastWaveUpdated(last) => self.studio.last_wave = last,
                CoreNotification::RotorCatalogLoaded { stations, last_wave, .. } => {
                    self.studio.last_wave = last_wave;
                    self.studio.stations = stations;
                    self.studio.loading = false;
                    self.studio.page = 0;
                }
                CoreNotification::AiPlaylistGenerated(result) => {
                    self.studio.busy = false;
                    self.studio.status = format!("{} · {} треков. {}", result.title, result.tracks.len(), result.summary);
                    self.studio.result = Some((result.title, result.tracks.into_iter().map(|t| t.track).collect()));
                    self.show_toast(cx, "AI-плейлист готов");
                }
                CoreNotification::AiPlaylistFailed(error) => {
                    self.studio.busy = false;
                    self.studio.status = error;
                }
                CoreNotification::AiPlaylistSaved { title, track_count, .. } => {
                    self.studio.saving = false;
                    self.studio.status = format!("Сохранено в «{title}» · {track_count}");
                }
                CoreNotification::AiPlaylistSaveFailed(error) => {
                    self.studio.saving = false;
                    self.studio.status = error;
                }
                CoreNotification::MultivibeRoomCreated(room) => {
                    self.studio.room = runtime::get_core().and_then(|c|
                        c.state.read().multivibe_rooms.iter().position(|r| r.id == room.id)).unwrap_or(0);
                }
                CoreNotification::ListeningStatsLoaded(report) => {
                    self.stats_busy = false;
                    self.render_stats(cx, &report);
                }
                CoreNotification::JamUpdated(_) => {
                    need_rebuild = true;
                }
                CoreNotification::LibraryUpdated => {
                    need_rebuild = true;
                }
                CoreNotification::LandingLoaded(l) => {
                    LISTS.write().landing = Some(l);
                    need_rebuild = true;
                }
                CoreNotification::ArtistLoaded(info) => {
                    self.open_collection(cx, info.artist.name, info.popular_tracks);
                }
                CoreNotification::AlbumLoaded(album) => {
                    let tracks = album.all_tracks();
                    self.open_collection(cx, album.title, tracks);
                }
                CoreNotification::PlaylistLoaded(pl) => {
                    let tracks: Vec<Track> =
                        pl.tracks.into_iter().filter_map(|i| i.track).collect();
                    self.open_collection(cx, pl.title, tracks);
                }
                CoreNotification::CoverReady { url, path } => {
                    if self.metrics.enabled { self.metrics.covers += 1; }
                    self.covers_since_trim += 1;
                    if self.covers_since_trim >= 64 && self.storage.is_none() {
                        self.refresh_storage(false);
                    }
                    if let Some(core) = runtime::get_core() {
                        sync |= core.state.read().current_track.as_ref().is_some_and(|track|
                            [200,400].iter().any(|&size| track.cover_url(size).as_ref()==Some(&url)));
                    }
                    {
                        let mut lists = LISTS.write();
                        lists.cover_requests.remove(&url);
                        if lists.cover_paths.len() >= 2048 { lists.cover_paths.clear(); }
                        lists.cover_paths.insert(url, path);
                    }
                    self.preview_cover(cx);
                    // The visible rows resolve their URL at draw time.
                    self.ui.redraw(cx);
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
        if self.tab == Some(MobileTab::Studio) { self.sync_studio(cx); }
        if need_rebuild { self.rebuild_lists(); }
        if sync { self.sync_ui(cx); }
    }

    fn open_collection(&mut self, cx: &mut Cx, title: String, tracks: Vec<Track>) {
        if tracks.is_empty() {
            self.show_toast(cx, "Нет доступных треков");
            return;
        }
        self.return_to_search = self.tab == Some(MobileTab::Search);
        LISTS.write().opened_playlist = Some((title, tracks));
        self.set_tab(cx, MobileTab::Library);
    }

    fn execute_entry_action(&mut self, cx: &mut Cx, action: EntryAction) {
        let Some(core) = runtime::get_core() else {
            return;
        };
        if core.state.read().jam.role == JamRole::Guest
            && matches!(&action, EntryAction::PlayTrackInList { .. } | EntryAction::JumpQueue { .. } | EntryAction::WavePreset { .. })
        {
            self.show_toast(cx, "В Jam ведёт хост. Добавьте трек через •••");
            return;
        }
        match action {
            EntryAction::Folder(id) => {
                self.folder = Some(id);
                self.set_tab(cx, MobileTab::Library);
            }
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
            EntryAction::FiledPlaylist { owner_uid, kind, title } | EntryAction::OpenPlaylist {
                owner_uid,
                kind,
                title,
            } => {
                self.show_toast(cx, &format!("Открываем: {title}"));
                runtime::spawn(async move {
                    core.load_playlist(owner_uid, kind).await;
                });
            }
            EntryAction::Artist(id) => {
                self.show_toast(cx, "Загружаем популярные треки…");
                runtime::spawn(async move { core.load_artist(id).await; });
            }
            EntryAction::Album(id) => {
                self.show_toast(cx, "Загружаем альбом…");
                runtime::spawn(async move { core.load_album(id).await; });
            }
            EntryAction::JumpQueue { index, revision } => {
                if core.state.read().queue_revision != revision {
                    self.rebuild_lists();
                    return;
                }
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
        cards: Arc<Vec<CardEntry>>,
    ) {
        let carousel = self.ui.widget(cx, widget_id).portal_list(cx, ids!(list));
        for (item_id, item) in carousel.items_with_actions(actions) {
            if tapped(item.clone(), actions, cx) {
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
        entries: &[ListEntry],
    ) {
        let list = self.ui.widget(cx, widget_id).portal_list(cx, ids!(list));
        for (item_id, item) in list.items_with_actions(actions) {
            let Some(entry) = entries.get(item_id) else {
                continue;
            };
            let swipe = contact(item.widget(cx, ids!(row_pad)), actions);
            let trailing = entry.can_like || matches!(entry.action, EntryAction::FiledPlaylist { .. });
            let more = trailing && (matches!(swipe, Contact::Left | Contact::Right | Contact::LongPress)
                || tapped(item.widget(cx, ids!(more_hit)), actions, cx));
            if more && let EntryAction::FiledPlaylist { owner_uid, kind, title } = &entry.action {
                use choices::{ChoiceEntry, ChoiceValue};
                let Some(core) = runtime::get_core() else { return };
                let source = format!("pl:{owner_uid}:{kind}");
                let options = {
                    let st = core.state.read();
                    let current = st.settings.item_folder_id(&source);
                    let mut options = vec![ChoiceEntry::new(
                        ChoiceValue::MovePlaylist(source.clone(), None), "Без папки", current.is_none(),
                    )];
                    options.extend(st.settings.folders.iter().map(|folder| ChoiceEntry::new(
                        ChoiceValue::MovePlaylist(source.clone(), Some(folder.id.clone())),
                        folder.name.clone(), current == Some(folder.id.as_str()),
                    )));
                    options.push(ChoiceEntry::new(
                        ChoiceValue::NewPlaylistFolder(source), "Новая папка…", false,
                    ));
                    options
                };
                self.open_choices(cx, "Переместить плейлист", title, options);
                return;
            }
            if more || tapped(item.widget(cx, ids!(like_hit)), actions, cx) {
                let Some(core) = runtime::get_core() else { return };
                let (track, slot) = match &entry.action {
                    EntryAction::PlayTrackInList { tracks, index } => (tracks.get(*index).cloned(), None),
                    EntryAction::JumpQueue { index, revision } => {
                        let st = core.state.read();
                        if st.queue_revision != *revision {
                            return;
                        }
                        (st.queue.get(*index).cloned(), Some((*index, *revision)))
                    }
                    _ => continue,
                };
                let Some(track) = track else { return };
                if more {
                    let st = core.state.read();
                    let guest = st.jam.role == JamRole::Guest;
                    self.ui.view(cx, ids!(btn_send_jam)).set_visible(cx, guest);
                    self.ui.view(cx, ids!(btn_next_up)).set_visible(cx, !guest);
                    self.ui.view(cx, ids!(btn_append)).set_visible(cx, !guest);
                    let removable = !guest && slot.is_some_and(|(i, _)| i != st.queue_index);
                    let saved = st.offline_tracks.iter().any(|(t, _)| t.id == track.id);
                    let liked = st.liked_ids.contains(&track.id);
                    drop(st);
                    self.ui.view(cx, ids!(btn_track_like)).set_visible(cx, true);
                    self.ui.label(cx, ids!(btn_track_like.label)).set_text(cx,
                        if liked { "Убрать из избранного" } else { "В избранное" });
                    self.ui.label(cx, ids!(action_title)).set_text(cx, &track.display_title());
                    self.ui.label(cx, ids!(action_artist)).set_text(cx, &track.artist_names());
                    self.ui.view(cx, ids!(btn_remove_entry)).set_visible(cx, removable);
                    self.confirm_download_removal = false;
                    self.ui.label(cx, ids!(btn_save_track.label)).set_text(cx,
                        if saved { "Удалить из загрузок" } else { "Скачать для офлайна" });
                    self.pending_track = Some((track, slot));
                    self.ui.view(cx, ids!(track_actions)).set_visible(cx, true);
                    self.ui.redraw(cx);
                } else {
                    runtime::spawn(async move { core.toggle_like_track(track).await; });
                }
                return;
            } else if swipe == Contact::Tap {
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
        #[cfg(all(test, target_os = "linux"))]
        if self.queue_preview_fixture(cx) {
            return;
        }
        let data_dir = cx.os_type().get_data_dir().map(PathBuf::from);
        runtime::ensure_core_started(data_dir);
        self.studio.request.track_count = 25;
        self.stats_days = Some(7);
        self.tick_timer = cx.start_interval(0.25);
        self.set_tab(cx, MobileTab::Home);
    }

    fn handle_signal(&mut self, cx: &mut Cx) {
        self.process_notifications(cx);
    }

    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.slide.is_some() { return; }
        let _rt_guard = runtime::tokio_rt().enter();
        if self.choice_open {
            self.choice_actions(cx, actions);
            return;
        }
        if self.track_gesture(cx, actions) || self.pull_player(cx, actions) { return; }

        if self.pending_track.is_some() {
            let next = tapped(self.ui.widget(cx, ids!(btn_next_up)), actions, cx);
            let append = tapped(self.ui.widget(cx, ids!(btn_append)), actions, cx);
            let save = tapped(self.ui.widget(cx, ids!(btn_save_track)), actions, cx);
            let saved = save && self.pending_track.as_ref().is_some_and(|(t, _)|
                runtime::get_core().is_some_and(|core| core.state.read().offline_ids.contains(&t.id)));
            if saved && !self.confirm_download_removal {
                self.confirm_download_removal = true;
                self.ui.label(cx, ids!(btn_save_track.label)).set_text(cx, "Точно удалить с телефона?");
                return;
            }
            let remove = tapped(self.ui.widget(cx, ids!(btn_remove_entry)), actions, cx);
            let like = tapped(self.ui.widget(cx, ids!(btn_track_like)), actions, cx);
            let send = tapped(self.ui.widget(cx, ids!(btn_send_jam)), actions, cx);
            if send || next || append || save || remove || like || tapped(self.ui.widget(cx, ids!(actions_scrim)), actions, cx) || tapped(self.ui.widget(cx, ids!(btn_actions_back)), actions, cx) {
                self.ui.view(cx, ids!(track_actions)).set_visible(cx, false);
                if let (Some((track, slot)), Some(core)) = (self.pending_track.take(), runtime::get_core()) {
                    if send {
                        if core.state.read().jam.role == JamRole::Guest {
                            core.jam_guest_add_track(track);
                            self.show_toast(cx, "Запрос отправлен ведущему");
                        }
                    } else if remove {
                        if let Some((index, revision)) = slot {
                            if core.remove_at_revision(index, revision).is_some() {
                                self.show_toast(cx, "Трек убран из очереди");
                            } else {
                                self.show_toast(cx, "Очередь изменилась. Выберите трек ещё раз");
                            }
                        }
                    } else if like {
                        runtime::spawn(async move { core.toggle_like_track(track).await; });
                    } else if saved {
                        runtime::tokio_rt().spawn_blocking(move || core.remove_offline_track(&track.id));
                    } else if save && !self.confirm_download_removal {
                        self.show_toast(cx, "Скачиваем трек…");
                        runtime::spawn(async move { core.download_offline_track(track).await; });
                    } else if next {
                        runtime::spawn(async move { core.enqueue_next(track).await; });
                    } else if append {
                        core.enqueue_tail(track);
                    }
                }
                self.sync_ui(cx);
            }
            return;
        }

        if self.tab == Some(MobileTab::Studio) && !self.now_playing_open {
            if tapped(self.ui.widget(cx, ids!(studio_restart)), actions,cx) {
                if let Some(core) = runtime::get_core() {
                    if core.state.read().jam.role == JamRole::Guest {
                        self.show_toast(cx, "Воспроизведением управляет ведущий Jam");
                    } else {
                        runtime::spawn(async move {
                            core.start_wave(vec!["user:onyourwave".into()], "Моя волна".into()).await;
                        });
                        self.set_tab(cx, MobileTab::Home);
                    }
                }
                return;
            }
            self.studio_actions(cx, actions);
        }
        if tapped(self.ui.widget(cx, ids!(go_ai)), actions, cx) { self.open_studio(cx, true); return; }

        if tapped(self.ui.widget(cx, ids!(pref_measure)),actions,cx) {
            self.metrics = metrics::Metrics { enabled: !self.metrics.enabled,
                blocks: noctune_audio::sink::OUTPUT_SHORT_BLOCKS.load(std::sync::atomic::Ordering::Relaxed),
                ..Default::default() };
            self.show_switch(cx, ids!(pref_measure), self.metrics.enabled);
            return;
        }
        if self.preference_actions(cx, actions) { return; }
        if self.now_playing_open && self.lyrics_open {
            let lyrics = self.ui.portal_list(cx,ids!(lyrics_list.list));
            for (index, row) in lyrics.items_with_actions(actions) {
                if contact(row.widget(cx,ids!(press_pad)),actions) == Contact::Tap {
                    let pos = LISTS.read().lyrics.as_ref().filter(|l| l.synced)
                        .and_then(|l| l.lines.get(index)).map(|l| l.time_secs);
                    if let (Some(t),Some(core)) = (pos,runtime::get_core()) {
                        if core.state.read().jam.role != JamRole::Guest {
                            runtime::spawn(async move {core.seek_secs(t).await;});
                            self.follow_now(cx);
                        }
                    }
                    return;
                }
            }
            if tapped(self.ui.widget(cx,ids!(lyrics_return)), actions,cx) {
                self.follow_now(cx);
                return;
            }
            if tapped(self.ui.widget(cx,ids!(lyrics_retry)),actions,cx) {
                LISTS.write().lyrics_track_id = None;
                self.sync_ui(cx);
                return;
            }
        }
        if tapped(self.ui.widget(cx, ids!(nav_search)), actions, cx) {
            self.set_tab(cx, MobileTab::Search);
        }
        if tapped(self.ui.widget(cx, ids!(nav_settings)), actions, cx) {
            self.set_tab(cx, MobileTab::Settings);
        }
        if tapped(self.ui.widget(cx, ids!(btn_stats_back)), actions, cx) {
            self.set_tab(cx, MobileTab::Home);
        }
        if tapped(self.ui.widget(cx, ids!(btn_queue_back)), actions, cx)
            || tapped(self.ui.widget(cx, ids!(btn_dj_back)), actions, cx) {
            self.go_back(cx);
            return;
        }
        if let Some(core) = runtime::get_core() {
            if self.tab == Some(MobileTab::Stats) {
                for (id, days) in [(ids!(range_0), Some(7)), (ids!(range_1), Some(30)), (ids!(range_2), None)] {
                    if tapped(self.ui.widget(cx, id), actions, cx) {
                        self.request_stats(cx, days);
                    }
                }
                if tapped(self.ui.widget(cx, ids!(btn_tracking)), actions, cx) {
                    core.mutate_modules(|m| m.listening_stats = !m.listening_stats);
                    self.sync_ui(cx);
                }
            }
            if self.tab == Some(MobileTab::Jam) {
                if tapped(self.ui.widget(cx, ids!(btn_enable_jam)), actions, cx) {
                    core.mutate_modules(|m| m.jam_enabled = !m.jam_enabled);
                } else if tapped(self.ui.widget(cx, ids!(btn_host)), actions, cx) {
                    let _ = core.start_jam_host();
                } else if tapped(self.ui.widget(cx, ids!(btn_lan)), actions, cx) {
                    core.start_jam_lan_host();
                } else if tapped(self.ui.widget(cx, ids!(btn_join)), actions, cx) {
                    core.join_jam_room(self.ui.text_input(cx, ids!(jam_input)).text().to_string());
                } else if tapped(self.ui.widget(cx, ids!(btn_leave)), actions, cx) {
                    core.stop_jam();
                } else if tapped(self.ui.widget(cx, ids!(btn_jam_queue)), actions, cx) {
                    self.set_tab(cx, MobileTab::Queue);
                }
            }
        }

        // Guest playback follows the host. Keep browsing, likes and the track menu available.
        if runtime::get_core().is_some_and(|core| core.state.read().jam.role == JamRole::Guest) {
            let restricted = [
                ids!(btn_lib_play), ids!(btn_lib_mix),
                ids!(btn_mini_play), ids!(btn_mini_next), ids!(btn_np_play), ids!(btn_np_next),
                ids!(btn_np_prev), ids!(btn_np_shuffle), ids!(btn_np_repeat),
                ids!(btn_wave_resume), ids!(row_home_smart), ids!(row_home_dj)
            ];
            if contact(self.ui.widget(cx, ids!(wave_pad)), actions) == Contact::Tap
                || restricted.iter().any(|id| tapped(self.ui.widget(cx, *id), actions, cx)) {
                self.show_toast(cx, "Воспроизведением управляет ведущий Jam");
                return;
            }
        }

        // Bottom Tab Bar
        if tapped(self.ui.widget(cx, ids!(nav_home)), actions, cx) {
            self.set_tab(cx, MobileTab::Home);
        }
        if tapped(self.ui.widget(cx, ids!(nav_library)), actions, cx) {
            self.set_tab(cx, MobileTab::Library);
        }
        if tapped(self.ui.widget(cx, ids!(shortcut_stats)), actions, cx) {
            self.set_tab(cx, MobileTab::Stats);
        }
        if tapped(self.ui.widget(cx, ids!(nav_jam)), actions, cx) {
            self.set_tab(cx, MobileTab::Jam);
        }

        if self.local_access && tapped(self.ui.widget(cx, ids!(btn_local)), actions, cx) {
            self.finish_auth(cx, "");
            self.ui.view(cx, ids!(auth_overlay)).set_visible(cx, false);
            LISTS.write().opened_playlist = None;
            self.lib_sub = Some(LibrarySubTab::Offline);
            self.set_tab(cx, MobileTab::Library);
            return;
        }
        if tapped(self.ui.widget(cx, ids!(btn_open_oauth)), actions, cx) {
            if let Some(url) = self.confirm_url.as_deref() { self.open_login(cx, url); }
            return;
        }
        if tapped(self.ui.widget(cx, ids!(btn_login)), actions, cx) {
            if self.auth_flow.is_some() {
                self.finish_auth(cx, "Вход отменён");
            } else {
                self.ui.label(cx, ids!(auth_error)).set_text(cx, "");
                self.ui.label(cx, ids!(login_hint)).set_text(cx, "Открываем Яндекс…");
                self.ui.label(cx, ids!(btn_login.label)).set_text(cx, "Отменить");
                self.auth_flow = Some(crate::login::Login::begin());
            }
            return;
        }

        if tapped(self.ui.widget(cx, ids!(btn_wave_like)), actions, cx) {
            if let (Some(core), Some(track)) = (runtime::get_core(), self.wave_preview.clone()) {
                if core.state.read().account.as_ref().map(|a| a.account.uid) == self.wave_owner {
                    runtime::spawn(async move { core.toggle_like_track(track).await; });
                }
            }
            return;
        }
        // Living Wave Orb interactions
        if tapped(self.ui.widget(cx, ids!(btn_wave_tune)), actions, cx) {
            self.open_studio(cx, false);
        } else if tapped(self.ui.widget(cx, ids!(btn_wave_resume)), actions, cx)
            || contact(self.ui.widget(cx, ids!(wave_pad)), actions) == Contact::Tap


        {
            if let Some(core) = runtime::get_core() {
                let is_wave_active = core.state.read().wave_active;
                if is_wave_active {
                    core.toggle_play_pause();
                    self.sync_ui(cx);
                } else {
                    self.show_toast(cx, "Запускаем Мою волну");
                    runtime::spawn(async move {
                        core.resume_mobile_wave().await;
                    });
                }
            }
        }

        // Home Collection Grouped Card
        if tapped(self.ui.widget(cx, ids!(row_home_likes)), actions, cx) {
            LISTS.write().opened_playlist = None;
            self.lib_sub = Some(LibrarySubTab::Likes);
            self.set_tab(cx, MobileTab::Library);
        }
        if tapped(self.ui.widget(cx, ids!(row_home_dj)), actions, cx) {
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
        if tapped(self.ui.widget(cx, ids!(row_home_smart)), actions, cx) {
            if let Some(core) = runtime::get_core() {
                let tracks = core.state.read().liked_tracks.clone();
                if !tracks.is_empty() {
                    self.show_toast(cx, "Умный микс запущен");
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
        if tapped(self.ui.widget(cx, ids!(clear_search)), actions, cx) {
            self.clear_search(cx);
            return;
        }
        let input = self.ui.text_input(cx, ids!(search_input));
        if input.changed(actions).is_some() {
            cx.stop_timer(self.search_timer);
            if !input.text().trim().is_empty() {
                self.search_timer = cx.start_timeout(0.35);
            }
            self.search_requested = None;
            {
                let mut lists = LISTS.write();
                lists.search_resp = None;
                lists.search_entries = Arc::default();
                lists.search_failed = false;
                lists.search_in_progress = false;
            }
            self.ui.view(cx, ids!(clear_search)).set_visible(cx, !input.text().is_empty());
            self.ui.redraw(cx);
        }
        for (i, id) in [ids!(filter_0), ids!(filter_1), ids!(filter_2), ids!(filter_3)].into_iter().enumerate() {
            if tapped(self.ui.widget(cx, id), actions, cx) {
                self.search_filter = i;
                self.reset_search_scroll(cx);
                self.rebuild_lists();
                self.sync_ui(cx);
            }
        }
        if input.returned(actions).is_some() {
            cx.stop_timer(self.search_timer);
            cx.set_key_focus(Area::Empty);
            cx.hide_text_ime();
            self.submit_search(cx);
        }

        if tapped(self.ui.widget(cx, ids!(remove_empty_folder)), actions, cx) {
            if let (Some(core), Some(id)) = (runtime::get_core(), self.folder.take()) {
                core.mutate_settings(|cfg| cfg.folders.retain(|f| f.id != id || !f.items.is_empty()));
                self.set_tab(cx, MobileTab::Library);
            }
            return;
        }
        if tapped(self.ui.widget(cx, ids!(btn_folder_save)), actions, cx) {
            let input = self.ui.text_input(cx, ids!(folder_name));
            let name = input.text().trim().to_owned();
            if name.is_empty() {
                self.show_toast(cx, "Введите название папки");
            } else if let Some(core) = runtime::get_core() {
                let mut selected = self.folder.clone();
                let moving = self.moving_playlist.take();
                core.mutate_settings(|s| {
                    if moving.is_none() && let Some(f) = s.folders.iter_mut().find(|f| Some(&f.id) == selected.as_ref()) {
                        f.name = name;
                    } else {
                        selected = Some(s.create_folder(&name, moving).id);
                    }
                });
                self.folder = selected;
                self.discard_folder_input(cx);
                self.set_tab(cx, MobileTab::Library);
            }
            return;
        }

        // Library Subtabs & Actions
        for (id,section) in [(ids!(btn_lib_likes),LibrarySubTab::Likes),
            (ids!(btn_lib_playlists),LibrarySubTab::Playlists),
            (ids!(btn_lib_offline),LibrarySubTab::Offline),
            (ids!(btn_lib_history),LibrarySubTab::History)] {
            if tapped(self.ui.widget(cx,id),actions,cx) {
                self.show_library_section(cx,section);
                return;
            }
        }
        if tapped(self.ui.widget(cx, ids!(btn_lib_back)), actions, cx) {
            self.library_back(cx);
        }
        let play = tapped(self.ui.widget(cx, ids!(btn_lib_play)), actions, cx);
        if tapped(self.ui.widget(cx, ids!(btn_lib_mix)), actions, cx) {
            use choices::{ChoiceEntry, ChoiceValue, LibraryMode::*};
            self.open_choices(cx, "Как слушать", "", vec![
                ChoiceEntry::new(ChoiceValue::Library(Random), "В случайном порядке", false),
                ChoiceEntry::new(ChoiceValue::Library(Smart), "Умный микс", false),
                ChoiceEntry::new(ChoiceValue::Library(Dj), "DJ-сет с переходами", false),
            ]);
            return;
        }
        if play { self.play_library(cx, choices::LibraryMode::Play); }

        if self.queue_screen_actions(cx, actions) {
            return;
        }
        if tapped(self.ui.widget(cx, ids!(btn_np_more)), actions, cx) {
            use choices::{ChoiceEntry, ChoiceValue};
            let sleep = runtime::get_core().and_then(|core| {
                let st = core.state.read();
                if st.sleep_after_current { Some("После трека".to_owned()) }
                else { st.sleep_timer_end_ts.map(|end| {
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
                    format!("{} мин", ((end - now).max(0) + 59) / 60)
                }) }
            });
            self.open_choices(cx, "Действия с треком", "", vec![
                ChoiceEntry::new(ChoiceValue::TrackWave, "Волна по треку", false),
                ChoiceEntry::new(ChoiceValue::MixNow, "Свести со следующим", false),
                ChoiceEntry::new(ChoiceValue::SleepMenu, sleep.map(|v| format!("Таймер сна · {v}")).unwrap_or_else(|| "Таймер сна".into()), false),
            ]);
            return;
        }

        // Settings: Account Login/Logout
        if tapped(self.ui.widget(cx, ids!(btn_account_action)), actions, cx) {
            if let Some(core) = runtime::get_core() {
                let logged_in = core.state.read().account.is_some();
                if logged_in {
                    self.open_choices(cx, "Выйти из аккаунта?", "Для повторного входа потребуется Яндекс ID.",
                        vec![choices::ChoiceEntry::new(choices::ChoiceValue::Logout, "Выйти", false)]);
                    return;
                }
                self.ui.view(cx, ids!(auth_overlay)).set_visible(cx, true);
                self.sync_ui(cx);
            }
        }
        if tapped(self.ui.widget(cx, ids!(btn_norm_toggle)), actions, cx) {
            if let Some(core) = runtime::get_core() {
                let next = !core.state.read().settings.normalization;
                core.set_normalization(next);
                self.sync_ui(cx);
            }
        }
        // The cover and mini-player own gestures, never the lyrics list or seek bar.
        let motion = if self.now_playing_open {
            contact(self.ui.widget(cx, ids!(np_cover_stage.press_pad)), actions)
        } else {
            contact(self.ui.widget(cx, ids!(mini_open_hit.press_pad)), actions)
        };
        // Mini-Player & Fullscreen Now Playing Controls
        if !self.now_playing_open && (motion == Contact::Up || tapped(self.ui.widget(cx, ids!(mini_open_hit)), actions, cx)) {
            self.slide_player(cx, true);
            if let Some(ref p) = self.last_cover_path {
                let _ = self
                    .ui
                    .image(cx, ids!(art_current.np_cover))
                    .load_image_file_by_path_async(cx, p);
            }
            self.sync_ui(cx);
            return;
        }
        let open_queue = tapped(self.ui.widget(cx, ids!(btn_np_queue)), actions, cx);

        let pull_down = contact(self.ui.widget(cx, ids!(handle_pad)), actions) == Contact::Down;
        if (self.now_playing_open && (motion == Contact::Down || pull_down)) || open_queue || tapped(self.ui.widget(cx, ids!(btn_np_close)), actions, cx) {
            if open_queue {
                self.set_tab(cx, MobileTab::Queue);
            }
            self.slide_player(cx, false);
            return;
        }
        if (motion == Contact::Tap && self.now_playing_open && !self.lyrics_open)
            || tapped(self.ui.widget(cx, ids!(btn_np_lyrics)), actions, cx) {
            self.lyrics_open = !self.lyrics_open;
            if self.lyrics_open { self.follow_now(cx); }
            self.ui
                .view(cx, ids!(np_cover_stage))
                .set_visible(cx, !self.lyrics_open);
            self.ui
                .view(cx, ids!(np_lyrics_stage))
                .set_visible(cx, self.lyrics_open);
            self.sync_ui(cx);
        }
        if tapped(self.ui.widget(cx, ids!(btn_mini_play)), actions, cx)
            || tapped(self.ui.widget(cx, ids!(btn_np_play)), actions, cx)
        {
            if let Some(core) = runtime::get_core() {
                core.toggle_play_pause();
                self.sync_ui(cx);
            }
        }
        if tapped(self.ui.widget(cx, ids!(btn_mini_next)), actions, cx)
            || tapped(self.ui.widget(cx, ids!(btn_np_next)), actions, cx)
        {
            if let Some(core) = runtime::get_core() {
                runtime::spawn(async move {
                    core.next_track().await;
                });
            }
        }
        if tapped(self.ui.widget(cx, ids!(btn_np_prev)), actions, cx) {
            if let Some(core) = runtime::get_core() {
                runtime::spawn(async move {
                    core.prev_track().await;
                });
            }
        }
        if tapped(self.ui.widget(cx, ids!(btn_np_like)), actions, cx)
            || tapped(self.ui.widget(cx, ids!(btn_mini_like)), actions, cx)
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
        if tapped(self.ui.widget(cx, ids!(btn_np_shuffle)), actions, cx) {
            if let Some(core) = runtime::get_core() {
                self.show_toast(cx, "Перемешивание переключено");
                runtime::spawn(async move {
                    core.cycle_shuffle_mode(None).await;
                });
            }
        }
        if tapped(self.ui.widget(cx, ids!(btn_np_repeat)), actions, cx) {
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
        if tapped(self.ui.widget(cx, ids!(btn_np_offline)), actions, cx) {
            if let Some(core) = runtime::get_core() {
                let tr = core.state.read().current_track.clone();
                if let Some(t) = tr {
                    if core.state.read().offline_tracks.iter().any(|(item, _)| item.id == t.id) {
                        self.show_toast(cx, "Трек уже доступен офлайн");
                        return;
                    }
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
            if runtime::get_core().is_some_and(|core| core.state.read().jam.role == JamRole::Guest) {
                LISTS.write().seek_dragging = false;
                return;
            }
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
        self.handle_flat_list_actions(cx, actions, ids!(search_list), &search_entries);

        let library_entries = LISTS.read().library_entries.clone();
        self.handle_flat_list_actions(cx, actions, ids!(library_list), &library_entries);

        let (queue_entries, visible) = {
            let state = LISTS.read();
            (state.queue_entries.clone(), queue_screen::visible_queue_range(
                state.queue_entries.len(), state.queue_index, state.queue_has_current,
                state.queue_show_played,
            ))
        };
        self.handle_flat_list_actions(cx, actions, ids!(queue_list), &queue_entries[visible]);
    }
}

impl AppMain for App {
    fn script_mod(vm: &mut ScriptVm) -> ScriptValue {
        crate::makepad_widgets::script_mod(vm);
        self::script_mod(vm)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event) {
        if self.metrics.enabled && matches!(event, Event::Draw(_)) {
            let y = self.ui.view(cx,ids!(page_home)).scroll_extent().map(|s| s.pos.y).unwrap_or_default();
            self.metrics.draw(y);
        }
        if let Event::NextFrame(ne) = event {
            self.sheet_frame(cx, ne);
            self.lyrics_frame(cx, ne);
            self.carousel_frame(cx, ne);
            if let Some(slide) = &mut self.slide {
                if ne.set.contains(&slide.frame) {
                    let t = slide.progress(self.now_playing_open);
                    if t == if self.now_playing_open { 1.0 } else { 0.0 } {
                        self.finish_slide(cx);
                    } else {
                        slide.frame = cx.new_next_frame();
                        let offset = slide_offset(t, slide.height);
                        self.move_player(cx, offset);
                    }
                }
            }
        }
        if let Event::BackPressed { handled } = event {
            if !handled.get() && self.go_back(cx) { handled.set(true); return; }
        }
        if matches!(event, Event::Resume | Event::Foreground) { winter::foreground(true); self.suspended = false; self.playback_stamp = None; self.ui.redraw(cx); }
        if matches!(event, Event::Background | Event::Pause) {
            self.clear_carousel(cx);
            winter::foreground(false);
            self.suspended = true;
            if self.slide.is_some() || self.pull_height.is_some() { self.finish_slide(cx); }
            if let Some(core) = runtime::get_core() {
                core.save_session_now();
            }
        }
        if self.search_timer.is_event(event).is_some() && self.tab == Some(MobileTab::Search) {
            self.submit_search(cx);
        }
        if self.tick_timer.is_event(event).is_some() {
            self.check_carousel(cx);
            self.poll_login(cx);
            self.update_storage(cx);
            if self.metrics.enabled {
                if let Some(summary) = self.metrics.report() {
                    tracing::info!("{summary}");
                    self.show_toast(cx, &summary);
                }
            }
            self.poll_lyrics(cx);
            if self.toast_ticks > 0 {
                self.toast_ticks -= 1;
                if self.toast_ticks == 0 {
                                self.ui.view(cx, ids!(toast_bar)).set_visible(cx, false);
                }
            }
            self.process_notifications(cx);
            if !self.suspended {
                if self.local_date.is_some_and(|date| date != chrono::Local::now().date_naive()) {
                    self.playback_stamp = None;
                }
                self.tick_playback(cx);
            }
        }
        WAVE_VISIBLE.store(!self.suspended && !self.now_playing_open && self.tab == Some(MobileTab::Home)
            && !self.ui.view(cx, ids!(auth_overlay)).visible(), std::sync::atomic::Ordering::Relaxed);
        let modal = if self.choice_open {
            Some(ids!(choice_sheet))
        } else if self.pending_track.is_some() {
            Some(ids!(track_actions))
        } else {
            None
        };
        if let Some(modal) = modal {
            if let Event::KeyDown(key) = event {
                if key.key_code == KeyCode::Escape {
                    self.go_back(cx);
                    return;
                }
            }
            if self.choice_open && matches!(event, Event::Draw(_)) {
                self.resize_choices(cx);
            }
            if matches!(event, Event::TouchUpdate(_) | Event::MouseDown(_) | Event::MouseMove(_)
                | Event::MouseUp(_) | Event::Scroll(_) | Event::KeyDown(_) | Event::KeyUp(_)
                | Event::TextInput(_) | Event::TextRangeReplace(_) | Event::A11yAction(_))
            {
                // A gesture begun on a modal must not scroll or activate the obscured screen.
                self.ui.widget(cx, modal).handle_event(cx, event, &mut Scope::empty());
                return;
            }
        }
        self.match_event(cx, event);
        self.ui.handle_event(cx, event, &mut Scope::empty());
    }
}
