pub mod connect;
pub mod connect_vault;
pub mod palette;
pub mod settings;
pub mod store;

pub use connect::{
    connect_config_path, load_connect_config, normalize_relay_http_base, normalize_relay_ws_url,
    relay_health_url, relay_pair_url, relay_resolve_url, save_connect_config, ConnectConfig,
    ConnectRelayMode, DEFAULT_COORDINATOR_URL, OFFICIAL_UNAVAILABLE_ERROR_RU,
};
pub use connect_vault::{
    clear_connect_secrets, connect_secrets_path, derive_room_secret_from_sync,
    load_connect_secrets, load_connect_secrets_from_path, load_or_init_connect_secrets,
    load_or_init_connect_secrets_at, save_connect_secrets, save_connect_secrets_to_path,
    set_connect_vault_hooks, ConnectSecretsBlob, ConnectVaultCipher, StoredDeviceIdentity,
    StoredGroupKey,
};
pub use settings::{
    cache_dir, config_dir, data_dir, default_local_audio_dir, format_jam_pairing_uri,
    is_youtube_media_host, parse_jam_pairing_input, set_local_audio_root, set_storage_root,
    AppSettings, CloudSyncBackend, CloudSyncConfig, GlassMaterialMode, LayoutMode, LibraryFolder,
    ModulesConfig, MusicProviderMode, NoctuneBackup, PlaybackSession, RepeatMode, TrackBookmark,
    WavePreset, WavePresetDraft, YouTubeMusicSettings,
};
pub use store::{
    canonical_artist_key, fnv1a_64_nonzero, is_canonical_track_match, normalize_match_text,
    CacheStore,
    CanonicalLinkKind, CanonicalTrackLink, HybridPlaylistRecord, OfflineEntry, PlayEventRecord,
};
