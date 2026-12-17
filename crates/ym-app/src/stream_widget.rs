//! Browser source for OBS. Only the local machine can reach it.
//! The fixed URL survives restarts and the outer document stays transparent.
use http_body_util::Full;
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Bytes, Incoming},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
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
use ym_core::{PlayerCore, PlayerUiState};

const HOST: &str = "127.0.0.1:17834";
const ROUTE: &str = "/now-playing";
pub fn url() -> String {
    format!("http://{HOST}{ROUTE}")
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
                            let _ = tokio::time::timeout(Duration::from_secs(135), connection).await;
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
        .header("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; frame-src 'self'; frame-ancestors 'self'")
        .body(Full::new(data.into())).unwrap()
}

async fn serve(req: Request<Incoming>, core: Arc<PlayerCore>) -> Result<Reply, Infallible> {
    let html = "text/html; charset=utf-8";
    let missing = || reply(StatusCode::NOT_FOUND, "text/plain", "");
    if req.method() != Method::GET
        || req.headers().get("host").and_then(|h| h.to_str().ok()) != Some(HOST)
        || req
            .headers()
            .get("sec-fetch-site")
            .is_some_and(|site| site == "cross-site")
        || !core.state.read().settings.stream_widget_enabled
    {
        return Ok(missing());
    }
    Ok(match req.uri().path() {
        ROUTE => reply(
            StatusCode::OK,
            html,
            r#"<!doctype html><meta charset="utf-8">
<style>
body{margin:0;background:transparent;overflow:hidden}
main{position:relative;width:min(100vw,300vh);aspect-ratio:3/1}
iframe{position:absolute;inset:0;width:100%;height:100%;border:0}
.art{inset:15% auto auto 5%;width:23.333333%;height:70%;border-radius:16%;overflow:hidden}
</style>
<main><iframe title="Noctune" src="/card"></iframe><iframe class="art" title="Обложка" src="/art"></iframe></main>"#,
        ),
        "/card" => reply(StatusCode::OK, html, card(&core)),
        "/art" => {
            let previous = req.uri().query().and_then(|v| v.parse::<u64>().ok());
            reply(StatusCode::OK, html, artwork(&core, previous).await)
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
                "private, max-age=3600, immutable".parse().unwrap(),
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

// Keep the previous image visible while the browser waits for the next one.
// Neither the playback clock nor a pause invalidates this frame. Renew the
// request before browser timeouts, reusing the privately cached image URL.
async fn artwork(core: &PlayerCore, previous: Option<u64>) -> String {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    loop {
        {
            let state = core.state.read();
            if !state.settings.stream_widget_enabled {
                return String::new();
            }
            let art = Artwork::from_state(&state);
            let version = art.version();
            if previous != Some(version) || tokio::time::Instant::now() >= deadline {
                let content = match art {
                    Artwork::Hidden => String::new(),
                    Artwork::Placeholder => "<div>♫</div>".to_owned(),
                    Artwork::Image(_) => format!(r#"<img alt="" src="/cover?{version}">"#),
                };
                return format!(
                    r#"<!doctype html><meta charset="utf-8">
<meta http-equiv="refresh" content="1;url=/art?{version}">
<style>body{{margin:0;overflow:hidden;background:transparent}}
img,div{{display:block;width:100vw;height:100vh;object-fit:cover;background:#373641;
font:45vw/100vh 'Segoe UI',sans-serif;text-align:center;color:#ffcf32}}</style>{content}"#
                );
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn time(seconds: f64) -> String {
    let whole = seconds.max(0.) as u64;
    format!("{}:{:02}", whole / 60, whole % 60)
}

fn card(core: &PlayerCore) -> String {
    // Native document refresh keeps the browser source script-free.
    let header = r#"<!doctype html><meta charset="utf-8"><meta http-equiv="refresh" content="1">"#;
    let state = core.state.read();
    let Some(track) = &state.current_track else {
        return header.to_owned();
    };
    let title = escape(&track.title);
    let artist = escape(
        &track
            .artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", "),
    );
    let duration = track.duration_secs().max(0.);
    let position = state.position_secs.clamp(0., duration);
    let speed = if state.is_playing && !state.is_buffering {
        f64::from(state.playback_speed)
    } else {
        0.
    };
    let status = if state.is_buffering {
        "ЗАГРУЗКА"
    } else if state.is_playing {
        "ИГРАЕТ"
    } else {
        "ПАУЗА"
    };
    let show_cover = state.settings.stream_widget_show_cover;
    let show_progress = state.settings.stream_widget_show_progress && duration > 0.;
    drop(state);
    let left = if show_cover { "32%" } else { "5%" };
    let progress = if show_progress {
        format!(
            "<footer><div><i style='width:{:.4}%;--next:{:.4}%'></i></div>{} / {}</footer>",
            position * 100. / duration,
            ((position + speed) * 100. / duration).min(100.),
            time(position),
            time(duration)
        )
    } else {
        String::new()
    };
    format!(
        r#"{header}
<style>
*{{box-sizing:border-box}}
body{{margin:0;background:transparent;overflow:hidden;font:4vw 'Segoe UI',sans-serif;color:white}}
main{{display:flex;align-items:center;height:100vh;padding:0 5% 0 {left};background:linear-gradient(112deg,#24232bfa,#100f15fa);border:1px solid #ffffff24;border-radius:5.5vw}}
section{{flex:1;min-width:0}}header,footer{{display:flex;align-items:center;gap:2vw;font-size:3.1vw;color:#c0bfc9}}
header{{color:#ffcf32;font-weight:700;letter-spacing:.28vw}}
header::before{{content:"";width:1.55vw;height:1.55vw;border-radius:50%;background:currentColor}}
b,span{{display:block;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}
b{{font-size:5.3vw;line-height:1.35}}span{{color:#d4d3db}}
footer{{margin-top:1vw;font-variant-numeric:tabular-nums}}div{{flex:1;background:#ffffff25}}
div,i{{height:.85vw;border-radius:1vw}}i{{display:block;background:#ffcf32;animation:tick 1s linear forwards}}
@keyframes tick{{to{{width:var(--next)}}}}
</style><main><section><header>{status}</header><b>{title}</b><span>{artist}</span>{progress}</section></main>"#
    )
}
