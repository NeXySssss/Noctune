use aes::cipher::{KeyIvInit, StreamCipher, StreamCipherSeek};
use base64::Engine;
use hmac::{Hmac, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;
type Aes128Ctr = ctr::Ctr128BE<aes::Aes128>;

pub const APP_VERSION: &str = "5.128.0";

pub fn client_header() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "YandexMusicDesktopAppWindows/5.128.0"
    }
    #[cfg(target_os = "macos")]
    {
        "YandexMusicDesktopAppDarwin/5.128.0"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        "YandexMusicDesktopAppLinux/5.128.0"
    }
}

pub fn secret_key() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "kzqU4XhfCaY6B6JTHODeq5"
    }
    #[cfg(target_os = "macos")]
    {
        "uz0zSpaYCLmgk6C7YLdo5F"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        "uVNvVMAvdrvjtwN0VlhEt2"
    }
}

/// Sign `get-file-info` query parameters:
/// `base64(HMAC_SHA256(secretKey, "{ts}{trackId}{quality}{codecs_no_commas}{transport}"))` without trailing `=`
pub fn sign_get_file_info(
    ts: i64,
    track_id: &str,
    quality: &str,
    codecs: &[&str],
    transport: &str,
) -> String {
    let mut data = String::with_capacity(96);
    data.push_str(&ts.to_string());
    data.push_str(track_id);
    data.push_str(quality);
    for c in codecs {
        data.push_str(c);
    }
    data.push_str(transport);

    let mut mac = HmacSha256::new_from_slice(secret_key().as_bytes())
        .expect("HMAC accepts any key length");
    mac.update(data.as_bytes());
    let b64 = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
    b64.strip_suffix('=').unwrap_or(&b64).to_string()
}

/// Sign `tracks/{trackId}/lyrics`:
/// `base64(HMAC_SHA256(secretKey, "{trackId}{ts}"))` (keeps trailing `=`)
pub fn sign_lyrics(track_id: &str, ts: i64) -> String {
    let data = format!("{track_id}{ts}");
    let mut mac = HmacSha256::new_from_slice(secret_key().as_bytes())
        .expect("HMAC accepts any key length");
    mac.update(data.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
}

/// Decrypt an arbitrary slice of an `encraw` audio stream starting at `byte_offset`.
/// Yandex Music `encraw` uses AES-128-CTR with IV = 0 and a 128-bit big-endian block counter.
pub fn decrypt_encraw_in_place(key_bytes: &[u8; 16], byte_offset: u64, buf: &mut [u8]) {
    let iv = [0u8; 16];
    let mut cipher = Aes128Ctr::new(key_bytes.into(), (&iv).into());
    cipher.seek(byte_offset);
    cipher.apply_keystream(buf);
}

pub fn decode_hex_key(key_hex: &str) -> anyhow::Result<[u8; 16]> {
    let bytes = hex::decode(key_hex.trim())?;
    if bytes.len() != 16 {
        anyhow::bail!("Expected 16-byte AES-128 key, got {} bytes", bytes.len());
    }
    let mut arr = [0u8; 16];
    arr.copy_from_slice(&bytes);
    Ok(arr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ctr_random_access_matches_linear() {
        let key = [0x42u8; 16];
        let mut full = vec![0xAAu8; 4096];
        decrypt_encraw_in_place(&key, 0, &mut full);

        let mut slice = vec![0xAAu8; 513];
        decrypt_encraw_in_place(&key, 1003, &mut slice);
        assert_eq!(&full[1003..1003 + 513], &slice[..]);
    }
}
