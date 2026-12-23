pub mod auth;
pub mod error;
pub mod gateway;
pub mod innertube;
#[cfg(feature = "native-js-solver")]
pub mod js_solver;
pub mod models;
pub mod resolver;
pub mod transport;

pub use auth::{
    BrowserCookieCandidate, BrowserKind, DetectedBrowser, ParsedYtAuth, YT_AUTH_QR_PREFIX,
    compact_yt_cookie_header, decode_yt_auth_qr_uri, detect_installed_browsers,
    encode_yt_auth_qr_uri, extract_browser_candidates, parse_flexible_yt_auth,
    parse_netscape_cookies_str,
};
pub use error::{Result, YtMusicError};
pub use gateway::{
    YT_GATEWAY_DEFAULT_PORT, YT_GATEWAY_HEADERS_HEADER, derive_yt_gateway_token, get_lan_addrs,
    is_allowed_yt_host, sanitize_upstream_headers, validate_yt_upstream_url,
    verify_gateway_bearer,
};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use gateway::{YtLanGatewayConfig, YtLanGatewayServer};
pub use innertube::{
    YtCookieAuth, YtEndpointConfig, YtMusicClient, YtSearchFilter, compute_sapisid_authorization,
    compute_sapisidhash, extract_lyrics_browse_id, extract_named_cookie,
    extract_sapisid_from_cookie, parse_account_menu, parse_home_shelves, parse_lyrics_response,
    parse_moods_and_genres, parse_playlist_id, sha1_hex,
};
pub use models::{
    InnerTubeClientKind, YtAccountInfo, YtAlbum, YtAlbumRef, YtArtistDetail, YtArtistRef,
    YtAudioFormat, YtHomeItem, YtHomeShelf, YtLikeStatus, YtLyrics, YtMoodGenreItem,
    YtMoodGenreSection, YtPlaylist, YtResolvedStream, YtSearchResults, YtTrack, YtTrackCategory,
};
pub use resolver::{
    ChainedYtStreamResolver, CookieRotatedCallback, NativeYtStreamResolver, YtResolverFuture,
    YtStreamResolver, merge_rotated_cookies, select_preferred_m4a, select_preferred_opus,
};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use resolver::YtDlpStreamResolver;
pub use transport::{
    DEFAULT_PROBE_TIMEOUT_MS, MAX_PROBE_TIMEOUT_MS, MIN_PROBE_TIMEOUT_MS, RoutedHttpRequest,
    UNREACHABLE_PEER_TTL, YtGatewayRouter, YtLanPeer, YtPeerKind, YtTransportConfig,
    YtTransportStatus, make_arc_router, mask_proxy_display, normalize_yt_proxy_url,
};
