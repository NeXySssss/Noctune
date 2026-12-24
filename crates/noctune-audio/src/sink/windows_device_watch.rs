#![cfg(target_os = "windows")]

use super::CpalControl;
use parking_lot::Mutex;
use std::marker::PhantomData;
use std::sync::mpsc::Sender;
use std::sync::OnceLock;
use windows::Win32::Foundation::{PROPERTYKEY, RPC_E_CHANGED_MODE};
use windows::Win32::Media::Audio::{
    DEVICE_STATE, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, MMDeviceEnumerator, eConsole, eMultimedia, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoIncrementMTAUsage, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows_core::{PCWSTR, PWSTR, Result as WinResult, implement};

static PROCESS_MTA_ANCHOR: OnceLock<usize> = OnceLock::new();

/// Pin the Windows process COM MTA alive and initialize `cpal`'s `'static`
/// `IMMDeviceEnumerator` inside that immortal MTA (on a short-lived helper thread
/// so we never disturb a caller's STA apartment such as the UI thread).
pub(super) fn ensure_process_mta_for_cpal() {
    let _ = PROCESS_MTA_ANCHOR.get_or_init(|| {
        let cookie = unsafe { CoIncrementMTAUsage() }
            .map(|c| c.0 as usize)
            .unwrap_or_else(|e| {
                tracing::warn!("CoIncrementMTAUsage failed ({e:?}); COM MTA may tear down early");
                0
            });
        let _ = std::thread::Builder::new()
            .name("noctune-com-mta-init".into())
            .spawn(|| {
                let _guard = ComMtaGuard::new();
                use cpal::traits::HostTrait;
                let _ = cpal::default_host().default_output_device();
            })
            .map(|t| t.join());
        cookie
    });
}

/// RAII COM apartment guard (`COINIT_MULTITHREADED`).
/// Tolerates `RPC_E_CHANGED_MODE` if the thread already initialized COM in another apartment
/// without calling `CoUninitialize` in that case.
pub(super) struct ComMtaGuard {
    should_uninit: bool,
    _not_send: PhantomData<*mut ()>,
}

impl ComMtaGuard {
    pub(super) fn new() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_err() && hr != RPC_E_CHANGED_MODE {
            tracing::warn!("COM MTA initialization failed ({hr:?}); device watcher may be unavailable");
        }
        Self {
            should_uninit: hr.is_ok(),
            _not_send: PhantomData,
        }
    }
}

impl Drop for ComMtaGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

struct CoTaskMemPwstr(PWSTR);

impl CoTaskMemPwstr {
    fn into_string(self) -> Option<String> {
        if self.0.is_null() {
            return None;
        }
        unsafe { self.0.to_string().ok() }
    }
}

impl Drop for CoTaskMemPwstr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CoTaskMemFree(Some(self.0.0.cast()));
            }
        }
    }
}

#[implement(IMMNotificationClient)]
struct DeviceNotificationClient {
    ctrl_tx: Mutex<Sender<CpalControl>>,
}

// Non-blocking notifications only: never invoke COM methods here.
// `Mutex` makes `Sender::send` sound if Windows delivers COM callbacks concurrently.
#[allow(non_snake_case)]
impl IMMNotificationClient_Impl for DeviceNotificationClient_Impl {
    fn OnDeviceStateChanged(
        &self,
        _pwstrdeviceid: &PCWSTR,
        _dwnewstate: DEVICE_STATE,
    ) -> WinResult<()> {
        let _ = self.ctrl_tx.lock().send(CpalControl::DefaultDeviceChanged);
        Ok(())
    }

    fn OnDeviceAdded(&self, _pwstrdeviceid: &PCWSTR) -> WinResult<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _pwstrdeviceid: &PCWSTR) -> WinResult<()> {
        let _ = self.ctrl_tx.lock().send(CpalControl::DefaultDeviceChanged);
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _pwstrdefaultdeviceid: &PCWSTR,
    ) -> WinResult<()> {
        if flow == eRender && (role == eConsole || role == eMultimedia) {
            let _ = self.ctrl_tx.lock().send(CpalControl::DefaultDeviceChanged);
        }
        Ok(())
    }

    fn OnPropertyValueChanged(
        &self,
        _pwstrdeviceid: &PCWSTR,
        _key: &PROPERTYKEY,
    ) -> WinResult<()> {
        Ok(())
    }
}

pub(super) struct WindowsDeviceWatcher {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
}

impl WindowsDeviceWatcher {
    pub(super) fn start(ctrl_tx: Sender<CpalControl>) -> anyhow::Result<Self> {
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }?;
        let client: IMMNotificationClient = DeviceNotificationClient {
            ctrl_tx: Mutex::new(ctrl_tx),
        }
        .into();
        unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }?;
        Ok(Self { enumerator, client })
    }

    pub(super) fn default_output_endpoint_id(&self) -> Option<String> {
        let dev = unsafe { self.enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }.ok()?;
        let pwstr = unsafe { dev.GetId() }.ok()?;
        CoTaskMemPwstr(pwstr).into_string()
    }
}

impl Drop for WindowsDeviceWatcher {
    fn drop(&mut self) {
        let _ = unsafe { self.enumerator.UnregisterEndpointNotificationCallback(&self.client) };
    }
}

pub(super) fn query_default_output_endpoint_id() -> Option<String> {
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()?;
    let dev = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }.ok()?;
    let pwstr = unsafe { dev.GetId() }.ok()?;
    CoTaskMemPwstr(pwstr).into_string()
}
