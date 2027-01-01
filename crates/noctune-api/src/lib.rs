pub mod auth;
pub mod client;
pub mod crypto;
pub mod models;
pub mod ynison;

/// Installs the process-level `rustls` `ring` `CryptoProvider` if none is registered yet.
/// Idempotent and safe to call from any entry point (desktop, speaker, mobile, tests).
pub fn init_tls_crypto_provider() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}

pub use auth::{
    auto_discover_token, clear_auth, default_device_name, discover_external_token,
    encode_qr_matrix, exchange_x_token_for_music_token, load_saved_auth, oauth_authorize_url,
    parse_token_input, poll_device_token, poll_magic_qr, refresh_oauth_token, request_device_code,
    revoke_oauth_token, save_auth, set_auth_root, stable_device_id, start_magic_qr,
    DeviceCodeResponse, DevicePollResult, MagicQrPollResult, MagicQrSession, OAuthTokenResponse,
    StoredAuth,
};
pub use client::{parse_lrc, NoctuneApiClient};
pub use crypto::{decode_hex_key, decrypt_encraw_in_place};
pub use models::*;
pub use ynison::{YnisonClient, YnisonSnapshot};
