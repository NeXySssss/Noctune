//! Browser source for OBS. Only the local machine can reach it.
//! The fixed URL survives restarts and updates in place without reloading the DOM.
use http_body_util::Full;
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Bytes, Incoming},
    header::HeaderValue,
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::Serialize;
use std::{
    convert::Infallible,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    net::TcpListener,
    path::Path,
    sync::Arc,
    time::Duration,
};
use tokio::{
    runtime::Runtime,
    task::{JoinHandle, JoinSet},
};
use noctune_core::{PlayerCore, PlayerUiState};

const HOST: &str = "127.0.0.1:17834";
const ORIGIN: &str = "http://127.0.0.1:17834";
const ROUTE: &str = "/now-playing";
const CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; script-src 'self'; connect-src 'self'; img-src 'self'; frame-ancestors 'none'";

pub fn url() -> String {
    format!("{ORIGIN}{ROUTE}")
}

pub struct StreamWidget(JoinHandle<()>);

impl Drop for StreamWidget {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl StreamWidget {
    pub fn start(rt: &Runtime, core: Arc<PlayerCore>) -> io::Result<Self> {
        let socket = TcpListener::bind(HOST)?;
        socket.set_nonblocking(true)?;
        let _guard = rt.enter();
        let listener = tokio::net::TcpListener::from_std(socket)?;
        Ok(Self(rt.spawn(async move {
            let mut clients = JoinSet::new();
            loop {
                tokio::select! {
                    Some(_) = clients.join_next(), if !clients.is_empty() => {}
                    result = listener.accept(), if clients.len() < 24 => {
                        let Ok((socket, _)) = result else {
                            tokio::time::sleep(Duration::from_millis(250)).await;
                            continue;
                        };
                        let core = core.clone();
                        clients.spawn(async move {
                            let service = service_fn(move |request| serve(request, core.clone()));
                            let connection = http1::Builder::new()
                                .keep_alive(false)
                                .timer(TokioTimer::new())
                                .header_read_timeout(Duration::from_secs(5))
                                .max_buf_size(16384)
                                .serve_connection(TokioIo::new(socket), service);
                            let _ = tokio::time::timeout(Duration::from_secs(15), connection).await;
                        });
                    }
                }
            }
        })))
    }
}

type Reply = Response<Full<Bytes>>;

fn reply(status: StatusCode, mime: &'static str, data: impl Into<Bytes>) -> Reply {
    Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("Cache-Control", "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .header("Content-Security-Policy", CSP)
        .body(Full::new(data.into()))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
}

fn is_allowed_request(
    method: &Method,
    host: Option<&str>,
    sec_fetch_site: Option<&str>,
    origin: Option<&str>,
) -> bool {
    method == Method::GET
        && host == Some(HOST)
        && sec_fetch_site != Some("cross-site")
        && origin.is_none_or(|value| value == ORIGIN)
}

async fn serve(req: Request<Incoming>, core: Arc<PlayerCore>) -> Result<Reply, Infallible> {
    let missing = || reply(StatusCode::NOT_FOUND, "text/plain", "");
    let host = req.headers().get("host").and_then(|h| h.to_str().ok());
    let sec_fetch_site = req
        .headers()
        .get("sec-fetch-site")
        .and_then(|h| h.to_str().ok());
    let origin = req.headers().get("origin").and_then(|h| h.to_str().ok());
    if !is_allowed_request(req.method(), host, sec_fetch_site, origin)
        || !core.state.read().settings.stream_widget_enabled
    {
        return Ok(missing());
    }
    Ok(match req.uri().path() {
        ROUTE => reply(StatusCode::OK, "text/html; charset=utf-8", INDEX_HTML),
        "/widget.js" => reply(StatusCode::OK, "text/javascript; charset=utf-8", WIDGET_JS),
        "/state" => {
            // Read the wait-free audio clock before locking UI state.
            let audio_pos = core.live_position_secs();
            let snapshot = {
                let state = core.state.read();
                WidgetState::from_state(&state, audio_pos)
            };
            let body = serde_json::to_vec(&snapshot).unwrap_or_else(|_| b"{\"active\":false}".to_vec());
            reply(StatusCode::OK, "application/json; charset=utf-8", body)
        }
        "/cover" => {
            let path = {
                let state = core.state.read();
                let Artwork::Image(path) = Artwork::from_state(&state) else {
                    return Ok(missing());
                };
                if req.uri().query() != Some(&Artwork::Image(path).version().to_string()) {
                    return Ok(missing());
                }
                path.to_owned()
            };
            let Ok(bytes) = tokio::fs::read(path).await else {
                return Ok(missing());
            };
            let mime = match image::guess_format(&bytes) {
                Ok(image::ImageFormat::Jpeg) => "image/jpeg",
                Ok(image::ImageFormat::Png) => "image/png",
                Ok(image::ImageFormat::WebP) => "image/webp",
                _ => return Ok(missing()),
            };
            let mut response = reply(StatusCode::OK, mime, bytes);
            response.headers_mut().insert(
                "cache-control",
                HeaderValue::from_static("private, max-age=3600, immutable"),
            );
            response
        }
        _ => missing(),
    })
}

#[derive(Hash, Clone, Copy)]
enum Artwork<'a> {
    Hidden,
    Placeholder,
    Image(&'a Path),
}

impl<'a> Artwork<'a> {
    fn from_state(state: &'a PlayerUiState) -> Self {
        if !state.settings.stream_widget_show_cover || state.current_track.is_none() {
            Self::Hidden
        } else {
            state
                .current_cover_path
                .as_deref()
                .map_or(Self::Placeholder, Self::Image)
        }
    }

    fn version(self) -> u64 {
        let mut hash = DefaultHasher::new();
        self.hash(&mut hash);
        hash.finish()
    }
}

#[derive(Debug, Serialize, PartialEq)]
struct WidgetState {
    active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    track_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<&'static str>,
    is_playing: bool,
    is_buffering: bool,
    position_secs: f64,
    duration_secs: f64,
    playback_speed: f32,
    show_cover: bool,
    show_progress: bool,
    cover_mode: &'static str,
    // Serialized as string so 64-bit hashes stay exact in JavaScript.
    #[serde(skip_serializing_if = "Option::is_none")]
    cover_version: Option<String>,
}

impl WidgetState {
    fn inactive() -> Self {
        Self {
            active: false,
            track_id: None,
            title: None,
            artist: None,
            status: None,
            is_playing: false,
            is_buffering: false,
            position_secs: 0.0,
            duration_secs: 0.0,
            playback_speed: 1.0,
            show_cover: false,
            show_progress: false,
            cover_mode: "hidden",
            cover_version: None,
        }
    }

    fn from_state(state: &PlayerUiState, audio_pos: f64) -> Self {
        let Some(track) = &state.current_track else {
            return Self::inactive();
        };
        let duration_secs = track.duration_secs().max(0.0);
        let raw_pos = if state.is_playing && !state.is_buffering {
            if audio_pos > 0.0 || state.position_secs < 0.5 {
                audio_pos
            } else {
                state.position_secs
            }
        } else {
            state.position_secs
        };
        let position_secs = if duration_secs > 0.0 {
            raw_pos.clamp(0.0, duration_secs)
        } else {
            raw_pos.max(0.0)
        };
        let status = if state.is_buffering {
            "ЗАГРУЗКА"
        } else if state.is_playing {
            "ИГРАЕТ"
        } else {
            "ПАУЗА"
        };
        let artist = track
            .artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let artwork = Artwork::from_state(state);
        let (cover_mode, cover_version) = match artwork {
            Artwork::Hidden => ("hidden", None),
            Artwork::Placeholder => ("placeholder", None),
            Artwork::Image(_) => ("image", Some(artwork.version().to_string())),
        };
        let playback_speed = if state.playback_speed.is_finite() && state.playback_speed > 0.0 {
            state.playback_speed
        } else {
            1.0
        };
        Self {
            active: true,
            track_id: Some(track.id.clone()),
            title: Some(track.title.clone()),
            artist: Some(artist),
            status: Some(status),
            is_playing: state.is_playing,
            is_buffering: state.is_buffering,
            position_secs,
            duration_secs,
            playback_speed,
            show_cover: state.settings.stream_widget_show_cover,
            show_progress: state.settings.stream_widget_show_progress && duration_secs > 0.0,
            cover_mode,
            cover_version,
        }
    }
}

const INDEX_HTML: &str = r#"<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8">
<title>Noctune</title>
<style>
:root{--u:calc(min(100vw,300vh)/100)}
*{box-sizing:border-box}
html,body{margin:0;width:100%;height:100%;background:transparent;overflow:hidden}
body{font:calc(4 * var(--u))/1.2 'Segoe UI',system-ui,-apple-system,sans-serif;color:#fff}
main{
  position:relative;
  display:flex;
  align-items:center;
  gap:calc(4.2 * var(--u));
  width:calc(100 * var(--u));
  height:calc(33.333333 * var(--u));
  padding:0 calc(5 * var(--u));
  background:linear-gradient(112deg,#24232bfa,#100f15fa);
  border:1px solid #ffffff24;
  border-radius:calc(5.5 * var(--u));
  opacity:0;
  visibility:hidden;
  transition:opacity .18s ease,visibility .18s ease;
}
main.visible{opacity:1;visibility:visible}
.art{
  position:relative;
  flex:0 0 auto;
  width:calc(23.333333 * var(--u));
  height:calc(23.333333 * var(--u));
  border-radius:calc(3.7 * var(--u));
  overflow:hidden;
  background:#373641;
  display:flex;
  align-items:center;
  justify-content:center;
}
main.no-cover .art{display:none}
.art .ph{
  font-size:calc(10.5 * var(--u));
  line-height:1;
  color:#ffcf32;
  user-select:none;
}
.art img{
  position:absolute;
  inset:0;
  width:100%;
  height:100%;
  object-fit:cover;
  opacity:0;
  transition:opacity .16s ease;
}
.art.has-img img{opacity:1}
.art.has-img .ph{opacity:0}
section{flex:1;min-width:0}
header,footer{
  display:flex;
  align-items:center;
  gap:calc(2 * var(--u));
  font-size:calc(3.1 * var(--u));
  color:#c0bfc9;
}
header{
  color:#ffcf32;
  font-weight:700;
  letter-spacing:calc(.28 * var(--u));
}
header::before{
  content:"";
  flex:0 0 auto;
  width:calc(1.55 * var(--u));
  height:calc(1.55 * var(--u));
  border-radius:50%;
  background:currentColor;
}
b,span.artist{
  display:block;
  white-space:nowrap;
  overflow:hidden;
  text-overflow:ellipsis;
}
b{font-size:calc(5.3 * var(--u));line-height:1.32;margin-top:calc(.3 * var(--u))}
span.artist{color:#d4d3db;line-height:1.28}
footer{margin-top:calc(1.2 * var(--u));font-variant-numeric:tabular-nums}
main.no-progress footer{display:none}
.track{
  flex:1;
  height:calc(.85 * var(--u));
  border-radius:calc(1 * var(--u));
  background:#ffffff25;
  overflow:hidden;
}
.fill{
  display:block;
  width:100%;
  height:100%;
  border-radius:calc(1 * var(--u));
  background:#ffcf32;
  transform:scaleX(0);
  transform-origin:left center;
  will-change:transform;
}
.time{flex:0 0 auto;white-space:nowrap}
</style>
<script src="/widget.js" defer></script>
</head>
<body>
<main id="card">
  <div class="art" id="art">
    <span class="ph">♫</span>
    <img id="cover" alt="">
  </div>
  <section>
    <header id="status"></header>
    <b id="title"></b>
    <span class="artist" id="artist"></span>
    <footer>
      <div class="track"><i class="fill" id="fill"></i></div>
      <span class="time" id="time"></span>
    </footer>
  </section>
</main>
</body>
</html>
"#;

const WIDGET_JS: &str = r#"(() => {
  const cardEl = document.getElementById("card");
  const artEl = document.getElementById("art");
  const coverEl = document.getElementById("cover");
  const statusEl = document.getElementById("status");
  const titleEl = document.getElementById("title");
  const artistEl = document.getElementById("artist");
  const fillEl = document.getElementById("fill");
  const timeEl = document.getElementById("time");

  let active = false;
  let trackId = null;
  let isPlaying = false;
  let isBuffering = false;
  let showProgress = false;
  let basePos = 0;
  let syncedAt = 0;
  let duration = 0;
  let speed = 1;
  let lastTimeText = "";
  let appliedCover = null;
  let coverReqSeq = 0;
  let rafId = 0;

  function fmtTime(sec) {
    const whole = Math.max(0, Math.floor(sec));
    const m = Math.floor(whole / 60);
    const s = whole % 60;
    return m + ":" + (s < 10 ? "0" : "") + s;
  }

  function currentPos(now) {
    let p = basePos;
    if (isPlaying && !isBuffering) {
      p += ((now - syncedAt) / 1000) * speed;
    }
    if (duration > 0) return Math.min(Math.max(p, 0), duration);
    return Math.max(p, 0);
  }

  function setText(el, value) {
    const next = value || "";
    if (el.textContent !== next) el.textContent = next;
  }

  function paintProgress(now) {
    if (!showProgress || duration <= 0) return;
    const pos = currentPos(now);
    const ratio = Math.min(Math.max(pos / duration, 0), 1);
    fillEl.style.transform = "scaleX(" + ratio.toFixed(5) + ")";
    const txt = fmtTime(pos) + " / " + fmtTime(duration);
    if (txt !== lastTimeText) {
      lastTimeText = txt;
      timeEl.textContent = txt;
    }
  }

  function frame(now) {
    rafId = 0;
    if (!active || !isPlaying || isBuffering || !showProgress || duration <= 0) return;
    paintProgress(now);
    rafId = requestAnimationFrame(frame);
  }

  function syncRaf() {
    const running = active && isPlaying && !isBuffering && showProgress && duration > 0;
    if (running && rafId === 0) {
      rafId = requestAnimationFrame(frame);
    } else if (!running && rafId !== 0) {
      cancelAnimationFrame(rafId);
      rafId = 0;
    }
  }

  function applyCover(mode, version) {
    if (mode === "hidden") {
      cardEl.classList.add("no-cover");
      return;
    }
    cardEl.classList.remove("no-cover");
    if (mode !== "image" || !version) {
      coverReqSeq++;
      appliedCover = null;
      artEl.classList.remove("has-img");
      coverEl.removeAttribute("src");
      return;
    }
    if (appliedCover === version) return;
    const seq = ++coverReqSeq;
    const src = "/cover?" + encodeURIComponent(version);
    const preload = new Image();
    preload.onload = () => {
      if (seq !== coverReqSeq) return;
      appliedCover = version;
      coverEl.src = src;
      artEl.classList.add("has-img");
    };
    preload.onerror = () => {
      if (seq !== coverReqSeq) return;
      appliedCover = null;
      artEl.classList.remove("has-img");
    };
    preload.src = src;
  }

  function applyState(s) {
    if (!s || !s.active) {
      active = false;
      isPlaying = false;
      isBuffering = false;
      cardEl.classList.remove("visible");
      syncRaf();
      return;
    }
    const now = performance.now();
    const prevPos = currentPos(now);
    const sameTrack = active && trackId === s.track_id;
    const wasRunning = sameTrack && isPlaying && !isBuffering;

    active = true;
    trackId = s.track_id;
    isPlaying = Boolean(s.is_playing);
    isBuffering = Boolean(s.is_buffering);
    showProgress = Boolean(s.show_progress);
    duration = Math.max(0, Number(s.duration_secs) || 0);
    speed = Number(s.playback_speed) > 0 ? Number(s.playback_speed) : 1;

    const serverPos = Math.max(0, Number(s.position_secs) || 0);
    if (wasRunning && isPlaying && !isBuffering) {
      const drift = serverPos - prevPos;
      if (Math.abs(drift) > 0.45) {
        basePos = serverPos;
      } else if (Math.abs(drift) > 0.08) {
        basePos = prevPos + drift * 0.25;
      } else {
        basePos = prevPos;
      }
    } else {
      basePos = serverPos;
    }
    syncedAt = now;

    setText(statusEl, s.status);
    setText(titleEl, s.title);
    setText(artistEl, s.artist);
    cardEl.classList.toggle("no-progress", !showProgress);
    applyCover(s.cover_mode, s.cover_version);
    paintProgress(now);
    cardEl.classList.add("visible");
    syncRaf();
  }

  async function poll() {
    let delay = 400;
    const ctrl = typeof AbortController === "function" ? new AbortController() : null;
    const timer = ctrl ? setTimeout(() => ctrl.abort(), 3000) : 0;
    try {
      const res = await fetch("/state", {
        cache: "no-store",
        signal: ctrl ? ctrl.signal : undefined,
      });
      if (!res.ok) {
        applyState(null);
        delay = 1000;
      } else {
        const data = await res.json();
        applyState(data);
        delay = data && data.active && data.is_playing ? 350 : 600;
      }
    } catch (_) {
      applyState(null);
      delay = 1000;
    } finally {
      if (timer) clearTimeout(timer);
      setTimeout(poll, delay);
    }
  }

  poll();
})();
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use noctune_api::{Artist, Track};

    fn sample_track() -> Track {
        Track {
            id: "42".into(),
            title: "Midnight City".into(),
            artists: vec![
                Artist {
                    id: "1".into(),
                    name: "M83".into(),
                    ..Artist::default()
                },
                Artist {
                    id: "2".into(),
                    name: "Guest".into(),
                    ..Artist::default()
                },
            ],
            duration_ms: 240_000,
            ..Track::default()
        }
    }

    #[test]
    fn request_guard_blocks_cross_origin_and_non_get() {
        assert!(is_allowed_request(&Method::GET, Some(HOST), Some("same-origin"), Some(ORIGIN)));
        assert!(is_allowed_request(&Method::GET, Some(HOST), None, None));
        assert!(!is_allowed_request(&Method::POST, Some(HOST), None, None));
        assert!(!is_allowed_request(&Method::GET, Some("evil.local:17834"), None, None));
        assert!(!is_allowed_request(&Method::GET, Some(HOST), Some("cross-site"), None));
        assert!(!is_allowed_request(&Method::GET, Some(HOST), None, Some("https://evil.example")));
    }

    #[test]
    fn widget_state_uses_live_audio_clock_and_exact_string_cover_version() {
        let mut ui = PlayerUiState::default();
        assert!(!WidgetState::from_state(&ui, 12.0).active);

        ui.current_track = Some(sample_track());
        ui.is_playing = true;
        ui.position_secs = 10.0;
        ui.current_cover_path = Some(PathBuf::from("/tmp/cover.jpg"));

        let playing = WidgetState::from_state(&ui, 15.75);
        assert!(playing.active);
        assert_eq!(playing.status, Some("ИГРАЕТ"));
        assert_eq!(playing.artist.as_deref(), Some("M83, Guest"));
        assert!((playing.position_secs - 15.75).abs() < 1e-6);
        assert_eq!(playing.cover_mode, "image");
        let expected_ver = Artwork::Image(Path::new("/tmp/cover.jpg")).version().to_string();
        assert_eq!(playing.cover_version.as_deref(), Some(expected_ver.as_str()));
        assert!(playing.show_progress);

        ui.is_playing = false;
        ui.settings.stream_widget_show_cover = false;
        ui.settings.stream_widget_show_progress = false;
        let paused = WidgetState::from_state(&ui, 99.0);
        assert_eq!(paused.status, Some("ПАУЗА"));
        assert!((paused.position_secs - 10.0).abs() < 1e-6);
        assert_eq!(paused.cover_mode, "hidden");
        assert!(paused.cover_version.is_none());
        assert!(!paused.show_progress);
    }

    #[test]
    fn html_shell_never_reloads_document_via_meta_refresh() {
        assert!(!INDEX_HTML.contains("http-equiv=\"refresh\""));
        assert!(!INDEX_HTML.contains("<iframe"));
        assert!(INDEX_HTML.contains("src=\"/widget.js\""));
        assert!(!CSP.contains("script-src 'unsafe-inline'"));
    }
}
