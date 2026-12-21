pub mod dj;
pub mod dsp;
pub mod engine;
pub mod neural_dj;
pub mod sink;
pub mod source;

pub use dj::{
    analyze_track_media, camelot_distance, compute_beatmatch_ratio, dj_transition_cost,
    is_bpm_compatible, pick_auto_club_style, plan_dj_mix_order, DjConfig, DjSetMode,
    DjTransitionStyle, TrackDjAnalysis,
};
pub use dsp::{
    r128_gain, studio_gain, EqSettings, EQ_BANDS_COUNT, EQ_BANDS_HZ, EQ_BAND_LABELS,
    OUTPUT_SAMPLE_RATE,
};
pub use engine::{
    AudioCommand, AudioEngine, AudioEngineOptions, AudioTelemetry, PlayTrackRequest,
    PreRenderedTransition, SpeedPitchProcessor, MAX_PITCH_SEMITONES, MAX_PLAYBACK_SPEED,
    MIN_PITCH_SEMITONES, MIN_PLAYBACK_SPEED,
};
pub use neural_dj::{
    ensure_neural_model_ready, find_sample_accurate_splice_lag, is_neural_dj_allowed_on_host,
    is_neural_model_ready, read_transition_file, render_neural_transition, run_neural_worker_cli,
    system_memory_mib, trim_process_heap, write_transition_file, NeuralTransitionInput,
    NeuralWorkerJob,
};
#[cfg(target_os = "ios")]
pub use sink::ios_output::{set_ios_audio_interrupt_hook, IosAudioEvent};
pub use sink::{
    list_output_devices, AudioBeatSnapshot, AudioOutputDevice, BeatTracker, SpectrumAnalyzer,
    SPECTRUM_BANDS,
};
pub use source::{
    estimated_bandwidth_bps, had_recent_network_issue, record_network_issue,
    record_network_sample, TrackMediaInput,
};
