//! Windows caption and notification area for the single player window.
pub(crate) mod instance;

use gpui::{App, Window, WindowControlArea, div, prelude::*, px, rgb, rgba};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::Arc;
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOW, ShowWindowAsync};
use noctune_core::PlayerCore;

const BUTTON_WIDTH: f32 = 46.0;

#[derive(Default)]
pub(crate) struct DisplayClock {
    monitor: usize,
    checked: Option<std::time::Instant>,
    mode_checked: Option<std::time::Instant>,
    pub(crate) hz: Option<u32>,
}

impl DisplayClock {
    pub(crate) fn update(&mut self, window: &impl HasWindowHandle) {
        use windows_sys::Win32::Graphics::Gdi::{
            DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW,
            MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
        };
        let now = std::time::Instant::now();
        if self.checked.is_some_and(|t| now.duration_since(t).as_millis() < 250) {
            return;
        }
        self.checked = Some(now);
        let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|h| h.as_raw()) else {
            self.hz = None;
            self.mode_checked = None;
            return;
        };
        // SAFETY: GPUI owns the live HWND. Windows picks the monitor containing
        // the largest area of the window, including during a cross-display drag.
        let monitor = unsafe { MonitorFromWindow(handle.hwnd.get() as _, MONITOR_DEFAULTTONEAREST) };
        if self.monitor == monitor as usize
            && self.mode_checked.is_some_and(|t| now.duration_since(t).as_secs() < 2)
        {
            return;
        }
        self.monitor = monitor as usize;
        self.mode_checked = Some(now);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let mut mode = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        // SAFETY: both structures are initialized with their respective sizes.
        // GetMonitorInfoW supplies the terminated device name for the second call.
        let valid = !monitor.is_null() && unsafe {
            GetMonitorInfoW(monitor, &mut info.monitorInfo) != 0
                && EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0
        };
        // 0 and 1 mean driver default. Let DXGI synchronize on its own then.
        self.hz = (valid && mode.dmDisplayFrequency > 1).then_some(mode.dmDisplayFrequency);
    }
}
const TOOLTIP: &str = "Noctune";
pub(crate) const CONTROLS_WIDTH: f32 = 3.0 * BUTTON_WIDTH;

pub(crate) fn drag_area(height: f32) -> impl IntoElement {
    div()
        .absolute()
        .left_0()
        .right(px(CONTROLS_WIDTH))
        .top_0()
        .h(px(height))
        .window_control_area(WindowControlArea::Drag)
}

pub(crate) fn window_buttons(maximized: bool) -> impl IntoElement {
    use WindowControlArea::{Close, Max, Min};
    let button = |area, glyph: &'static str, hover_bg| {
        div()
            .window_control_area(area)
            .h(px(32.))
            .w(px(BUTTON_WIDTH))
            .bg(rgba(0x00000000))
            .flex()
            .items_center()
            .justify_center()
            .font_family("Segoe MDL2 Assets")
            .text_size(px(10.))
            .text_color(rgb(0xf4f4f6))
            .hover(move |style| style.bg(hover_bg))
            .child(glyph)
    };

    div()
        .absolute()
        .right_0()
        .top_0()
        .w(px(CONTROLS_WIDTH))
        .h(px(32.))
        .bg(rgba(0x00000000))
        .occlude()
        .flex()
        .child(button(Min, "\u{e921}", rgba(0xffffff24)))
        .child(button(
            Max,
            if maximized { "\u{e923}" } else { "\u{e922}" },
            rgba(0xffffff24),
        ))
        .child(button(Close, "\u{e8bb}", rgba(0xe81123cc)))
}

enum Action {
    Open,
    Quit,
}

fn set_visible(window: &impl HasWindowHandle, visible: bool) -> bool {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return false;
    };
    let command = if visible { SW_SHOW } else { SW_HIDE };
    // SAFETY: GPUI owns the live HWND for the duration of this call. Posting the
    // change avoids re-entering the window's close callback through Windows.
    unsafe { ShowWindowAsync(handle.hwnd.get() as _, command) != 0 }
}

fn create_tray(open: &MenuItem, quit: &MenuItem) -> anyhow::Result<TrayIcon> {
    let menu = Menu::with_items(&[open, quit])?;
    Ok(TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(TOOLTIP)
        .with_icon(Icon::from_resource(1, Some((32, 32)))?)
        .with_menu_on_left_click(false)
        .build()?)
}

fn should_close(window: &impl HasWindowHandle, tray: &TrayIcon, hide: bool) -> bool {
    // Explorer may have restarted. Updating the tooltip confirms that the
    // notification icon is registered before removing the taskbar button.
    !hide || tray.set_tooltip(Some(TOOLTIP)).is_err() || !set_visible(window, false)
}

fn restore_player(window: &mut Window, _: &mut App) {
    window.set_tray_hidden(false);
    if set_visible(window, true) {
        window.activate_window();
        window.refresh();
    }
}

pub(crate) fn listen_for_reopen(
    window: &Window,
    cx: &App,
    mut requests: tokio::sync::mpsc::Receiver<()>,
) {
    // Also works with --no-tray and when Explorer could not create the icon.
    window
        .spawn(cx, async move |cx| {
            while requests.recv().await.is_some() {
                if cx.update(restore_player).is_err() {
                    break;
                }
            }
        })
        .detach();
}

pub(crate) fn install_tray(window: &Window, cx: &App, core: Arc<PlayerCore>) -> anyhow::Result<()> {
    let open = MenuItem::new("Открыть", true, None);
    let quit = MenuItem::new("Выйти", true, None);
    let tray = create_tray(&open, &quit)?;

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let clicks = tx.clone();
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
        ) {
            let _ = clicks.send(Action::Open);
        }
    }));
    let open_id = open.id().clone();
    let quit_id = quit.id().clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        if event.id == open_id {
            let _ = tx.send(Action::Open);
        } else if event.id == quit_id {
            let _ = tx.send(Action::Quit);
        }
    })));

    let core_quit = core.clone();
    // Install the veto only once there is a working way back into the app.
    window.on_window_should_close(cx, move |window, _| {
        let hide = core.state.read().settings.minimize_to_tray;
        let close = should_close(window, &tray, hide);
        if !close {
            window.set_tray_hidden(true);
            core.set_spectrum_ui_active(false);
        }
        close
    });
    window
        .spawn(cx, async move |cx| {
            while let Some(action) = rx.recv().await {
                match action {
                    Action::Open => {
                        if cx.update(restore_player).is_err() {
                            break;
                        }
                    }
                    Action::Quit => {
                        // Execute the full quit flow so auxiliary windows (e.g. PiP lyrics)
                        // cannot keep the process alive after the tray icon is dropped.
                        if cx
                            .update(|_, app| {
                                core_quit.kill_neural_worker();
                                core_quit.save_session_now();
                                app.quit();
                            })
                            .is_err()
                        {
                            core_quit.kill_neural_worker();
                            core_quit.save_session_now();
                        }
                        break;
                    }
                }
            }
        })
        .detach();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an interactive desktop with real display modes"]
    fn windows_display_clock_follows_window() {
        use raw_window_handle::{Win32WindowHandle, WindowHandle};
        use std::{num::NonZeroIsize, ptr::null_mut};
        use windows_sys::Win32::{
            Foundation::RECT,
            Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR},
            UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, MoveWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
                WS_POPUP,
            },
        };
        unsafe extern "system" fn collect(m: HMONITOR, _: HDC, rect: *mut RECT, data: isize) -> i32 {
            // SAFETY: EnumDisplayMonitors calls synchronously with a valid monitor rectangle.
            unsafe { (*(data as *mut Vec<(HMONITOR, RECT)>)).push((m, *rect)) };
            1
        }
        let mut displays: Vec<(HMONITOR, RECT)> = Vec::new();
        let class = "STATIC\0".encode_utf16().collect::<Vec<_>>();
        // SAFETY: only move this test's hidden popup, never the running player.
        unsafe {
            let data = &mut displays as *mut _ as isize;
            assert_ne!(EnumDisplayMonitors(null_mut(), std::ptr::null(), Some(collect), data), 0);
            assert!(!displays.is_empty());
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class.as_ptr(), std::ptr::null(), WS_POPUP,
                0, 0, 16, 16, null_mut(), null_mut(), null_mut(), std::ptr::null(),
            );
            let raw = Win32WindowHandle::new(NonZeroIsize::new(hwnd as isize).unwrap());
            let window = WindowHandle::borrow_raw(RawWindowHandle::Win32(raw));
            let mut clock = DisplayClock::default();
            for (monitor, bounds) in displays {
                assert_ne!(MoveWindow(hwnd, bounds.left + 8, bounds.top + 8, 16, 16, 0), 0);
                clock.checked = None;
                clock.update(&window);
                assert_eq!(clock.monitor, monitor as usize);
                println!("Display at {}, {}: {} Hz", bounds.left, bounds.top, clock.hz.unwrap());
            }
            assert_ne!(DestroyWindow(hwnd), 0);
        }
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop with Explorer"]
    fn windows_tray_hide_and_restore() -> anyhow::Result<()> {
        use raw_window_handle::{Win32WindowHandle, WindowHandle};
        use std::{num::NonZeroIsize, ptr::null_mut};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, DispatchMessageW, IsWindowVisible, MSG, PM_REMOVE,
            PeekMessageW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
        };

        let open = MenuItem::new("Открыть", true, None);
        let quit = MenuItem::new("Выйти", true, None);
        let tray = create_tray(&open, &quit)?;
        let class = "STATIC\0".encode_utf16().collect::<Vec<_>>();
        // SAFETY: this test owns a zero-sized non-activating window on its own
        // thread. Only this window's messages are pumped until it is destroyed.
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                std::ptr::null(),
            );
            let raw = Win32WindowHandle::new(NonZeroIsize::new(hwnd as isize).unwrap());
            let window = WindowHandle::borrow_raw(RawWindowHandle::Win32(raw));
            let visible = || {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&msg);
                }
                IsWindowVisible(hwnd) != 0
            };
            assert!(set_visible(&window, true) && visible());
            assert!(should_close(&window, &tray, false) && visible());
            assert!(!should_close(&window, &tray, true) && !visible());
            assert!(set_visible(&window, true) && visible());
            assert_ne!(DestroyWindow(hwnd), 0);
        }
        Ok(())
    }
}
