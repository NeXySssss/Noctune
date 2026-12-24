use super::*;

pub(super) fn is_debug_hud_shortcut(ks: &gpui::Keystroke) -> bool {
    if !ks.key.eq_ignore_ascii_case("f8") || ks.modifiers.alt {
        return false;
    }
    let bare_or_fn = !ks.modifiers.control && !ks.modifiers.platform && !ks.modifiers.shift;
    let cmd_shift = (ks.modifiers.platform || ks.modifiers.control) && ks.modifiers.shift;
    bare_or_fn || cmd_shift
}

impl NoctuneApp {
    pub(super) fn toggle_debug_hud(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let enabled = self.debug_hud.is_none();
        window.set_frame_sampling(enabled);
        self.debug_hud = enabled.then(|| {
            let player = cx.weak_entity();
            cx.new(|_| DebugHud {
                player,
                started: Instant::now(),
                last_update: None,
                lines: Vec::new(),
                wake: None,
                previous_cpu: None,
            })
        });
        window.refresh();
        cx.notify();
    }
}

pub(super) struct DebugHud {
    player: gpui::WeakEntity<NoctuneApp>,
    started: Instant,
    last_update: Option<Instant>,
    lines: Vec<String>,
    wake: Option<gpui::Task<()>>,
    previous_cpu: Option<(Instant, u64)>,
}

impl DebugHud {
    pub(super) fn on_hidden(&mut self) {
        self.wake = None;
        self.previous_cpu = None;
    }

    fn process_line(&mut self, now: Instant) -> Option<String> {
        let (cpu_us, rss_bytes) = process_sample()?;
        let cpu = match self.previous_cpu.replace((now, cpu_us)) {
            Some((prev_at, prev_us)) => {
                let cores = std::thread::available_parallelism().ok()?.get();
                match compute_cpu_percent(
                    prev_us,
                    cpu_us,
                    now.saturating_duration_since(prev_at),
                    cores,
                ) {
                    Some(percent) => format!("{percent:.2}%"),
                    None => "…".into(),
                }
            }
            None => "…".into(),
        };
        Some(format!("CPU {cpu}   ·   RAM {} МБ", rss_bytes / 1_048_576))
    }
}

fn frame_line(samples: impl Iterator<Item = Instant>, now: Instant) -> String {
    let times: Vec<_> = samples
        .filter(|t| now.saturating_duration_since(*t) < Duration::from_secs(1))
        .collect();
    let mut gaps: Vec<_> = times
        .windows(2)
        .filter_map(|p| match p {
            [a, b] => Some(b.saturating_duration_since(*a)),
            _ => None,
        })
        .collect();
    if gaps.is_empty() {
        return format!("{} FPS   ·   мало кадров", times.len());
    }
    gaps.sort_unstable();
    let idx = (gaps.len() * 95).div_ceil(100).saturating_sub(1);
    let Some(p95) = gaps.get(idx).copied() else {
        return format!("{} FPS   ·   …", times.len());
    };
    format!(
        "{} FPS   ·   P95 {:.1} мс",
        times.len(),
        p95.as_secs_f64() * 1000.
    )
}

fn compute_cpu_percent(prev_us: u64, cur_us: u64, elapsed: Duration, cores: usize) -> Option<f64> {
    if elapsed.is_zero() || cores == 0 {
        return None;
    }
    Some(cur_us.saturating_sub(prev_us) as f64 / 10_000.0 / elapsed.as_secs_f64() / cores as f64)
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_status_rss_bytes(status: &str) -> Option<u64> {
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    let kib = line
        .strip_prefix("VmRSS:")?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?;
    Some(kib.saturating_mul(1024))
}

#[cfg(unix)]
fn timeval_to_micros(tv: libc::timeval) -> Option<u64> {
    let secs = u64::try_from(tv.tv_sec).ok()?;
    let usec = u64::try_from(tv.tv_usec).ok()?;
    Some(secs.saturating_mul(1_000_000).saturating_add(usec))
}

#[cfg(windows)]
fn process_sample() -> Option<(u64, u64)> {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::{GetCurrentProcess, GetProcessTimes},
        },
    };
    let mut memory = PROCESS_MEMORY_COUNTERS::default();
    let size = std::mem::size_of_val(&memory) as u32;
    memory.cb = size;
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the pseudo-handle refers to this process and the output buffers
    // are separate, correctly sized and live for both synchronous calls.
    unsafe {
        let process = GetCurrentProcess();
        if GetProcessTimes(process, &mut start, &mut end, &mut kernel, &mut user) == 0
            || K32GetProcessMemoryInfo(process, &mut memory, size) == 0
        {
            return None;
        }
    }
    let ticks = |v: FILETIME| (u64::from(v.dwHighDateTime) << 32) | u64::from(v.dwLowDateTime);
    let cpu_us = ticks(kernel).saturating_add(ticks(user)) / 10;
    Some((cpu_us, memory.WorkingSetSize as u64))
}

#[cfg(target_os = "linux")]
fn process_sample() -> Option<(u64, u64)> {
    // SAFETY: `usage` is a valid zeroed stack buffer for `getrusage(RUSAGE_SELF, ...)`.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &mut usage) != 0 {
            return None;
        }
        usage
    };
    let cpu_us =
        timeval_to_micros(usage.ru_utime)?.saturating_add(timeval_to_micros(usage.ru_stime)?);
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let rss_bytes = parse_proc_status_rss_bytes(&status)?;
    Some((cpu_us, rss_bytes))
}

#[cfg(target_os = "macos")]
fn process_sample() -> Option<(u64, u64)> {
    // SAFETY: `usage` is a valid zeroed stack buffer for `getrusage(RUSAGE_SELF, ...)`.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &mut usage) != 0 {
            return None;
        }
        usage
    };
    let cpu_us =
        timeval_to_micros(usage.ru_utime)?.saturating_add(timeval_to_micros(usage.ru_stime)?);
    // SAFETY: `info` is zero-initialized and sized by `MACH_TASK_BASIC_INFO_COUNT`;
    // `mach_task_self()` returns the current task's send right. We copy `resident_size`
    // by value without creating a reference because `mach_task_basic_info` is packed(4).
    let rss_bytes = unsafe {
        let mut info: libc::mach_task_basic_info = std::mem::zeroed();
        let mut count = libc::MACH_TASK_BASIC_INFO_COUNT;
        #[allow(deprecated)]
        let task = libc::mach_task_self();
        let kr = libc::task_info(
            task,
            libc::MACH_TASK_BASIC_INFO,
            std::ptr::addr_of_mut!(info).cast::<libc::integer_t>(),
            &mut count,
        );
        if kr == libc::KERN_SUCCESS {
            info.resident_size
        } else {
            u64::try_from(usage.ru_maxrss).ok()?
        }
    };
    Some((cpu_us, rss_bytes))
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn process_sample() -> Option<(u64, u64)> {
    None
}

impl Render for DebugHud {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = window.is_visible();
        if !visible {
            self.on_hidden();
        } else {
            let now = Instant::now();
            if self
                .last_update
                .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(500))
            {
                self.last_update = Some(now);
                self.lines.clear();
                self.lines
                    .push(if self.started.elapsed() < Duration::from_secs(1) {
                        "Сбор кадров…".into()
                    } else {
                        frame_line(window.frame_samples(), now)
                    });
                if let Some(line) = self.process_line(now) {
                    self.lines.push(line);
                }
                if let Some(player) = self.player.upgrade() {
                    let app = player.read(cx);
                    let cap = match app.ui.settings.desktop_fps {
                        0 => "Без лимита".into(),
                        n => format!("Лимит {n}"),
                    };
                    let size = window.viewport_size();
                    let vsync = if app.ui.settings.desktop_vsync {
                        app.cached_display_hz.map_or_else(
                            || "VSync · Авто".to_owned(),
                            |hz| format!("VSync · {hz} Гц"),
                        )
                    } else {
                        "VSync · Выкл".to_owned()
                    };
                    self.lines.push(vsync);
                    self.lines.push(format!(
                        "{cap}   ·   {:.0} × {:.0} dp",
                        f32::from(size.width),
                        f32::from(size.height)
                    ));
                    let state = if app.ui.is_buffering {
                        "Загрузка"
                    } else if app.ui.is_playing {
                        "Играет"
                    } else {
                        "Пауза"
                    };
                    self.lines
                        .push(format!("{:?}   ·   {state}", app.layout_mode()));
                }
            }
            // Wake only the HUD on visible idle screens; hiding the window cancels the loop.
            if self.wake.is_none() {
                self.wake = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(510))
                        .await;
                    let _ = this.update(cx, |hud, cx| {
                        hud.wake = None;
                        cx.notify();
                    });
                }));
            }
        }
        div()
            .absolute()
            .right(px(18.))
            .top(px(82.))
            .w(px(236.))
            .rounded(px(14.))
            .bg(rgba(0x101116f2))
            .border_1()
            .border_color(rgba(0xffffff26))
            .p_3()
            .flex()
            .flex_col()
            .gap_1()
            .text_xs()
            .text_color(rgb(0xd0d1dc))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_color(rgb(0x89e6bf))
                    .child("NOCTUNE  /  DEBUG")
                    .child(
                        div()
                            .id("close-debug-hud")
                            .cursor_pointer()
                            .child("F8  ×")
                            .on_click(cx.listener(|hud, _, window, cx| {
                                if let Some(player) = hud.player.upgrade() {
                                    player.update(cx, |app, cx| app.toggle_debug_hud(window, cx));
                                }
                            })),
                    ),
            )
            .children(self.lines.iter().enumerate().map(|(i, line)| {
                div()
                    .when(i == 0, |d| {
                        d.text_base()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(0xffffff))
                    })
                    .child(line.clone())
            }))
    }
}

#[test]
fn debug_hud_shortcut_matches_f8_fn_f8_and_cmd_shift_f8() {
    let ks = |key: &str, control: bool, platform: bool, shift: bool, alt: bool, function: bool| {
        gpui::Keystroke {
            modifiers: gpui::Modifiers {
                control,
                platform,
                shift,
                alt,
                function,
            },
            key: key.to_string(),
            key_char: None,
        }
    };
    assert!(is_debug_hud_shortcut(&ks("f8", false, false, false, false, false)));
    assert!(is_debug_hud_shortcut(&ks("F8", false, false, false, false, true)));
    assert!(is_debug_hud_shortcut(&ks("f8", false, true, true, false, false)));
    assert!(is_debug_hud_shortcut(&ks("f8", true, false, true, false, false)));
    assert!(!is_debug_hud_shortcut(&ks("f8", false, false, false, true, false)));
    assert!(!is_debug_hud_shortcut(&ks("f8", false, true, false, false, false)));
    assert!(!is_debug_hud_shortcut(&ks("f8", false, false, true, false, false)));
    assert!(!is_debug_hud_shortcut(&ks("f7", false, false, false, false, false)));
}

#[test]
fn frame_window_excludes_old_submissions() {
    let now = Instant::now();
    let samples = (0..=100).rev().map(|n| now - Duration::from_millis(n * 10));
    assert_eq!(frame_line(samples, now), "100 FPS   ·   P95 10.0 мс");
    assert!(frame_line(std::iter::empty(), now).starts_with("0 FPS"));
}

#[test]
fn frame_line_handles_single_and_non_monotonic_samples() {
    let now = Instant::now();
    assert_eq!(
        frame_line(std::iter::once(now), now),
        "1 FPS   ·   мало кадров"
    );
    let reversed = [
        now - Duration::from_millis(10),
        now - Duration::from_millis(20),
    ];
    assert_eq!(
        frame_line(reversed.into_iter(), now),
        "2 FPS   ·   P95 0.0 мс"
    );
}

#[test]
fn compute_cpu_percent_handles_normal_and_edge_cases() {
    let pct = compute_cpu_percent(0, 1_000_000, Duration::from_secs(1), 8);
    assert_eq!(pct, Some(12.5));
    assert_eq!(compute_cpu_percent(100, 200, Duration::ZERO, 8), None);
    assert_eq!(
        compute_cpu_percent(100, 200, Duration::from_secs(1), 0),
        None
    );
    assert_eq!(
        compute_cpu_percent(500, 100, Duration::from_secs(1), 4),
        Some(0.0)
    );
}

#[test]
fn parse_proc_status_rss_bytes_parses_kib() {
    let sample = "Name:\tnoctune\nVmPeak:\t200000 kB\nVmRSS:\t  123456 kB\nThreads:\t8\n";
    assert_eq!(parse_proc_status_rss_bytes(sample), Some(123_456 * 1024));
    assert_eq!(parse_proc_status_rss_bytes("Name:\tnoctune\n"), None);
}

#[cfg(target_os = "linux")]
#[test]
fn linux_process_sample_returns_nonzero_rss() {
    let sample = process_sample();
    assert!(sample.is_some());
    assert!(sample.is_some_and(|(_, rss)| rss > 0));
}
