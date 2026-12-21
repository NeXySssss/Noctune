use thiserror::Error;

pub type Result<T> = std::result::Result<T, YtMusicError>;

#[derive(Debug, Error)]
pub enum YtMusicError {
    #[error("Invalid YouTube proxy URL: {0}")]
    InvalidProxyUrl(String),

    #[error("YouTube transport unavailable: {0}")]
    TransportUnavailable(String),

    #[error("Forbidden YouTube gateway target host: {0}")]
    ForbiddenHost(String),

    #[error("Unauthorized YouTube LAN gateway request: {0}")]
    Unauthorized(String),

    #[error("YouTube Music rate limited: {0}")]
    RateLimited(String),

    #[error("YouTube Music resource not found: {0}")]
    NotFound(String),

    #[error("YouTube stream extraction failed: {0}")]
    StreamExtractionFailed(String),

    #[error("InnerTube API error: {0}")]
    InnerTubeError(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
}
