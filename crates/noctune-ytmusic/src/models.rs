use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InnerTubeClientKind {
    #[default]
    WebRemix,
    AndroidVr,
    Ios,
    Tv,
}

impl InnerTubeClientKind {
    pub const fn client_name(self) -> &'static str {
        match self {
            Self::WebRemix => "WEB_REMIX",
            Self::AndroidVr => "ANDROID_VR",
            Self::Ios => "IOS",
            Self::Tv => "TVHTML5",
        }
    }

    pub const fn client_id_header(self) -> &'static str {
        match self {
            Self::WebRemix => "67",
            Self::AndroidVr => "28",
            Self::Ios => "5",
            Self::Tv => "7",
        }
    }

    pub const fn client_version(self) -> &'static str {
        match self {
            Self::WebRemix => "1.20261222.01.00",
            Self::AndroidVr => "1.65.10",
            Self::Ios => "21.26.4",
            Self::Tv => "5.20260707",
        }
    }

    pub const fn user_agent(self) -> &'static str {
        match self {
            Self::WebRemix => {
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36"
            }
            Self::AndroidVr => {
                "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip"
            }
            Self::Ios => {
                "com.google.ios.youtube/21.26.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)"
            }
            Self::Tv => {
                "Mozilla/5.0 (ChromiumStylePlatform) Cobalt/Version"
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum YtTrackCategory {
    #[default]
    Song,
    Video,
    Live,
    Remix,
    Slowed,
    Acoustic,
    Other,
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric()
}

fn contains_word_phrase(haystack: &str, phrase: &str) -> bool {
    if phrase.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(rel) = haystack.get(start..).and_then(|s| s.find(phrase)) {
        let abs = start + rel;
        let end = abs + phrase.len();
        let before_ok = haystack
            .get(..abs)
            .and_then(|s| s.chars().next_back())
            .is_none_or(|c| !is_word_char(c));
        let after_ok = haystack
            .get(end..)
            .and_then(|s| s.chars().next())
            .is_none_or(|c| !is_word_char(c));
        if before_ok && after_ok {
            return true;
        }
        let step = haystack
            .get(abs..)
            .and_then(|s| s.chars().next())
            .map_or(1, char::len_utf8);
        start = abs + step;
    }
    false
}

fn contains_word_prefix(haystack: &str, prefix: &str) -> bool {
    if prefix.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(rel) = haystack.get(start..).and_then(|s| s.find(prefix)) {
        let abs = start + rel;
        let before_ok = haystack
            .get(..abs)
            .and_then(|s| s.chars().next_back())
            .is_none_or(|c| !is_word_char(c));
        if before_ok {
            return true;
        }
        let step = haystack
            .get(abs..)
            .and_then(|s| s.chars().next())
            .map_or(1, char::len_utf8);
        start = abs + step;
    }
    false
}

fn extract_version_tags(lower: &str) -> Vec<&str> {
    let mut tags = Vec::new();
    let mut open_idx: Option<(usize, char)> = None;
    for (idx, ch) in lower.char_indices() {
        match (open_idx, ch) {
            (None, '(') => open_idx = Some((idx + ch.len_utf8(), ')')),
            (None, '[') => open_idx = Some((idx + ch.len_utf8(), ']')),
            (Some((start, close)), c) if c == close => {
                if let Some(seg) = lower.get(start..idx) {
                    let trimmed = seg.trim();
                    if !trimmed.is_empty() {
                        tags.push(trimmed);
                    }
                }
                open_idx = None;
            }
            _ => {}
        }
    }
    for sep in [" - ", " – ", " — ", " | ", " / "] {
        let mut parts = lower.split(sep);
        let _ = parts.next();
        for seg in parts {
            let trimmed = seg.trim();
            if !trimmed.is_empty() {
                tags.push(trimmed);
            }
        }
    }
    tags
}

impl YtTrackCategory {
    pub fn classify(title: &str, is_video_section: bool) -> Self {
        let lower = title.to_lowercase();
        let tags = extract_version_tags(&lower);
        if contains_word_phrase(&lower, "slowed")
            || contains_word_phrase(&lower, "reverb")
            || contains_word_phrase(&lower, "nightcore")
            || contains_word_phrase(&lower, "sped up")
        {
            Self::Slowed
        } else if contains_word_phrase(&lower, "remix")
            || contains_word_phrase(&lower, "bootleg")
            || contains_word_phrase(&lower, "club mix")
            || tags.iter().any(|t| contains_word_phrase(t, "flip"))
        {
            Self::Remix
        } else if contains_word_phrase(&lower, "acoustic")
            || contains_word_phrase(&lower, "unplugged")
            || contains_word_prefix(&lower, "акустик")
        {
            Self::Acoustic
        } else if contains_word_prefix(&lower, "концерт")
            || contains_word_phrase(&lower, "live at")
            || contains_word_phrase(&lower, "live from")
            || contains_word_phrase(&lower, "live in")
            || contains_word_phrase(&lower, "live on")
            || contains_word_phrase(&lower, "live version")
            || contains_word_phrase(&lower, "live performance")
            || contains_word_phrase(&lower, "live session")
            || contains_word_phrase(&lower, "live recording")
            || tags
                .iter()
                .any(|t| contains_word_phrase(t, "live") || contains_word_phrase(t, "session"))
        {
            Self::Live
        } else if is_video_section
            || contains_word_phrase(&lower, "official video")
            || contains_word_phrase(&lower, "music video")
            || contains_word_phrase(&lower, "official mv")
        {
            Self::Video
        } else {
            Self::Song
        }
    }

    pub const fn label_ru(self) -> &'static str {
        match self {
            Self::Song => "Трек",
            Self::Video => "Видео / Клип",
            Self::Live => "Live",
            Self::Remix => "Ремикс",
            Self::Slowed => "Slowed / Sped Up",
            Self::Acoustic => "Акустика",
            Self::Other => "Версия",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct YtArtistRef {
    pub browse_id: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct YtAlbumRef {
    pub browse_id: Option<String>,
    pub title: String,
    pub year: Option<i32>,
    pub album_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct YtTrack {
    pub video_id: String,
    pub title: String,
    pub artists: Vec<YtArtistRef>,
    pub album: Option<YtAlbumRef>,
    pub duration_secs: Option<u64>,
    pub cover_url: Option<String>,
    pub is_explicit: bool,
    pub category: YtTrackCategory,
    pub views_text: Option<String>,
}

impl YtTrack {
    pub fn artist_names(&self) -> String {
        if self.artists.is_empty() {
            "Неизвестный исполнитель".to_string()
        } else {
            self.artists
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct YtAlbum {
    pub browse_id: String,
    pub title: String,
    pub artists: Vec<YtArtistRef>,
    pub year: Option<i32>,
    pub album_type: Option<String>,
    pub cover_url: Option<String>,
    pub tracks: Vec<YtTrack>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct YtArtistDetail {
    pub browse_id: String,
    pub name: String,
    pub cover_url: Option<String>,
    pub subscribers: Option<String>,
    pub top_tracks: Vec<YtTrack>,
    pub albums: Vec<YtAlbum>,
    pub singles: Vec<YtAlbum>,
    #[serde(default)]
    pub similar_artists: Vec<YtArtistDetail>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct YtPlaylist {
    pub playlist_id: String,
    pub browse_id: String,
    pub title: String,
    pub author: Option<String>,
    pub cover_url: Option<String>,
    pub tracks: Vec<YtTrack>,
    pub continuation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct YtSearchResults {
    pub tracks: Vec<YtTrack>,
    pub videos: Vec<YtTrack>,
    pub albums: Vec<YtAlbum>,
    pub artists: Vec<YtArtistDetail>,
    pub playlists: Vec<YtPlaylist>,
    #[serde(default)]
    pub continuation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct YtAudioFormat {
    pub itag: u32,
    pub url: String,
    /// Optional instant-start head URL (`adPlaybackContext.pyv = true`) valid for bytes `0..1 MiB`
    /// (`Chunks 0..7`, ~65s of 128 kbps AAC) when the primary `url` (`pyv = false`, full `0..EOF`)
    /// is gated behind a transient ~2.5s server-side pre-roll ad HTTP 403 window on non-Premium accounts.
    #[serde(default)]
    pub head_url: Option<String>,
    pub mime_type: String,
    pub codec: String,
    pub container: String,
    pub bitrate_bps: u32,
    pub sample_rate_hz: Option<u32>,
    pub content_length: Option<u64>,
    pub expires_at_unix: i64,
    pub loudness_db: Option<f32>,
    pub client_used: InnerTubeClientKind,
    pub user_agent: String,
}

impl YtAudioFormat {
    /// Convert YouTube's `audioConfig.loudnessDb` (relative to -14 LUFS) to R128 integrated LUFS.
    pub fn r128_lufs(&self) -> Option<f32> {
        self.loudness_db.map(|db| (-14.0 + db).clamp(-40.0, 0.0))
    }

    pub fn is_opus(&self) -> bool {
        self.codec.eq_ignore_ascii_case("opus")
    }

    pub fn is_aac_m4a(&self) -> bool {
        self.codec.eq_ignore_ascii_case("aac")
            || self.container.eq_ignore_ascii_case("m4a")
            || self.container.eq_ignore_ascii_case("mp4")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct YtAccountInfo {
    pub name: String,
    pub handle: Option<String>,
    pub avatar_url: Option<String>,
    pub is_premium: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum YtHomeItem {
    Track(YtTrack),
    Album(YtAlbum),
    Playlist(YtPlaylist),
    Artist(YtArtistDetail),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct YtHomeShelf {
    pub title: String,
    pub items: Vec<YtHomeItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct YtMoodGenreItem {
    pub title: String,
    pub browse_id: String,
    pub params: String,
    /// Optional hex color derived from YouTube's `leftStripeColor` (e.g. `"#FFB300"`).
    pub color_hex: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct YtMoodGenreSection {
    pub title: String,
    pub items: Vec<YtMoodGenreItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct YtLyrics {
    pub text: String,
    pub source: Option<String>,
    /// Timed lyrics lines as `(start_time_ms, text)` when provided by `musicTimedLyricsRenderer`.
    #[serde(default)]
    pub timed_lines: Vec<(u64, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YtLikeStatus {
    Like,
    Dislike,
    Indifferent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct YtResolvedStream {
    pub video_id: String,
    pub formats: Vec<YtAudioFormat>,
    pub preferred_opus: Option<YtAudioFormat>,
    pub preferred_m4a: Option<YtAudioFormat>,
    pub loudness_db: Option<f32>,
    pub duration_secs: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_category_avoids_studio_title_false_positives() {
        for title in [
            "Stayin' Alive",
            "Live Forever",
            "Live Forever - Remastered 2009",
            "Deliver",
            "Obsession",
            "Confession",
            "Flipside",
            "Session 32",
            "Flip-Flop",
        ] {
            assert_eq!(
                YtTrackCategory::classify(title, false),
                YtTrackCategory::Song,
                "expected Song for {title:?}"
            );
        }
    }

    #[test]
    fn track_category_matches_release_tags_and_editions() {
        assert_eq!(
            YtTrackCategory::classify("Creep (Live)", false),
            YtTrackCategory::Live
        );
        assert_eq!(
            YtTrackCategory::classify("Nutshell [Live]", false),
            YtTrackCategory::Live
        );
        assert_eq!(
            YtTrackCategory::classify("Hotel California - Live", false),
            YtTrackCategory::Live
        );
        assert_eq!(
            YtTrackCategory::classify("Live at Pompeii", false),
            YtTrackCategory::Live
        );
        assert_eq!(
            YtTrackCategory::classify("Song (Tiny Desk Session)", false),
            YtTrackCategory::Live
        );
        assert_eq!(
            YtTrackCategory::classify("Трек (Концерт в Москве)", false),
            YtTrackCategory::Live
        );
        assert_eq!(
            YtTrackCategory::classify("Song (DJ Foo Flip)", false),
            YtTrackCategory::Remix
        );
        assert_eq!(
            YtTrackCategory::classify("Song - Flip", false),
            YtTrackCategory::Remix
        );
        assert_eq!(
            YtTrackCategory::classify("Song (Slowed + Reverb)", false),
            YtTrackCategory::Slowed
        );
        assert_eq!(
            YtTrackCategory::classify("Трек (Акустика)", false),
            YtTrackCategory::Acoustic
        );
        assert_eq!(
            YtTrackCategory::classify("Song (Official Video)", false),
            YtTrackCategory::Video
        );
    }
}
