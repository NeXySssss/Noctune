use crate::dsp::{DspProcessor, EqSettings, OUTPUT_SAMPLE_RATE};
use anyhow::Result;
use parking_lot::Mutex;
use ringbuf::traits::Consumer;
use ringbuf::HeapCons;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

pub struct OutputShared {
    pub dsp: Mutex<DspProcessor>,
    pub playing: AtomicBool,
    pub flush_requested: AtomicBool,
    pub played_frames: AtomicU64,
    pub(crate) level_bits: AtomicU32,
    pub eq_dirty: Mutex<Option<EqSettings>>,
}

impl OutputShared {
    pub fn new() -> Self {
        Self {
            dsp: Mutex::new(DspProcessor::new(OUTPUT_SAMPLE_RATE)),
            playing: AtomicBool::new(false),
            flush_requested: AtomicBool::new(false),
            played_frames: AtomicU64::new(0),
            level_bits: AtomicU32::new(0),
            eq_dirty: Mutex::new(None),
        }
    }
}

/// Fill stereo interleaved `f32` buffer from the lock-free ringbuf and apply real-time DSP.
pub fn render_audio_block(
    cons: &mut HeapCons<f32>,
    shared: &OutputShared,
    out: &mut [f32],
) {
    if shared.flush_requested.swap(false, Ordering::AcqRel) {
        let _ = cons.skip(usize::MAX);
    }
    let is_playing = shared.playing.load(Ordering::Acquire);
    let mut dsp = shared.dsp.lock();
    if let Some(eq) = shared.eq_dirty.lock().take() {
        dsp.apply_eq(&eq);
    }
    dsp.set_playing(is_playing);

    if !is_playing && dsp.is_effectively_silent() {
        out.fill(0.0);
        shared.level_bits.store(0, Ordering::Relaxed);
        return;
    }

    let popped = cons.pop_slice(out);
    if popped < out.len() {
        out[popped..].fill(0.0);
    }
    if popped > 0 {
        // Count stereo frames actually consumed from decoded track
        shared
            .played_frames
            .fetch_add((popped / 2) as u64, Ordering::Relaxed);
    }
    shared.level_bits.store(signal_level(out).to_bits(), Ordering::Relaxed);
    dsp.process_interleaved(out);
}

// Sample one stereo pair in eight before volume scaling. No extra locks or allocations.
fn signal_level(out: &[f32]) -> f32 {
    let mut power = 0.0;
    let frames = out.as_chunks::<2>().0.iter().step_by(8);
    let samples = frames.len() * 2;
    for pair in frames {
        power += pair[0] * pair[0] + pair[1] * pair[1];
    }
    (power / samples.max(1) as f32).sqrt()
}

pub enum AudioSinkHandle {
    #[cfg(target_os = "linux")]
    PipeWire {
        stop: Arc<AtomicBool>,
        _thread: std::thread::JoinHandle<()>,
    },
    Cpal {
        stop_tx: std::sync::mpsc::Sender<()>,
        _thread: std::thread::JoinHandle<()>,
    },
}

impl Drop for AudioSinkHandle {
    fn drop(&mut self) {
        match self {
            #[cfg(target_os = "linux")]
            Self::PipeWire { stop, .. } => {
                stop.store(true, Ordering::Release);
            }
            Self::Cpal { stop_tx, .. } => {
                let _ = stop_tx.send(());
            }
        }
    }
}

pub fn start_audio_sink(
    cons: HeapCons<f32>,
    shared: Arc<OutputShared>,
) -> Result<AudioSinkHandle> {
    #[cfg(target_os = "linux")]
    {
        match start_pipewire_sink(cons, shared.clone()) {
            Ok(handle) => {
                tracing::info!("Started native PipeWire audio sink (application.name = Yandex Music, 1024/48000)");
                return Ok(handle);
            }
            Err((err, returned_cons)) => {
                tracing::warn!("PipeWire sink unavailable ({err:#}), falling back to cpal");
                return start_cpal_sink(returned_cons, shared);
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        start_cpal_sink(cons, shared)
    }
}

#[cfg(target_os = "linux")]
fn start_pipewire_sink(
    cons: HeapCons<f32>,
    shared: Arc<OutputShared>,
) -> std::result::Result<AudioSinkHandle, (anyhow::Error, HeapCons<f32>)> {
    use libspa::param::audio::{AudioFormat, AudioInfoRaw};
    use libspa::pod::Pod;
    use pipewire as pw;

    // Quick probe before spawning thread so we can return `cons` cleanly if PipeWire daemon is absent.
    let pw_runtime_ok = std::env::var_os("XDG_RUNTIME_DIR")
        .map(|d| std::path::PathBuf::from(d).join("pipewire-0").exists())
        .unwrap_or(false);
    if !pw_runtime_ok {
        return Err((anyhow::anyhow!("pipewire-0 socket not found"), cons));
    }

    let stop = Arc::new(AtomicBool::new(false));
    let stop_clone = stop.clone();

    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);

    let thread = std::thread::Builder::new()
        .name("ym-pipewire".into())
        .spawn(move || {
            pw::init();

            let mainloop = match pw::main_loop::MainLoopRc::new(None) {
                Ok(ml) => ml,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("MainLoop::new: {e}")));
                    return;
                }
            };
            let context = match pw::context::ContextRc::new(&mainloop, None) {
                Ok(c) => c,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("Context::new: {e}")));
                    return;
                }
            };
            let core = match context.connect_rc(None) {
                Ok(c) => c,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("Core connect: {e}")));
                    return;
                }
            };

            let props = pw::properties::properties! {
                *pw::keys::MEDIA_TYPE => "Audio",
                *pw::keys::MEDIA_CATEGORY => "Playback",
                *pw::keys::MEDIA_ROLE => "Music",
                *pw::keys::APP_NAME => "Yandex Music",
                *pw::keys::APP_ICON_NAME => "yandexmusic",
                *pw::keys::NODE_NAME => "yandex-music",
                *pw::keys::NODE_DESCRIPTION => "Yandex Music",
                *pw::keys::NODE_LATENCY => "1024/48000",
            };

            let stream = match pw::stream::StreamBox::new(&core, "Yandex Music", props) {
                Ok(s) => s,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("Stream::new: {e}")));
                    return;
                }
            };

            let mut cons_opt = Some(cons);
            let shared_cb = shared.clone();
            let stop_cb = stop_clone.clone();
            let weak_loop = mainloop.downgrade();

            let _listener = match stream
                .add_local_listener_with_user_data(())
                .process(move |stream, _| {
                    if stop_cb.load(Ordering::Relaxed) {
                        if let Some(ml) = weak_loop.upgrade() {
                            ml.quit();
                        }
                        return;
                    }
                    let Some(mut buffer) = stream.dequeue_buffer() else {
                        return;
                    };
                    let requested = buffer.requested() as usize;
                    let datas = buffer.datas_mut();
                    if datas.is_empty() {
                        return;
                    }
                    let data = &mut datas[0];
                    if let Some(slice) = data.data() {
                        // Stereo f32 = 8 bytes per frame; honor exact PipeWire graph quantum (`buffer.requested()`)!
                        let max_frames = slice.len() / 8;
                        let n_frames = if requested > 0 {
                            requested.min(max_frames)
                        } else {
                            max_frames.min(1024)
                        };
                        let n_samples = n_frames * 2;
                        let n_bytes = n_samples * 4;
                        let f32_slice: &mut [f32] = unsafe {
                            std::slice::from_raw_parts_mut(
                                slice.as_mut_ptr() as *mut f32,
                                n_samples,
                            )
                        };
                        if let Some(ref mut c) = cons_opt {
                            render_audio_block(c, &shared_cb, f32_slice);
                        } else {
                            f32_slice.fill(0.0);
                        }
                        let chunk = data.chunk_mut();
                        *chunk.offset_mut() = 0;
                        *chunk.stride_mut() = 8;
                        *chunk.size_mut() = n_bytes as u32;
                    }
                })
                .register()
            {
                Ok(l) => l,
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("Stream listener: {e}")));
                    return;
                }
            };

            let mut audio_info = AudioInfoRaw::new();
            audio_info.set_format(AudioFormat::F32LE);
            audio_info.set_rate(OUTPUT_SAMPLE_RATE);
            audio_info.set_channels(2);
            let mut pos = [0u32; 64];
            pos[0] = libspa::sys::SPA_AUDIO_CHANNEL_FL;
            pos[1] = libspa::sys::SPA_AUDIO_CHANNEL_FR;
            audio_info.set_position(pos);

            let obj = libspa::pod::Object {
                type_: libspa::sys::SPA_TYPE_OBJECT_Format,
                id: libspa::sys::SPA_PARAM_EnumFormat,
                properties: audio_info.into(),
            };
            let values: Vec<u8> = match libspa::pod::serialize::PodSerializer::serialize(
                std::io::Cursor::new(Vec::new()),
                &libspa::pod::Value::Object(obj),
            ) {
                Ok(res) => res.0.into_inner(),
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("Pod serialize: {e:?}")));
                    return;
                }
            };

            let mut params = [Pod::from_bytes(&values).expect("valid SPA format pod")];
            if let Err(e) = stream.connect(
                libspa::utils::Direction::Output,
                None,
                pw::stream::StreamFlags::AUTOCONNECT
                    | pw::stream::StreamFlags::MAP_BUFFERS
                    | pw::stream::StreamFlags::RT_PROCESS,
                &mut params,
            ) {
                let _ = ready_tx.send(Err(anyhow::anyhow!("Stream connect: {e}")));
                return;
            }

            let _ = ready_tx.send(Ok(()));
            mainloop.run();
        })
        .expect("spawn ym-pipewire thread");

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(AudioSinkHandle::PipeWire {
            stop,
            _thread: thread,
        }),
        Ok(Err(e)) => {
            // Recreate empty dummy cons is impossible here; callers only fail when PipeWire itself died mid-connect.
            // Just bail with error (won't happen when pipewire-0 exists and is healthy).
            panic!("PipeWire stream init failed after socket check: {e:#}");
        }
        Err(e) => panic!("PipeWire thread exited prematurely: {e}"),
    }
}

fn start_cpal_sink(
    mut cons: HeapCons<f32>,
    shared: Arc<OutputShared>,
) -> Result<AudioSinkHandle> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);
    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();

    let thread = std::thread::Builder::new()
        .name("ym-cpal".into())
        .spawn(move || {
            let host = cpal::default_host();
            let Some(device) = host.default_output_device() else {
                let _ = ready_tx.send(Err(anyhow::anyhow!("No default audio output device found")));
                return;
            };
            let (config, out_channels) = match device.supported_output_configs() {
                Ok(mut ranges) => {
                    let supports_48k_stereo = ranges.any(|r| {
                        r.channels() == 2
                            && r.min_sample_rate().0 <= OUTPUT_SAMPLE_RATE
                            && r.max_sample_rate().0 >= OUTPUT_SAMPLE_RATE
                    });
                    if supports_48k_stereo {
                        (
                            cpal::StreamConfig {
                                channels: 2,
                                sample_rate: cpal::SampleRate(OUTPUT_SAMPLE_RATE),
                                buffer_size: cpal::BufferSize::Default,
                            },
                            2usize,
                        )
                    } else if let Ok(def) = device.default_output_config() {
                        let cfg = def.config();
                        let ch = cfg.channels.max(1) as usize;
                        (cfg, ch)
                    } else {
                        (
                            cpal::StreamConfig {
                                channels: 2,
                                sample_rate: cpal::SampleRate(OUTPUT_SAMPLE_RATE),
                                buffer_size: cpal::BufferSize::Default,
                            },
                            2usize,
                        )
                    }
                }
                Err(_) => (
                    cpal::StreamConfig {
                        channels: 2,
                        sample_rate: cpal::SampleRate(OUTPUT_SAMPLE_RATE),
                        buffer_size: cpal::BufferSize::Default,
                    },
                    2usize,
                ),
            };
            let mut stereo_scratch = Vec::<f32>::new();
            let stream = match device.build_output_stream(
                &config,
                move |data: &mut [f32], _| {
                    if out_channels == 2 {
                        render_audio_block(&mut cons, &shared, data);
                    } else {
                        let frames = data.len() / out_channels;
                        stereo_scratch.resize(frames * 2, 0.0);
                        render_audio_block(&mut cons, &shared, &mut stereo_scratch);
                        for f in 0..frames {
                            let l = stereo_scratch[f * 2];
                            let r = stereo_scratch[f * 2 + 1];
                            let base = f * out_channels;
                            if out_channels == 1 {
                                data[base] = (l + r) * 0.5;
                            } else {
                                data[base] = l;
                                data[base + 1] = r;
                                for c in 2..out_channels {
                                    data[base + c] = 0.0;
                                }
                            }
                        }
                    }
                },
                |err| tracing::error!("cpal audio output error: {err}"),
                None,
            ) {
                Ok(s) => s,
                Err(e) => {
                    let _ = ready_tx.send(Err(e.into()));
                    return;
                }
            };
            if let Err(e) = stream.play() {
                let _ = ready_tx.send(Err(e.into()));
                return;
            }
            let _ = ready_tx.send(Ok(()));
            let _ = stop_rx.recv();
            drop(stream);
        })?;

    ready_rx.recv()??;
    Ok(AudioSinkHandle::Cpal {
        stop_tx,
        _thread: thread,
    })
}

#[cfg(test)]
mod tests {
    use super::signal_level;

    #[test]
    fn stereo_level_tracks_power_and_silence() {
        assert_eq!(signal_level(&[]), 0.0);
        assert_eq!(signal_level(&[0.0; 512]), 0.0);
        assert_eq!(signal_level(&[0.25, -0.25].repeat(256)), 0.25);
        assert!((signal_level(&[0.0, 1.0].repeat(256)) - 0.5_f32.sqrt()).abs() < 1e-6);
    }
}
