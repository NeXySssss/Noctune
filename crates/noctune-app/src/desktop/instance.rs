//! One player per Windows session, executable and profile. An auto-reset event
//! remembers a reopen request even if the first window is still starting up.
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    io,
    os::windows::{
        fs::MetadataExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
};
use tokio::sync::mpsc;
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0},
    System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject},
};

pub(crate) fn claim(bus_suffix: Option<&str>) -> io::Result<Option<mpsc::Receiver<()>>> {
    let exe = std::env::current_exe()?.canonicalize()?;
    let metadata = exe.metadata()?;
    let mut key = DefaultHasher::new();
    exe.hash(&mut key);
    // The updater replaces the file and launches its successor before quitting.
    metadata.creation_time().hash(&mut key);
    metadata.last_write_time().hash(&mut key);
    noctune_cache::config_dir().hash(&mut key);
    bus_suffix.hash(&mut key);
    let name = format!(r"Local\Noctune.Open.{:016x}", key.finish());
    let Some(event) = claim_event(&name)? else {
        return Ok(None);
    };

    // A single sleeping OS wait for the lifetime of the player. No timer or UI
    // polling while hidden, and no blocking of the audio or Tokio workers.
    let (tx, rx) = mpsc::channel(1);
    std::thread::Builder::new()
        .name("noctune-reopen".into())
        .spawn(move || {
            loop {
                // SAFETY: this thread owns the event for the entire wait.
                if unsafe { WaitForSingleObject(event.as_raw_handle(), INFINITE) } != WAIT_OBJECT_0
                {
                    tracing::error!(
                        "Waiting for player activation failed: {}",
                        io::Error::last_os_error()
                    );
                    break;
                }
                if tx.blocking_send(()).is_err() {
                    break;
                }
            }
        })?;
    Ok(Some(rx))
}

fn claim_event(name: &str) -> io::Result<Option<OwnedHandle>> {
    let name: Vec<_> = name.encode_utf16().chain([0]).collect();
    // SAFETY: null selects the default security descriptor. The name is
    // NUL-terminated and lives through the call. Read last error immediately.
    let raw = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    let existing = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    // SAFETY: CreateEventW returned a new, non-null handle owned by this caller.
    let event = unsafe { OwnedHandle::from_raw_handle(raw) };
    if !existing {
        return Ok(Some(event));
    }
    // SAFETY: the handle stays open until after the request is signalled.
    if unsafe { SetEvent(event.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(None)
}

#[test]
fn repeated_launch_signals_the_original_and_exit_releases_the_name() -> io::Result<()> {
    use windows_sys::Win32::Foundation::WAIT_TIMEOUT;

    let name = format!(r"Local\Noctune.Test.Open.{}", std::process::id());
    let first = claim_event(&name)?.expect("first launch should own the event");
    // SAFETY: the first launch holds the handle across both non-blocking checks.
    let poll = || unsafe { WaitForSingleObject(first.as_raw_handle(), 0) };
    assert_eq!(poll(), WAIT_TIMEOUT);
    for _ in 0..3 {
        assert!(claim_event(&name)?.is_none());
        assert_eq!(poll(), WAIT_OBJECT_0);
        assert_eq!(poll(), WAIT_TIMEOUT);
    }
    drop(first);
    assert!(claim_event(&name)?.is_some());
    Ok(())
}
