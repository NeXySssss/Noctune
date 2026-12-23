//! Windows caption and notification area for the single player window.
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
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        if event.id == open_id {
            let _ = tx.send(Action::Open);
        } else if event.id == quit_id {
            let _ = tx.send(Action::Quit);
        }
    }));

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
                        if cx
                            .update(|window, _| {
                                if set_visible(window, true) {
                                    window.set_tray_hidden(false);
                                    window.activate_window();
                                    window.refresh();
                                }
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    Action::Quit => {
                        // Bypass the close veto and use the normal session-saving path.
                        let _ = cx.update(|window, _| window.remove_window());
                        break;
                    }
                }
            }
        })
        .detach();
    Ok(())
}

#[cfg(test)]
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
