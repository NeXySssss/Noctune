#![cfg(target_os = "macos")]

use super::CpalControl;
use parking_lot::Mutex;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::mpsc::Sender;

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

struct ListenerContext {
    ctrl_tx: Mutex<Sender<CpalControl>>,
}

unsafe extern "C" fn on_default_output_changed(
    _in_object_id: u32,
    _in_number_addresses: u32,
    _in_addresses: *const AudioObjectPropertyAddress,
    in_client_data: *mut c_void,
) -> i32 {
    if !in_client_data.is_null() {
        let ctx = unsafe { &*(in_client_data as *const ListenerContext) };
        let _ = ctx.ctrl_tx.lock().send(CpalControl::DefaultDeviceChanged);
    }
    0
}

pub(super) struct MacosDeviceWatcher {
    ctx_ptr: *mut ListenerContext,
}

impl MacosDeviceWatcher {
    pub(super) fn start(ctrl_tx: Sender<CpalControl>) -> anyhow::Result<Self> {
        let ctx_ptr = Box::into_raw(Box::new(ListenerContext {
            ctrl_tx: Mutex::new(ctrl_tx),
        }));
        let status = unsafe {
            AudioObjectAddPropertyListener(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &DEFAULT_OUTPUT_ADDR,
                on_default_output_changed,
                ctx_ptr.cast(),
            )
        };
        if status != 0 {
            unsafe {
                drop(Box::from_raw(ctx_ptr));
            }
            anyhow::bail!("AudioObjectAddPropertyListener(dOut) failed with OSStatus {status}");
        }
        Ok(Self { ctx_ptr })
    }
}

impl Drop for MacosDeviceWatcher {
    fn drop(&mut self) {
        if !self.ctx_ptr.is_null() {
            unsafe {
                let _ = AudioObjectRemovePropertyListener(
                    K_AUDIO_OBJECT_SYSTEM_OBJECT,
                    &DEFAULT_OUTPUT_ADDR,
                    on_default_output_changed,
                    self.ctx_ptr.cast(),
                );
                drop(Box::from_raw(self.ctx_ptr));
            }
            self.ctx_ptr = ptr::null_mut();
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
