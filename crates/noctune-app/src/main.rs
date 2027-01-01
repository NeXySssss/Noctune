#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod app;
mod cat_jam;
#[cfg(windows)]
mod desktop;
mod fireworks;
mod garland;
mod holiday_tree;
mod icons;
mod karaoke;
mod lyrics_pip;
mod snow;
mod stream_widget;
mod theme;
mod visualizer;
mod widgets;

use app::{PlayerWindow, NoctuneApp};
use gpui::{
    actions, px, size, App, AppContext, Bounds, KeyBinding, Menu, MenuItem, TitlebarOptions,
    WindowBounds, WindowOptions,
};
use gpui_platform::application;
use std::sync::Arc;
use noctune_core::PlayerCore;

actions!(noctune_app, [Quit, Hide]);

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn tune_linux_allocator() {
    // Limit glibc malloc arenas & return large temporary buffers (audio PCM / covers / ONNX tensors)
    // straight back to the kernel via munmap on drop — slashes RSS/PSS by 100+ MiB!
    const M_TRIM_THRESHOLD: std::ffi::c_int = -1;
    const M_MMAP_THRESHOLD: std::ffi::c_int = -3;
    const M_ARENA_MAX: std::ffi::c_int = -8;
    unsafe extern "C" {
        fn mallopt(param: std::ffi::c_int, value: std::ffi::c_int) -> std::ffi::c_int;
    }
    unsafe {
        let _ = mallopt(M_ARENA_MAX, 1);
        let _ = mallopt(M_MMAP_THRESHOLD, 64 * 1024);
        let _ = mallopt(M_TRIM_THRESHOLD, 64 * 1024);
    }
}

fn main() -> anyhow::Result<()> {
    noctune_core::init_tls_crypto_provider();
    // Short-lived isolated HTDemucs AI DJ worker subprocess:
    // runs BEFORE GPUI/Vulkan/PipeWire/Tokio init so the OS reclaims 100% of ONNX RAM on exit!
    let raw_args: Vec<String> = std::env::args().collect();
    if let Some(pos) = raw_args.iter().position(|a| a == "--neural-dj-worker") {
        if let (Some(job), Some(out)) = (raw_args.get(pos + 1), raw_args.get(pos + 2)) {
            return noctune_audio::run_neural_worker_cli(job, out);
        }
        anyhow::bail!("Usage: noctune --neural-dj-worker <job.json> <out.bin>");
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    tune_linux_allocator();

    let mut bus_suffix: Option<String> = None;
    let mut enable_tray = true;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bus-suffix" => {
                bus_suffix = args.next();
            }
            "--no-tray" => {
                enable_tray = false;
            }
            _ => {}
        }
    }

    // The DJ worker is a separate process by design. A second player, however,
    // must not open the same audio device, log file or playback session.
    #[cfg(windows)]
    let Some(reopen) = desktop::instance::claim(bus_suffix.as_deref())? else {
        return Ok(());
    };

    noctune_core::updater::cleanup_old_binary();
    noctune_core::diagnostics::init_logging(true);

    // Dedicated lightweight 2-thread Tokio runtime ONLY for noctune-core async I/O & MPRIS.
    // Never entered on GPUI's UI thread — zero runtime conflicts, 0% idle CPU, minimal RAM!
    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(4)
            .enable_all()
            .build()?,
    );

    let (core, notify_rx) =
        rt.block_on(PlayerCore::start(bus_suffix.as_deref(), enable_tray))?;
    let notify_cell = std::sync::Mutex::new(Some(notify_rx));

    let core_exit = core.clone();
    application().run(move |cx: &mut App| {
        let core_quit = core.clone();
        cx.on_action(move |_: &Quit, cx| {
            core_quit.kill_neural_worker();
            core_quit.save_session_now();
            cx.quit();
        });
        cx.on_action(|_: &Hide, cx| {
            cx.hide();
        });
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-h", Hide, None),
        ]);
        cx.set_menus(vec![Menu::new("Noctune").items(vec![
            MenuItem::action("Скрыть Noctune", Hide),
            MenuItem::separator(),
            MenuItem::action("Выйти из Noctune", Quit),
        ])]);

        let core_close = core.clone();
        cx.on_window_closed(move |cx, _window_id| {
            core_close.save_session_now();
            if cx.windows().is_empty() {
                core_close.kill_neural_worker();
                cx.quit();
            }
        })
        .detach();

        let initial_size = size(px(1380.), px(860.));
        #[cfg(windows)]
        let initial_size = if core.state.read().settings.layout_mode
            == noctune_cache::LayoutMode::LiquidGlass
        {
            // Multiples of 32 keep D3D11 lens copies mip-aligned at 100%, 150% and 200%.
            // This changes only the initial window, never a manual resize.
            size(px(1376.), px(864.))
        } else {
            initial_size
        };
        let bounds = Bounds::centered(None, initial_size, cx);
        let core_clone = core.clone();
        let rt_clone = rt.clone();
        let rx = notify_cell
            .lock()
            .expect("notify_cell")
            .take()
            .expect("opened once");

        let open_task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.), px(640.))),
                app_id: Some("noctune".to_string()),
                titlebar: Some(TitlebarOptions {
                    title: Some("Noctune".into()),
                    appears_transparent: cfg!(windows),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                #[cfg(windows)]
                desktop::listen_for_reopen(window, cx, reopen);
                #[cfg(windows)]
                if enable_tray && let Err(error) = desktop::install_tray(window, cx, core_clone.clone()) {
                    tracing::warn!("Не удалось создать значок в трее: {error:#}");
                }
                let player = cx.new(|cx| NoctuneApp::new(core_clone, rt_clone, rx, window, cx));
                cx.new(|cx| PlayerWindow::new(player, window, cx))
            },
        );
        cx.spawn(async move |_| {
            if let Err(e) = open_task.await {
                tracing::error!("open_window failed: {e:#}");
            }
        })
        .detach();
        cx.activate(true);
    });

    core_exit.kill_neural_worker();
    core_exit.save_session_now();
    Ok(())
}
