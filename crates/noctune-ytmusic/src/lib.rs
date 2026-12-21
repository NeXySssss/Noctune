pub mod error;
pub mod gateway;
pub mod innertube;
pub mod models;
pub mod resolver;
pub mod transport;

pub use error::{Result, YtMusicError};
pub use gateway::{
    YT_GATEWAY_DEFAULT_PORT, YT_GATEWAY_HEADERS_HEADER, derive_yt_gateway_token, get_lan_addrs,
    is_allowed_yt_host, sanitize_upstream_headers, validate_yt_upstream_url,
    verify_gateway_bearer,
};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use gateway::{YtLanGatewayConfig, YtLanGatewayServer};
pub use innertube::{
    YtCookieAuth, YtEndpointConfig, YtMusicClient, YtSearchFilter, compute_sapisidhash,
    extract_sapisid_from_cookie, parse_playlist_id, sha1_hex,
};
pub use models::{
    InnerTubeClientKind, YtAlbum, YtAlbumRef, YtArtistDetail, YtArtistRef, YtAudioFormat,
    YtPlaylist, YtResolvedStream, YtSearchResults, YtTrack, YtTrackCategory,
};
pub use resolver::{
    ChainedYtStreamResolver, NativeYtStreamResolver, YtResolverFuture, YtStreamResolver,
    select_preferred_m4a, select_preferred_opus,
};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use resolver::YtDlpStreamResolver;
pub use transport::{
    DEFAULT_PROBE_TIMEOUT_MS, MAX_PROBE_TIMEOUT_MS, MIN_PROBE_TIMEOUT_MS, RoutedHttpRequest,
    UNREACHABLE_PEER_TTL, YtGatewayRouter, YtLanPeer, YtPeerKind, YtTransportConfig,
    YtTransportStatus, make_arc_router, mask_proxy_display, normalize_yt_proxy_url,
};
