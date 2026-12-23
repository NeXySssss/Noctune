pub mod auth;
pub mod config;
pub mod daemon;
pub mod pair;

pub use auth::{LoginMethod, login, login_with_token, read_saved_auth, render_qr_terminal};
pub use config::{
    DEFAULT_CACHE_MB, DEFAULT_IDLE_RELEASE_SECS, DEFAULT_MAX_VOLUME_PCT, DEFAULT_SPEAKER_NAME,
    DEFAULT_VOLUME_PCT, DEFAULT_YT_LAN_GATEWAY_PORT, ResolvedRunConfig, RunCliOverrides,
    SpeakerPaths, SpeakerProviderMode, SpeakerQuality, SpeakerRelayMode, SpeakerTomlConfig,
    SpeakerUncensorMode, normalize_optional_yt_proxy,
};
pub use daemon::{
    IdleReleaseTracker, ShutdownListener, SpeakerDaemon, SpeakerDaemonOptions,
    wait_for_shutdown_signal,
};
pub use pair::{
    PairOptions, PairOutcome, PairSource, SpeakerStatus, pair_speaker, speaker_status,
    unpair_speaker,
};
