use crate::{MediaEvent, MediaEventReceiver, MediaEventSender, MediaStateSnapshot};
use anyhow::Result;
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc;
use ksni::TrayMethods;
use noctune_cache::RepeatMode;
use zbus::object_server::SignalEmitter;
use zbus::{ObjectPath, OwnedObjectPath, OwnedVariant, Variant};

const NO_TRACK_PATH: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";

struct SharedMedia {
    state: RwLock<MediaStateSnapshot>,
    tx: MediaEventSender,
}

struct MediaPlayer2Root {
    shared: Arc<SharedMedia>,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl MediaPlayer2Root {
    async fn raise(&self) {
        let _ = self.shared.tx.send(MediaEvent::Raise);
    }

    async fn quit(&self) {
        let _ = self.shared.tx.send(MediaEvent::Quit);
    }

    #[zbus(property)]
    async fn can_quit(&self) -> bool {
        true
    }

    #[zbus(property)]
    async fn can_raise(&self) -> bool {
        true
    }

    #[zbus(property)]
    async fn can_set_fullscreen(&self) -> bool {
        false
    }

    #[zbus(property)]
    async fn fullscreen(&self) -> bool {
        false
    }

    #[zbus(property)]
    async fn set_fullscreen(&self, _val: bool) {}

    #[zbus(property)]
    async fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    async fn identity(&self) -> &'static str {
        "Noctune"
    }

    #[zbus(property)]
    async fn desktop_entry(&self) -> &'static str {
        "noctune"
    }

    #[zbus(property)]
    async fn supported_uri_schemes(&self) -> Vec<&'static str> {
        vec!["https", "noctune"]
    }

    #[zbus(property)]
    async fn supported_mime_types(&self) -> Vec<&'static str> {
        vec![
            "audio/flac",
            "audio/mpeg",
            "audio/aac",
            "audio/mp4",
            "audio/webm",
            "audio/ogg",
        ]
    }
}

struct MediaPlayer2Player {
    shared: Arc<SharedMedia>,
}

fn track_object_path(track_id: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let (obj_prefix, raw_id) = if let Some(yt_id) = track_id.strip_prefix("yt:") {
        ("/com/noctune/youtube/track", yt_id)
    } else {
        ("/ru/yandex/music/track", track_id)
    };
    if raw_id.is_empty() {
        return NO_TRACK_PATH.to_string();
    }
    let mut encoded = String::with_capacity(raw_id.len());
    for b in raw_id.bytes() {
        if b.is_ascii_alphanumeric() {
            encoded.push(b as char);
        } else {
            // Percent-style `_xx` escaping keeps object paths valid (`[A-Za-z0-9_]`) and injective.
            encoded.push('_');
            encoded.push(HEX[(b >> 4) as usize] as char);
            encoded.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    format!("{obj_prefix}/{encoded}")
}

fn normalized_rate(speed: f64) -> f64 {
    if speed.is_finite() && speed >= 0.25 {
        speed
    } else {
        1.0
    }
}

fn build_metadata_map(st: &MediaStateSnapshot) -> HashMap<String, OwnedVariant> {
    let mut map: HashMap<String, OwnedVariant> = HashMap::new();
    let obj_path = track_object_path(&st.track_id);
    if let Ok(p) = ObjectPath::try_from(obj_path) {
        let owned_p: OwnedObjectPath = p.into();
        if let Ok(v) = OwnedVariant::try_from(Variant::from(owned_p)) {
            map.insert("mpris:trackid".into(), v);
        }
    }
    if st.duration_us > 0 {
        map.insert("mpris:length".into(), OwnedVariant::from(st.duration_us));
    }
    if !st.art_url.is_empty()
        && let Ok(v) = OwnedVariant::try_from(Variant::from(st.art_url.clone())) {
            map.insert("mpris:artUrl".into(), v);
        }
    if !st.title.is_empty()
        && let Ok(v) = OwnedVariant::try_from(Variant::from(st.title.clone())) {
            map.insert("xesam:title".into(), v);
        }
    if !st.artists.is_empty()
        && let Ok(v) = OwnedVariant::try_from(Variant::from(st.artists.clone())) {
            map.insert("xesam:artist".into(), v);
        }
    if !st.album.is_empty()
        && let Ok(v) = OwnedVariant::try_from(Variant::from(st.album.clone())) {
            map.insert("xesam:album".into(), v);
        }
    let resolved_url = if !st.track_url.is_empty() {
        Some(st.track_url.clone())
    } else {
        st.track_id
            .strip_prefix("yt:")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|vid| format!("https://music.youtube.com/watch?v={vid}"))
    };
    if let Some(url) = resolved_url
        && let Ok(v) = OwnedVariant::try_from(Variant::from(url))
    {
        map.insert("xesam:url".into(), v);
    }
    if let Ok(v) = OwnedVariant::try_from(Variant::from(st.origin.badge_str())) {
        map.insert("noctune:origin".into(), v);
    }
    map
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl MediaPlayer2Player {
    async fn next(&self) {
        let _ = self.shared.tx.send(MediaEvent::Next);
    }

    async fn previous(&self) {
        let _ = self.shared.tx.send(MediaEvent::Previous);
    }

    async fn pause(&self) {
        let _ = self.shared.tx.send(MediaEvent::Pause);
    }

    async fn play_pause(&self) {
        let _ = self.shared.tx.send(MediaEvent::PlayPause);
    }

    async fn stop(&self) {
        let _ = self.shared.tx.send(MediaEvent::Stop);
    }

    async fn play(&self) {
        let _ = self.shared.tx.send(MediaEvent::Play);
    }

    async fn seek(&self, offset: i64) {
        let _ = self.shared.tx.send(MediaEvent::SeekOffsetUs(offset));
    }

    async fn set_position(&self, track_id: ObjectPath<'_>, position: i64) {
        let (expected_path, duration_us) = {
            let st = self.shared.state.read();
            (track_object_path(&st.track_id), st.duration_us)
        };
        if expected_path == NO_TRACK_PATH || track_id.as_str() != expected_path || position < 0 {
            return;
        }
        if duration_us > 0 && position > duration_us {
            return;
        }
        let _ = self.shared.tx.send(MediaEvent::SetPositionUs(position));
    }

    async fn open_uri(&self, _uri: String) {}

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    async fn playback_status(&self) -> String {
        self.shared.state.read().status.as_mpris().to_string()
    }

    #[zbus(property)]
    async fn loop_status(&self) -> String {
        self.shared.state.read().repeat.mpris_str().to_string()
    }

    #[zbus(property)]
    async fn set_loop_status(&self, status: String) {
        let _ = self
            .shared
            .tx
            .send(MediaEvent::SetRepeat(RepeatMode::from_mpris(&status)));
    }

    #[zbus(property)]
    async fn rate(&self) -> f64 {
        normalized_rate(self.shared.state.read().playback_speed)
    }

    #[zbus(property)]
    async fn set_rate(&self, _rate: f64) {}

    #[zbus(property)]
    async fn shuffle(&self) -> bool {
        self.shared.state.read().shuffle
    }

    #[zbus(property)]
    async fn set_shuffle(&self, val: bool) {
        let _ = self.shared.tx.send(MediaEvent::SetShuffle(val));
    }

    #[zbus(property)]
    async fn metadata(&self) -> HashMap<String, OwnedVariant> {
        let st = self.shared.state.read();
        build_metadata_map(&st)
    }

    #[zbus(property)]
    async fn volume(&self) -> f64 {
        self.shared.state.read().volume
    }

    #[zbus(property)]
    async fn set_volume(&self, val: f64) {
        if !val.is_finite() {
            return;
        }
        let clamped = val.clamp(0.0, 1.0);
        self.shared.state.write().volume = clamped;
        let _ = self.shared.tx.send(MediaEvent::SetVolume(clamped));
    }

    #[zbus(property)]
    async fn position(&self) -> i64 {
        self.shared.state.read().position_us
    }

    #[zbus(property)]
    async fn minimum_rate(&self) -> f64 {
        0.5
    }

    #[zbus(property)]
    async fn maximum_rate(&self) -> f64 {
        2.0
    }

    #[zbus(property)]
    async fn can_go_next(&self) -> bool {
        self.shared.state.read().can_go_next
    }

    #[zbus(property)]
    async fn can_go_previous(&self) -> bool {
        self.shared.state.read().can_go_previous
    }

    #[zbus(property)]
    async fn can_play(&self) -> bool {
        true
    }

    #[zbus(property)]
    async fn can_pause(&self) -> bool {
        true
    }

    #[zbus(property)]
    async fn can_seek(&self) -> bool {
        true
    }

    #[zbus(property)]
    async fn can_control(&self) -> bool {
        true
    }
}

struct NoctuneTray {
    shared: Arc<SharedMedia>,
}

impl ksni::Tray for NoctuneTray {
    fn id(&self) -> String {
        "noctune".into()
    }

    fn title(&self) -> String {
        let st = self.shared.state.read();
        if st.title.is_empty() {
            "Noctune".into()
        } else if st.artists.is_empty() {
            st.title.clone()
        } else {
            format!("{} — {}", st.title, st.artists.join(", "))
        }
    }

    fn icon_name(&self) -> String {
        "noctune".into()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.shared.tx.send(MediaEvent::ToggleWindow);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        let st = self.shared.state.read();
        let is_playing = matches!(st.status, crate::PlaybackStatus::Playing);
        let now_label = if st.title.is_empty() {
            "Noctune".to_string()
        } else if st.origin.is_youtube() {
            format!(
                "♪ {} — {} [{}]",
                st.title,
                st.artists.join(", "),
                st.origin.badge_str()
            )
        } else {
            format!("♪ {} — {}", st.title, st.artists.join(", "))
        };
        vec![
            StandardItem {
                label: now_label,
                enabled: false,
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: if is_playing { "Пауза" } else { "Играть" }.into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.shared.tx.send(MediaEvent::PlayPause);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Следующий трек".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.shared.tx.send(MediaEvent::Next);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Предыдущий трек".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.shared.tx.send(MediaEvent::Previous);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Показать / скрыть окно".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.shared.tx.send(MediaEvent::ToggleWindow);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Выйти".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.shared.tx.send(MediaEvent::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

pub struct OsMediaController {
    shared: Arc<SharedMedia>,
    conn: Option<zbus::Connection>,
    tray_handle: Option<ksni::Handle<NoctuneTray>>,
    bus_name: String,
}

impl OsMediaController {
    /// Start MPRIS (`org.mpris.MediaPlayer2.<bus_suffix>`, default `"noctune"`) and system tray.
    pub async fn start(bus_suffix: Option<&str>, enable_tray: bool) -> Result<(Self, MediaEventReceiver)> {
        let (tx, rx) = mpsc::unbounded_channel();
        let shared = Arc::new(SharedMedia {
            state: RwLock::new(MediaStateSnapshot::default()),
            tx,
        });

        let suffix = bus_suffix.unwrap_or("noctune");
        let primary_bus_name = format!("org.mpris.MediaPlayer2.{suffix}");
        let mut bus_name = primary_bus_name.clone();

        let root = MediaPlayer2Root {
            shared: shared.clone(),
        };
        let player = MediaPlayer2Player {
            shared: shared.clone(),
        };

        let conn = match zbus::connection::Builder::session()
            .serve_at("/org/mpris/MediaPlayer2", root)
            .serve_at("/org/mpris/MediaPlayer2", player)
            .build()
            .await
        {
            Ok(c) => {
                // Claim without AllowReplacement / ReplaceExisting so another stray process
                // can never evict the running desktop player from org.mpris.MediaPlayer2.yandexmusic.
                let flags = zbus::fdo::RequestNameFlags::DO_NOT_QUEUE;
                let claimed = match c
                    .request_name_with_flags(primary_bus_name.as_str(), flags)
                    .await
                {
                    Ok(
                        zbus::fdo::RequestNameReply::PrimaryOwner
                        | zbus::fdo::RequestNameReply::AlreadyOwner,
                    ) => {
                        tracing::info!("Registered MPRIS bus: {primary_bus_name}");
                        true
                    }
                    Ok(reply) => {
                        tracing::warn!(
                            "MPRIS bus {primary_bus_name} already owned ({reply:?}), falling back to instance name"
                        );
                        false
                    }
                    Err(e) => {
                        tracing::warn!(
                            "Could not claim MPRIS bus {primary_bus_name}: {e}, falling back to instance name"
                        );
                        false
                    }
                };

                if claimed {
                    Some(c)
                } else {
                    let fallback = format!("{primary_bus_name}.instance{}", std::process::id());
                    match c.request_name_with_flags(fallback.as_str(), flags).await {
                        Ok(
                            zbus::fdo::RequestNameReply::PrimaryOwner
                            | zbus::fdo::RequestNameReply::AlreadyOwner,
                        ) => {
                            tracing::info!("Registered fallback MPRIS bus: {fallback}");
                            bus_name = fallback;
                            Some(c)
                        }
                        Ok(reply) => {
                            tracing::warn!(
                                "Could not claim fallback MPRIS bus {fallback}: {reply:?}"
                            );
                            None
                        }
                        Err(e) => {
                            tracing::warn!("Could not claim fallback MPRIS bus {fallback}: {e}");
                            None
                        }
                    }
                }
            }
            Err(e) => {
                tracing::warn!("Could not connect to Session D-Bus for MPRIS: {e}");
                None
            }
        };

        let tray_handle = if enable_tray {
            let tray = NoctuneTray {
                shared: shared.clone(),
            };
            match tray.assume_sni_available(true).spawn().await {
                Ok(handle) => Some(handle),
                Err(e) => {
                    tracing::warn!("Could not register Linux system tray (SNI): {e}");
                    None
                }
            }
        } else {
            None
        };

        Ok((
            Self {
                shared,
                conn,
                tray_handle,
                bus_name,
            },
            rx,
        ))
    }

    pub fn bus_name(&self) -> &str {
        &self.bus_name
    }

    pub fn set_menubar_widget_enabled(&self, _enabled: bool) {}

    /// Push updated playback state & emit D-Bus `PropertiesChanged` signals only for fields that changed.
    pub async fn update(&self, next: MediaStateSnapshot) {
        let prev = {
            let mut guard = self.shared.state.write();
            let old = guard.clone();
            *guard = next.clone();
            old
        };

        let meta_changed = prev.track_id != next.track_id
            || prev.title != next.title
            || prev.artists != next.artists
            || prev.album != next.album
            || prev.art_url != next.art_url
            || prev.track_url != next.track_url
            || prev.duration_us != next.duration_us
            || prev.origin != next.origin;
        let status_changed = prev.status != next.status;
        let prev_vol = if prev.volume.is_finite() {
            prev.volume
        } else {
            0.0
        };
        let next_vol = if next.volume.is_finite() {
            next.volume
        } else {
            0.0
        };
        let vol_changed = (prev_vol - next_vol).abs() > 0.0005;
        let rate_changed = (normalized_rate(prev.playback_speed)
            - normalized_rate(next.playback_speed))
        .abs()
            > 0.005;
        let shuffle_changed = prev.shuffle != next.shuffle;
        let repeat_changed = prev.repeat != next.repeat;
        let nav_changed = prev.can_go_next != next.can_go_next || prev.can_go_previous != next.can_go_previous;

        if let Some(ref conn) = self.conn
            && let Ok(iface_ref) = conn
                .object_server()
                .interface::<_, MediaPlayer2Player>("/org/mpris/MediaPlayer2")
                .await
            {
                let emitter = iface_ref.signal_emitter();
                let iface = iface_ref.get().await;
                if status_changed {
                    let _ = iface.playback_status_changed(emitter).await;
                }
                if meta_changed {
                    let _ = iface.metadata_changed(emitter).await;
                }
                if vol_changed {
                    let _ = iface.volume_changed(emitter).await;
                }
                if rate_changed {
                    let _ = iface.rate_changed(emitter).await;
                }
                if shuffle_changed {
                    let _ = iface.shuffle_changed(emitter).await;
                }
                if repeat_changed {
                    let _ = iface.loop_status_changed(emitter).await;
                }
                if nav_changed {
                    let _ = iface.can_go_next_changed(emitter).await;
                    let _ = iface.can_go_previous_changed(emitter).await;
                }
            }

        if (meta_changed || status_changed)
            && let Some(ref th) = self.tray_handle
        {
            th.update(|_| {}).await;
        }
    }

    pub async fn emit_seeked(&self, position_us: i64) {
        let clamped = position_us.max(0);
        self.shared.state.write().position_us = clamped;
        if let Some(ref conn) = self.conn
            && let Ok(iface_ref) = conn
                .object_server()
                .interface::<_, MediaPlayer2Player>("/org/mpris/MediaPlayer2")
                .await
            {
                let _ = MediaPlayer2Player::seeked(iface_ref.signal_emitter(), clamped).await;
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MediaPlaybackOrigin;

    #[test]
    fn mpris_metadata_includes_youtube_url_and_origin() {
        let snap = MediaStateSnapshot {
            track_id: "yt:dQw4w9WgXcQ".into(),
            title: "Never Gonna Give You Up".into(),
            artists: vec!["Rick Astley".into()],
            album: "Whenever You Need Somebody".into(),
            origin: MediaPlaybackOrigin::YtUncut,
            ..Default::default()
        };
        let meta = build_metadata_map(&snap);
        assert_eq!(
            meta.get("xesam:url").and_then(|v| String::try_from(v.clone()).ok()),
            Some("https://music.youtube.com/watch?v=dQw4w9WgXcQ".to_string())
        );
        assert_eq!(
            meta.get("noctune:origin").and_then(|v| String::try_from(v.clone()).ok()),
            Some("YT UNCUT".to_string())
        );
        assert_eq!(
            meta.get("mpris:trackid")
                .and_then(|v| OwnedObjectPath::try_from(v.clone()).ok())
                .map(|p| p.as_str().to_string()),
            Some("/com/noctune/youtube/track/dQw4w9WgXcQ".to_string())
        );
    }

    #[test]
    fn mpris_track_object_path_encodes_without_collisions() {
        assert_eq!(track_object_path(""), NO_TRACK_PATH);
        assert_eq!(track_object_path("yt:"), NO_TRACK_PATH);
        let hyphen = track_object_path("yt:a-b");
        let plain = track_object_path("yt:ab");
        let underscore = track_object_path("yt:a_b");
        let literal_hex = track_object_path("yt:a_2db");
        assert_eq!(hyphen, "/com/noctune/youtube/track/a_2db");
        assert_eq!(plain, "/com/noctune/youtube/track/ab");
        assert_eq!(underscore, "/com/noctune/youtube/track/a_5fb");
        assert_eq!(literal_hex, "/com/noctune/youtube/track/a_5f2db");
        assert_ne!(hyphen, plain);
        assert_ne!(hyphen, underscore);
        assert_ne!(hyphen, literal_hex);
        assert!(ObjectPath::try_from(hyphen).is_ok());
        assert!(ObjectPath::try_from(underscore).is_ok());
        assert!(ObjectPath::try_from(literal_hex).is_ok());
    }
}
