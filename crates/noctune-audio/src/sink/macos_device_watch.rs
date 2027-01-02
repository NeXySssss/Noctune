#![cfg(target_os = "macos")]

use super::CpalControl;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::OnceLock;

const K_AUDIO_OBJECT_SYSTEM_OBJECT: u32 = 1;
const K_AUDIO_HARDWARE_PROPERTY_DEFAULT_OUTPUT_DEVICE: u32 = u32::from_be_bytes(*b"dOut");
const K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL: u32 = u32::from_be_bytes(*b"glob");
const K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN: u32 = 0;

#[repr(C)]
struct AudioObjectPropertyAddress {
    m_selector: u32,
    m_scope: u32,
    m_element: u32,
}

type AudioObjectPropertyListenerProc = unsafe extern "C" fn(
    in_object_id: u32,
    in_number_addresses: u32,
    in_addresses: *const AudioObjectPropertyAddress,
    in_client_data: *mut c_void,
) -> i32;

unsafe extern "C" {
    fn AudioObjectGetPropertyData(
        in_object_id: u32,
        in_address: *const AudioObjectPropertyAddress,
        in_qualifier_data_size: u32,
        in_qualifier_data: *const c_void,
        io_data_size: *mut u32,
        out_data: *mut c_void,
    ) -> i32;

    fn AudioObjectAddPropertyListener(
        in_object_id: u32,
        in_address: *const AudioObjectPropertyAddress,
        in_listener: AudioObjectPropertyListenerProc,
        in_client_data: *mut c_void,
    ) -> i32;

    fn AudioObjectRemovePropertyListener(
        in_object_id: u32,
        in_address: *const AudioObjectPropertyAddress,
        in_listener: AudioObjectPropertyListenerProc,
        in_client_data: *mut c_void,
    ) -> i32;
}

const DEFAULT_OUTPUT_ADDR: AudioObjectPropertyAddress = AudioObjectPropertyAddress {
    m_selector: K_AUDIO_HARDWARE_PROPERTY_DEFAULT_OUTPUT_DEVICE,
    m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
    m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
};

static LISTENERS: OnceLock<Mutex<HashMap<usize, Sender<CpalControl>>>> = OnceLock::new();
static NEXT_LISTENER_ID: AtomicUsize = AtomicUsize::new(1);

fn listeners() -> &'static Mutex<HashMap<usize, Sender<CpalControl>>> {
    LISTENERS.get_or_init(|| Mutex::new(HashMap::new()))
}

unsafe extern "C" fn on_default_output_changed(
    _in_object_id: u32,
    _in_number_addresses: u32,
    _in_addresses: *const AudioObjectPropertyAddress,
    in_client_data: *mut c_void,
) -> i32 {
    let id = in_client_data.addr();
    if id == 0 {
        return 0;
    }
    // Clone sender and release lock before sending so Drop never deadlocks waiting on HAL callbacks.
    let tx = listeners().lock().get(&id).cloned();
    if let Some(tx) = tx {
        let _ = tx.send(CpalControl::DefaultDeviceChanged);
    }
    0
}

pub(super) struct MacosDeviceWatcher {
    id: usize,
}

impl MacosDeviceWatcher {
    pub(super) fn start(ctrl_tx: Sender<CpalControl>) -> anyhow::Result<Self> {
        let id = loop {
            let candidate = NEXT_LISTENER_ID.fetch_add(1, Ordering::Relaxed);
            if candidate != 0 {
                break candidate;
            }
        };
        listeners().lock().insert(id, ctrl_tx);
        let status = unsafe {
            AudioObjectAddPropertyListener(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &DEFAULT_OUTPUT_ADDR,
                on_default_output_changed,
                ptr::without_provenance_mut(id),
            )
        };
        if status != 0 {
            listeners().lock().remove(&id);
            anyhow::bail!("AudioObjectAddPropertyListener(dOut) failed with OSStatus {status}");
        }
        Ok(Self { id })
    }
}

impl Drop for MacosDeviceWatcher {
    fn drop(&mut self) {
        if self.id != 0 {
            // Remove listener without holding LISTENERS so in-flight HAL callbacks cannot deadlock.
            // Late callbacks safely observe None in the registry instead of dereferencing freed memory.
            unsafe {
                let _ = AudioObjectRemovePropertyListener(
                    K_AUDIO_OBJECT_SYSTEM_OBJECT,
                    &DEFAULT_OUTPUT_ADDR,
                    on_default_output_changed,
                    ptr::without_provenance_mut(self.id),
                );
            }
            listeners().lock().remove(&self.id);
            self.id = 0;
        }
    }
}

pub(super) fn default_output_device_id() -> Option<String> {
    let mut device_id: u32 = 0;
    let mut data_size = size_of::<u32>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            K_AUDIO_OBJECT_SYSTEM_OBJECT,
            &DEFAULT_OUTPUT_ADDR,
            0,
            ptr::null(),
            &mut data_size,
            (&mut device_id as *mut u32).cast(),
        )
    };
    if status == 0 && data_size as usize == size_of::<u32>() && device_id != 0 {
        Some(format!("coreaudio:{device_id}"))
    } else {
        None
    }
}
