use crate::{
    MediaEvent, MediaEventReceiver, MediaEventSender, MediaPlaybackOrigin, MediaStateSnapshot,
    PlaybackStatus,
};
use anyhow::Result;
use noctune_cache::RepeatMode;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc as std_mpsc;
use std::time::Instant;
use tokio::sync::mpsc;
use windows::Foundation::{TimeSpan, TypedEventHandler, Uri};
use windows::Media::{
    AutoRepeatModeChangeRequestedEventArgs, MediaPlaybackAutoRepeatMode, MediaPlaybackStatus,
    MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
    ShuffleEnabledChangeRequestedEventArgs, SystemMediaTransportControls,
    SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
    SystemMediaTransportControlsTimelineProperties,
};
use windows::Storage::Streams::{IRandomAccessStream, RandomAccessStreamReference};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::{
    BSOS_DEFAULT, CreateRandomAccessStreamOverStream, ISystemMediaTransportControlsInterop,
    RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, MSG,
    PostMessageW, PostQuitMessage, RegisterClassW, TranslateMessage, WM_APP, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, Ref, factory, w};

const WM_NOCTUNE_SMTC_CMD: u32 = WM_APP + 0x41;
const MAX_COVER_BYTES: usize = 4 * 1024 * 1024;
const TICKS_PER_MICROSECOND: i64 = 10;

struct LastPushed {
    snap: MediaStateSnapshot,
    at: Instant,
}

#[derive(Default)]
struct PendingCommands {
    latest_update: Option<MediaStateSnapshot>,
    latest_seek_us: Option<i64>,
    shutdown: bool,
}

struct WorkerHandle {
    hwnd_raw: isize,
    pending: Arc<Mutex<PendingCommands>>,
}

impl WorkerHandle {
    fn wake(&self) {
        let hwnd = HWND(self.hwnd_raw as *mut core::ffi::c_void);
        if !hwnd.is_invalid() {
            let _ = unsafe { PostMessageW(Some(hwnd), WM_NOCTUNE_SMTC_CMD, WPARAM(0), LPARAM(0)) };
        }
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        self.pending.lock().shutdown = true;
        self.wake();
    }
}

/// Native Windows System Media Transport Controls (SMTC) controller.
///
/// Registers Noctune with the Windows 10/11 Shell media flyout, ModernFlyouts, Lock Screen,
/// hardware media keys, and Bluetooth AVRCP controls via `ISystemMediaTransportControlsInterop`
/// on a dedicated STA message-pump thread.
pub struct OsMediaController {
    worker: Option<WorkerHandle>,
    last: Mutex<Option<LastPushed>>,
}

impl OsMediaController {
    pub async fn start(
        _bus_suffix: Option<&str>,
        _enable_tray: bool,
    ) -> Result<(Self, MediaEventReceiver)> {
        let (tx, rx) = mpsc::unbounded_channel();
        let pending = Arc::new(Mutex::new(PendingCommands::default()));
        let (ready_tx, ready_rx) = std_mpsc::sync_channel::<Result<isize, String>>(1);

        let thread_pending = Arc::clone(&pending);
        let spawn_res = std::thread::Builder::new()
            .name("noctune-smtc".to_string())
            .spawn(move || smtc_thread_main(tx, thread_pending, ready_tx));

        let worker = match spawn_res {
            Ok(_) => match ready_rx.recv() {
                Ok(Ok(hwnd_raw)) => {
                    tracing::info!("Registered Windows SMTC media transport controller");
                    Some(WorkerHandle { hwnd_raw, pending })
                }
                Ok(Err(err)) => {
                    tracing::warn!(
                        error = %err,
                        "Windows SMTC unavailable; continuing without OS media flyout"
                    );
                    None
                }
                Err(_) => {
                    tracing::warn!("Windows SMTC thread exited before initialization");
                    None
                }
            },
            Err(err) => {
                tracing::warn!(error = %err, "Failed spawning Windows SMTC thread");
                None
            }
        };

        Ok((
            Self {
                worker,
                last: Mutex::new(None),
            },
            rx,
        ))
    }

    pub fn set_menubar_widget_enabled(&self, _enabled: bool) {}

    pub async fn update(&self, next: MediaStateSnapshot) {
        let Some(ref worker) = self.worker else {
            return;
        };
        let should_push = {
            let guard = self.last.lock();
            match guard.as_ref() {
                None => true,
                Some(prev) => {
                    let meta_changed = prev.snap.status != next.status
                        || prev.snap.track_id != next.track_id
                        || prev.snap.title != next.title
                        || prev.snap.artists != next.artists
                        || prev.snap.album != next.album
                        || prev.snap.art_url != next.art_url
                        || prev.snap.duration_us != next.duration_us
                        || prev.snap.shuffle != next.shuffle
                        || prev.snap.repeat != next.repeat
                        || prev.snap.can_go_next != next.can_go_next
                        || prev.snap.can_go_previous != next.can_go_previous
                        || prev.snap.origin != next.origin
                        || (prev.snap.playback_speed - next.playback_speed).abs() > 0.01;
                    if meta_changed {
                        true
                    } else if next.status == PlaybackStatus::Playing {
                        let rate = if next.playback_speed.is_finite() && next.playback_speed > 0.0 {
                            next.playback_speed
                        } else {
                            1.0
                        };
                        let expected_us = prev.snap.position_us
                            + (prev.at.elapsed().as_secs_f64() * rate * 1_000_000.0) as i64;
                        (next.position_us - expected_us).abs() > 1_500_000
                    } else {
                        (next.position_us - prev.snap.position_us).abs() > 500_000
                    }
                }
            }
        };
        if !should_push {
            return;
        }
        *self.last.lock() = Some(LastPushed {
            snap: next.clone(),
            at: Instant::now(),
        });
        worker.pending.lock().latest_update = Some(next);
        worker.wake();
    }

    pub async fn emit_seeked(&self, position_us: i64) {
        let Some(ref worker) = self.worker else {
            return;
        };
        let clamped = position_us.max(0);
        if let Some(ref mut prev) = *self.last.lock() {
            prev.snap.position_us = clamped;
            prev.at = Instant::now();
        }
        worker.pending.lock().latest_seek_us = Some(clamped);
        worker.wake();
    }
}

unsafe extern "system" fn smtc_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn create_hidden_top_level_window() -> windows::core::Result<HWND> {
    let class_name = w!("NoctuneSmtcWindow");
    let window_title = w!("Noctune");
    let hinstance = unsafe { GetModuleHandleW(PCWSTR::null())? };
    let wc = WNDCLASSW {
        lpfnWndProc: Some(smtc_wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: class_name,
        ..Default::default()
    };
    // Registration returns 0 if already registered in this process; that is harmless.
    let _ = unsafe { RegisterClassW(&wc) };

    // A hidden top-level window (NOT HWND_MESSAGE) is required for Windows Shell SMTC /
    // ModernFlyouts to bind and display the active media session reliably.
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name,
            window_title,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
    }
}

#[derive(Default)]
struct SmtcAppliedState {
    track_id: String,
    title: String,
    artists: Vec<String>,
    album: String,
    art_url: String,
    duration_us: i64,
    origin: MediaPlaybackOrigin,
    has_active_track: bool,
}

fn smtc_thread_main(
    tx: MediaEventSender,
    pending: Arc<Mutex<PendingCommands>>,
    ready_tx: std_mpsc::SyncSender<Result<isize, String>>,
) {
    let ro_inited = unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }.is_ok();
    // Run all WinRT/COM objects in a nested function so every wrapper (including `smtc`,
    // `interop`, and any error info) is guaranteed to drop BEFORE `RoUninitialize()`.
    run_smtc_session(tx, pending, ready_tx);
    if ro_inited {
        unsafe { RoUninitialize() };
    }
}

fn run_smtc_session(
    tx: MediaEventSender,
    pending: Arc<Mutex<PendingCommands>>,
    ready_tx: std_mpsc::SyncSender<Result<isize, String>>,
) {
    let init_res = (|| -> windows::core::Result<(HWND, SystemMediaTransportControls, [i64; 4])> {
        let hwnd = create_hidden_top_level_window()?;
        let interop: ISystemMediaTransportControlsInterop =
            factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
        let smtc: SystemMediaTransportControls = unsafe { interop.GetForWindow(hwnd)? };

        smtc.SetIsEnabled(false)?;
        smtc.SetIsPlayEnabled(true)?;
        smtc.SetIsPauseEnabled(true)?;
        smtc.SetIsStopEnabled(true)?;
        smtc.SetIsFastForwardEnabled(true)?;
        smtc.SetIsRewindEnabled(true)?;
        smtc.SetPlaybackStatus(MediaPlaybackStatus::Closed)?;

        let tx_btn = tx.clone();
        let btn_token = smtc.ButtonPressed(&TypedEventHandler::<
            SystemMediaTransportControls,
            SystemMediaTransportControlsButtonPressedEventArgs,
        >::new(
            move |_sender: Ref<SystemMediaTransportControls>,
                  args: Ref<SystemMediaTransportControlsButtonPressedEventArgs>| {
                if let Some(a) = args.as_ref()
                    && let Ok(btn) = a.Button()
                {
                    let ev = match btn {
                        SystemMediaTransportControlsButton::Play => Some(MediaEvent::Play),
                        SystemMediaTransportControlsButton::Pause => Some(MediaEvent::Pause),
                        SystemMediaTransportControlsButton::Stop => Some(MediaEvent::Stop),
                        SystemMediaTransportControlsButton::Next => Some(MediaEvent::Next),
                        SystemMediaTransportControlsButton::Previous => Some(MediaEvent::Previous),
                        SystemMediaTransportControlsButton::FastForward => {
                            Some(MediaEvent::SeekOffsetUs(10_000_000))
                        }
                        SystemMediaTransportControlsButton::Rewind => {
                            Some(MediaEvent::SeekOffsetUs(-10_000_000))
                        }
                        _ => None,
                    };
                    if let Some(ev) = ev {
                        let _ = tx_btn.send(ev);
                    }
                }
                Ok(())
            },
        ))?;

        let tx_pos = tx.clone();
        let pos_token = smtc.PlaybackPositionChangeRequested(&TypedEventHandler::<
            SystemMediaTransportControls,
            PlaybackPositionChangeRequestedEventArgs,
        >::new(
            move |_sender: Ref<SystemMediaTransportControls>,
                  args: Ref<PlaybackPositionChangeRequestedEventArgs>| {
                if let Some(a) = args.as_ref()
                    && let Ok(ts) = a.RequestedPlaybackPosition()
                {
                    let pos_us = (ts.duration / TICKS_PER_MICROSECOND).max(0);
                    let _ = tx_pos.send(MediaEvent::SetPositionUs(pos_us));
                }
                Ok(())
            },
        ))?;

        let tx_shuf = tx.clone();
        let shuf_token = smtc.ShuffleEnabledChangeRequested(&TypedEventHandler::<
            SystemMediaTransportControls,
            ShuffleEnabledChangeRequestedEventArgs,
        >::new(
            move |_sender: Ref<SystemMediaTransportControls>,
                  args: Ref<ShuffleEnabledChangeRequestedEventArgs>| {
                if let Some(a) = args.as_ref()
                    && let Ok(enabled) = a.RequestedShuffleEnabled()
                {
                    let _ = tx_shuf.send(MediaEvent::SetShuffle(enabled));
                }
                Ok(())
            },
        ))?;

        let tx_rep = tx;
        let rep_token = smtc.AutoRepeatModeChangeRequested(&TypedEventHandler::<
            SystemMediaTransportControls,
            AutoRepeatModeChangeRequestedEventArgs,
        >::new(
            move |_sender: Ref<SystemMediaTransportControls>,
                  args: Ref<AutoRepeatModeChangeRequestedEventArgs>| {
                if let Some(a) = args.as_ref()
                    && let Ok(mode) = a.RequestedAutoRepeatMode()
                {
                    let repeat = match mode {
                        MediaPlaybackAutoRepeatMode::Track => RepeatMode::Track,
                        MediaPlaybackAutoRepeatMode::List => RepeatMode::Playlist,
                        _ => RepeatMode::None,
                    };
                    let _ = tx_rep.send(MediaEvent::SetRepeat(repeat));
                }
                Ok(())
            },
        ))?;

        Ok((hwnd, smtc, [btn_token, pos_token, shuf_token, rep_token]))
    })();

    let (hwnd, smtc, tokens) = match init_res {
        Ok(ok) => {
            let _ = ready_tx.send(Ok(ok.0.0 as isize));
            ok
        }
        Err(err) => {
            let _ = ready_tx.send(Err(err.to_string()));
            return;
        }
    };

    let mut applied = SmtcAppliedState::default();
    let mut msg = MSG::default();

    loop {
        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if ret.0 <= 0 {
            break;
        }
        if msg.message == WM_NOCTUNE_SMTC_CMD {
            let (update_opt, seek_opt, shutdown) = {
                let mut guard = pending.lock();
                (
                    guard.latest_update.take(),
                    guard.latest_seek_us.take(),
                    guard.shutdown,
                )
            };
            if shutdown {
                unsafe { PostQuitMessage(0) };
                break;
            }
            if let Some(snap) = update_opt {
                apply_smtc_snapshot(&smtc, &mut applied, &snap);
            }
            if let Some(seek_us) = seek_opt
                && applied.has_active_track
                && applied.duration_us > 0
            {
                apply_timeline(&smtc, seek_us, applied.duration_us);
            }
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    let _ = smtc.RemoveButtonPressed(tokens[0]);
    let _ = smtc.RemovePlaybackPositionChangeRequested(tokens[1]);
    let _ = smtc.RemoveShuffleEnabledChangeRequested(tokens[2]);
    let _ = smtc.RemoveAutoRepeatModeChangeRequested(tokens[3]);
    let _ = smtc.SetPlaybackStatus(MediaPlaybackStatus::Closed);
    let _ = smtc.SetIsEnabled(false);
    drop(smtc);
    let _ = unsafe { DestroyWindow(hwnd) };
}

fn apply_smtc_snapshot(
    smtc: &SystemMediaTransportControls,
    applied: &mut SmtcAppliedState,
    snap: &MediaStateSnapshot,
) {
    let has_track = !snap.track_id.is_empty() || !snap.title.is_empty();
    if !has_track {
        if applied.has_active_track {
            let _ = smtc.SetPlaybackStatus(MediaPlaybackStatus::Closed);
            if let Ok(updater) = smtc.DisplayUpdater() {
                let _ = updater.ClearAll();
                let _ = updater.Update();
            }
            let _ = smtc.SetIsEnabled(false);
            *applied = SmtcAppliedState::default();
        }
        return;
    }

    let _ = smtc.SetIsEnabled(true);
    let _ = smtc.SetIsPlayEnabled(true);
    let _ = smtc.SetIsPauseEnabled(true);
    let _ = smtc.SetIsStopEnabled(true);
    let _ = smtc.SetIsNextEnabled(snap.can_go_next);
    let _ = smtc.SetIsPreviousEnabled(snap.can_go_previous);
    let _ = smtc.SetShuffleEnabled(snap.shuffle);

    let repeat_mode = match snap.repeat {
        RepeatMode::None => MediaPlaybackAutoRepeatMode::None,
        RepeatMode::Track => MediaPlaybackAutoRepeatMode::Track,
        RepeatMode::Playlist => MediaPlaybackAutoRepeatMode::List,
    };
    let _ = smtc.SetAutoRepeatMode(repeat_mode);

    let speed = if snap.playback_speed.is_finite() && snap.playback_speed > 0.0 {
        snap.playback_speed.clamp(0.5, 2.0)
    } else {
        1.0
    };
    let _ = smtc.SetPlaybackRate(speed);

    let meta_changed = !applied.has_active_track
        || applied.track_id != snap.track_id
        || applied.title != snap.title
        || applied.artists != snap.artists
        || applied.album != snap.album
        || applied.origin != snap.origin;
    let art_changed = !applied.has_active_track || applied.art_url != snap.art_url;

    if (meta_changed || art_changed)
        && let Ok(updater) = smtc.DisplayUpdater()
    {
        let _ = updater.SetType(MediaPlaybackType::Music);
        if meta_changed && let Ok(music) = updater.MusicProperties() {
            let artist_joined = snap.artists.join(", ");
            let album_display = format_smtc_album(&snap.album, snap.origin);
            let _ = music.SetTitle(&HSTRING::from(&snap.title));
            let _ = music.SetArtist(&HSTRING::from(&artist_joined));
            let _ = music.SetAlbumArtist(&HSTRING::from(&artist_joined));
            let _ = music.SetAlbumTitle(&HSTRING::from(&album_display));
        }
        if art_changed {
            match build_thumbnail(&snap.art_url) {
                Some(thumb) => {
                    let _ = updater.SetThumbnail(&thumb);
                }
                None => {
                    let _ = updater.SetThumbnail(None);
                }
            }
        }
        let _ = updater.Update();
    }

    let status = match snap.status {
        PlaybackStatus::Playing => MediaPlaybackStatus::Playing,
        PlaybackStatus::Paused => MediaPlaybackStatus::Paused,
        PlaybackStatus::Stopped => MediaPlaybackStatus::Stopped,
    };
    let _ = smtc.SetPlaybackStatus(status);

    applied.has_active_track = true;
    applied.track_id.clone_from(&snap.track_id);
    applied.title.clone_from(&snap.title);
    applied.artists.clone_from(&snap.artists);
    applied.album.clone_from(&snap.album);
    applied.art_url.clone_from(&snap.art_url);
    applied.duration_us = snap.duration_us.max(0);
    applied.origin = snap.origin;

    if snap.duration_us > 0 {
        apply_timeline(smtc, snap.position_us, snap.duration_us);
    }
}

fn format_smtc_album(album: &str, origin: MediaPlaybackOrigin) -> String {
    let trimmed = album.trim();
    if !origin.is_youtube() {
        return album.to_string();
    }
    if trimmed.is_empty() {
        origin.badge_str().to_string()
    } else {
        format!("{trimmed} · {}", origin.badge_str())
    }
}

fn apply_timeline(smtc: &SystemMediaTransportControls, position_us: i64, duration_us: i64) {
    let dur_us = duration_us.max(0);
    let pos_us = position_us.clamp(0, dur_us);
    let dur_ticks = dur_us.saturating_mul(TICKS_PER_MICROSECOND);
    let pos_ticks = pos_us.saturating_mul(TICKS_PER_MICROSECOND);

    if let Ok(timeline) = SystemMediaTransportControlsTimelineProperties::new() {
        let _ = timeline.SetStartTime(TimeSpan { duration: 0 });
        let _ = timeline.SetMinSeekTime(TimeSpan { duration: 0 });
        let _ = timeline.SetEndTime(TimeSpan {
            duration: dur_ticks,
        });
        let _ = timeline.SetMaxSeekTime(TimeSpan {
            duration: dur_ticks,
        });
        let _ = timeline.SetPosition(TimeSpan {
            duration: pos_ticks,
        });
        let _ = smtc.UpdateTimelineProperties(&timeline);
    }
}

fn parse_local_cover_path(art_url: &str) -> Option<PathBuf> {
    let trimmed = art_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("file:///") {
        // Windows `file:///C:/...` -> `C:/...`; UNC or POSIX `file:///...` preserved if no drive letter
        return Some(PathBuf::from(rest));
    }
    if let Some(rest) = trimmed.strip_prefix("file://") {
        // `format!("file://{}", p.display())` on Windows yields `file://C:\Users\...`
        return Some(PathBuf::from(rest));
    }
    if !trimmed.contains("://") {
        return Some(PathBuf::from(trimmed));
    }
    None
}

fn build_thumbnail(art_url: &str) -> Option<RandomAccessStreamReference> {
    let trimmed = art_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(path) = parse_local_cover_path(trimmed)
        && path.is_file()
        && let Ok(meta) = std::fs::metadata(&path)
        && meta.len() > 0
        && meta.len() <= MAX_COVER_BYTES as u64
        && let Ok(bytes) = std::fs::read(&path)
        && let Some(istream) = unsafe { SHCreateMemStream(Some(&bytes)) }
        && let Ok(ras) = unsafe {
            CreateRandomAccessStreamOverStream::<_, IRandomAccessStream>(&istream, BSOS_DEFAULT)
        }
        && let Ok(thumb) = RandomAccessStreamReference::CreateFromStream(&ras)
    {
        return Some(thumb);
    }
    if (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        && let Ok(uri) = Uri::CreateUri(&HSTRING::from(trimmed))
        && let Ok(thumb) = RandomAccessStreamReference::CreateFromUri(&uri)
    {
        return Some(thumb);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_local_cover_path_handles_windows_and_remote_urls() {
        assert_eq!(parse_local_cover_path(""), None);
        assert_eq!(
            parse_local_cover_path("https://avatars.yandex.net/get-music-content/1/300x300"),
            None
        );
        assert_eq!(
            parse_local_cover_path(r"file://C:\Users\Alice\cover.jpg"),
            Some(PathBuf::from(r"C:\Users\Alice\cover.jpg"))
        );
        assert_eq!(
            parse_local_cover_path("file:///C:/Users/Alice/cover.jpg"),
            Some(PathBuf::from("C:/Users/Alice/cover.jpg"))
        );
        assert_eq!(
            parse_local_cover_path(r"C:\Users\Alice\cover.jpg"),
            Some(PathBuf::from(r"C:\Users\Alice\cover.jpg"))
        );
    }
}
