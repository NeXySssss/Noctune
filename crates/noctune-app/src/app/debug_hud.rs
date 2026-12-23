use super::*;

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
                #[cfg(windows)]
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
    #[cfg(windows)]
    previous_cpu: Option<(Instant, u64)>,
}

fn frame_line(samples: impl Iterator<Item = Instant>, now: Instant) -> String {
    let times: Vec<_> = samples
        .filter(|t| now.saturating_duration_since(*t) < Duration::from_secs(1))
        .collect();
    let mut gaps: Vec<_> = times.windows(2).map(|p| p[1] - p[0]).collect();
    if gaps.is_empty() {
        return format!("{} FPS   ·   мало кадров", times.len());
    }
    gaps.sort_unstable();
    let p95 = gaps[(gaps.len() * 95).div_ceil(100) - 1].as_secs_f64() * 1000.;
    format!("{} FPS   ·   P95 {:.1} мс", times.len(), p95)
}

#[cfg(windows)]
impl DebugHud {
    fn process_line(&mut self, now: Instant) -> Option<String> {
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
        let total = ticks(kernel) + ticks(user);
        let cpu = match self.previous_cpu.replace((now, total)) {
            Some((time, last)) if now > time => {
                let cores = std::thread::available_parallelism().ok()?.get() as f64;
                let percent = total.saturating_sub(last) as f64
                    / 100_000.
                    / now.duration_since(time).as_secs_f64()
                    / cores;
                format!("{percent:.2}%")
            }
            _ => "…".into(),
        };
        Some(format!(
            "CPU {cpu}   ·   RAM {} МБ",
            memory.WorkingSetSize / 1_048_576
        ))
    }
}

impl Render for DebugHud {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            #[cfg(windows)]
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
                #[cfg(windows)]
                self.lines.push(if app.ui.settings.desktop_vsync {
                    app.display_clock.hz.map_or_else(
                        || "VSync · Авто".to_owned(),
                        |hz| format!("VSync · {hz} Гц"),
                    )
                } else {
                    "VSync · Выкл".to_owned()
                });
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
        // Wake only the HUD on idle screens. The next render arms another tick,
        // so hiding the window also stops this timer loop.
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
fn frame_window_excludes_old_submissions() {
    let now = Instant::now();
    let samples = (0..=100).rev().map(|n| now - Duration::from_millis(n * 10));
    assert_eq!(frame_line(samples, now), "100 FPS   ·   P95 10.0 мс");
    assert!(frame_line(std::iter::empty(), now).starts_with("0 FPS"));
}
