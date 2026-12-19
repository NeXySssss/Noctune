use serde::{Deserialize, Deserializer, Serialize};

fn de_string_or_int<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Val {
        S(String),
        I(i64),
        U(u64),
    }
    match Option::<Val>::deserialize(deserializer)? {
        Some(Val::S(s)) => Ok(s),
        Some(Val::I(i)) => Ok(i.to_string()),
        Some(Val::U(u)) => Ok(u.to_string()),
        None => Ok(String::new()),
    }
}

fn de_opt_string_or_int<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Val {
        S(String),
        I(i64),
        U(u64),
    }
    Ok(match Option::<Val>::deserialize(deserializer)? {
        Some(Val::S(s)) if !s.is_empty() => Some(s),
        Some(Val::I(i)) => Some(i.to_string()),
        Some(Val::U(u)) => Some(u.to_string()),
        _ => None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AudioQuality {
    #[default]
    Lossless,
    High,
    Standard,
}

impl AudioQuality {
    pub fn api_str(self) -> &'static str {
        match self {
            Self::Lossless => "lossless",
            Self::High => "hq",
            Self::Standard => "nq",
        }
    }

    /// Lower-tier API quality string used only if the primary request fails.
    pub fn fallback_api_str(self) -> &'static str {
        match self {
            Self::Lossless => "lossless",
            Self::High => "nq",
            Self::Standard => "lq",
        }
    }

    /// Primary codecs decoded with full bandwidth by Symphonia (no HE-AAC/SBR, because
    /// Symphonia 0.5's pure-Rust AAC decoder ignores SBR extension payloads and drops highs).
    pub fn codecs(self) -> &'static [&'static str] {
        match self {
            Self::Lossless => &["flac", "flac-mp4", "aac-mp4", "aac", "mp3"],
            Self::High | Self::Standard => &["aac-mp4", "aac", "mp3"],
        }
    }

    /// Last-resort fallback codec list (includes HE-AAC only if a track has no FLAC/AAC-LC/MP3).
    pub fn fallback_codecs(self) -> &'static [&'static str] {
        match self {
            Self::Lossless => &[
                "flac",
                "flac-mp4",
                "aac-mp4",
                "aac",
                "mp3",
                "he-aac-mp4",
                "he-aac",
            ],
            Self::High | Self::Standard => &["aac-mp4", "aac", "mp3", "he-aac-mp4", "he-aac"],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Lossless => "Lossless (FLAC)",
            Self::High => "Высокое (AAC / 320)",
            Self::Standard => "Экономное (AAC / MP3)",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AccountStatus {
    #[serde(default)]
    pub account: UserAccount,
    #[serde(default)]
    pub plus: PlusInfo,
    #[serde(default)]
    pub subscription: SubscriptionInfo,
    #[serde(default)]
    pub permissions: AccountPermissions,
    #[serde(default)]
    pub has_options: Vec<String>,
    #[serde(default)]
    pub default_email: Option<String>,
    #[serde(default)]
    pub pretrial_active: bool,
    /// Populated by merging `GET /account/about` (or Passport `/info` fallback).
    #[serde(default)]
    pub avatar_id: Option<String>,
    #[serde(default)]
    pub public_name: Option<String>,
    #[serde(default)]
    pub has_music_subscription: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UserAccount {
    #[serde(default)]
    pub uid: u64,
    #[serde(default)]
    pub login: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub full_name: Option<String>,
    #[serde(default)]
    pub first_name: Option<String>,
    #[serde(default)]
    pub second_name: Option<String>,
    #[serde(default)]
    pub region: Option<u32>,
    #[serde(default)]
    pub region_code: Option<String>,
    #[serde(default)]
    pub service_available: Option<bool>,
    #[serde(default)]
    pub hosted_user: bool,
    #[serde(default)]
    pub child: bool,
    #[serde(default)]
    pub non_owner_family_member: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PlusInfo {
    #[serde(default)]
    pub has_plus: bool,
    #[serde(default)]
    pub is_tutorial_completed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AccountPermissions {
    #[serde(default)]
    pub until: Option<String>,
    #[serde(default)]
    pub values: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionInfo {
    #[serde(default)]
    pub auto_renewable: Vec<AutoRenewableSub>,
    #[serde(default)]
    pub family_auto_renewable: Vec<AutoRenewableSub>,
    #[serde(default)]
    pub non_auto_renewable: Option<NonAutoRenewableSub>,
    #[serde(default)]
    pub non_auto_renewable_remainder: Option<NonAutoRenewableRemainder>,
    #[serde(default)]
    pub had_any_subscription: bool,
    #[serde(default)]
    pub can_start_trial: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AutoRenewableSub {
    #[serde(default)]
    pub expires: Option<String>,
    #[serde(default)]
    pub vendor: Option<String>,
    #[serde(default)]
    pub product_id: Option<String>,
    #[serde(default)]
    pub product: Option<SubProduct>,
    #[serde(default)]
    pub finished: bool,
    #[serde(default)]
    pub order_id: Option<u64>,
}

impl AutoRenewableSub {
    /// Yandex synthesizes a 7-day rolling `falllback_id` stub for family members whose billing is
    /// managed by the family group owner.
    pub fn is_synthetic_fallback(&self) -> bool {
        let is_fb = |id: &str| {
            id.eq_ignore_ascii_case("falllback_id") || id.eq_ignore_ascii_case("fallback_id")
        };
        self.product_id.as_deref().is_some_and(is_fb)
            || self
                .product
                .as_ref()
                .and_then(|p| p.product_id.as_deref())
                .is_some_and(is_fb)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SubProduct {
    #[serde(default)]
    pub product_id: Option<String>,
    #[serde(default, rename = "type")]
    pub product_type: Option<String>,
    #[serde(default)]
    pub duration: Option<u32>,
    #[serde(default)]
    pub trial_duration: Option<u32>,
    #[serde(default)]
    pub price: Option<SubPrice>,
    #[serde(default)]
    pub plus: bool,
    #[serde(default)]
    pub feature: Option<String>,
    #[serde(default)]
    pub features: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SubPrice {
    #[serde(default)]
    pub amount: f64,
    #[serde(default)]
    pub currency: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NonAutoRenewableSub {
    #[serde(default)]
    pub start: Option<String>,
    #[serde(default)]
    pub end: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NonAutoRenewableRemainder {
    #[serde(default)]
    pub days: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AccountAbout {
    #[serde(default)]
    pub avatar_id: Option<String>,
    #[serde(default)]
    pub geo_region_iso: Option<String>,
    #[serde(default)]
    pub has_plus: Option<bool>,
    #[serde(default)]
    pub has_music_subscription: Option<bool>,
    #[serde(default)]
    pub is_child: Option<bool>,
    #[serde(default)]
    pub login: Option<String>,
    #[serde(default)]
    pub public_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub options: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SubscriptionSummary {
    AutoRenewable {
        expires: Option<String>,
        finished: bool,
        vendor: Option<String>,
        price_amount: Option<f64>,
        price_currency: Option<String>,
        duration_days: Option<u32>,
        is_family: bool,
    },
    FamilyMember {
        access_confirmed_until: Option<String>,
    },
    NonAutoRenewable {
        end: Option<String>,
        remainder_days: Option<u32>,
    },
    ActiveUnknownExpiry,
    Inactive {
        can_start_trial: bool,
        had_any_subscription: bool,
    },
}

pub fn normalize_avatar_id(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || trimmed == "0/0-0" {
        return None;
    }
    Some(trimmed.to_string())
}

impl AccountStatus {
    pub fn has_active_plus(&self) -> bool {
        self.plus.has_plus || self.has_music_subscription == Some(true)
    }

    pub fn merge_about(&mut self, about: AccountAbout) {
        if let Some(id) = normalize_avatar_id(about.avatar_id.as_deref()) {
            self.avatar_id = Some(id);
        }
        if let Some(name) = about.public_name.filter(|s| !s.trim().is_empty()) {
            self.public_name = Some(name);
        }
        if self.default_email.as_deref().unwrap_or_default().is_empty()
            && let Some(email) = about.email.filter(|s| !s.trim().is_empty())
        {
            self.default_email = Some(email);
        }
        if self.account.region_code.as_deref().unwrap_or_default().is_empty()
            && let Some(iso) = about.geo_region_iso.filter(|s| !s.trim().is_empty())
        {
            self.account.region_code = Some(iso);
        }
        if let Some(has_music) = about.has_music_subscription {
            self.has_music_subscription = Some(has_music);
        }
        if about.has_plus == Some(true) {
            self.plus.has_plus = true;
        }
        if about.is_child == Some(true) {
            self.account.child = true;
        }
        for opt in about.options {
            if !opt.is_empty() && !self.has_options.iter().any(|x| x.eq_ignore_ascii_case(&opt)) {
                self.has_options.push(opt);
            }
        }
    }

    /// Public HTTPS Yandex Passport avatar URL (`islands-200`, ~16 KB JPEG, crisp at 24–100 px).
    pub fn avatar_url(&self) -> Option<String> {
        let id = normalize_avatar_id(self.avatar_id.as_deref())?;
        Some(format!("https://avatars.yandex.net/get-yapic/{id}/islands-200"))
    }

    pub fn best_display_name(&self) -> String {
        self.public_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.account.display_name.as_deref().filter(|s| !s.trim().is_empty()))
            .or_else(|| self.account.full_name.as_deref().filter(|s| !s.trim().is_empty()))
            .or_else(|| (!self.account.login.trim().is_empty()).then_some(self.account.login.as_str()))
            .unwrap_or("Яндекс")
            .trim()
            .to_string()
    }

    pub fn subscription_summary(&self) -> SubscriptionSummary {
        fn pick_real(list: &[AutoRenewableSub]) -> Option<&AutoRenewableSub> {
            list.iter()
                .filter(|s| !s.is_synthetic_fallback())
                .max_by(|a, b| a.expires.cmp(&b.expires))
        }

        if let Some(sub) = pick_real(&self.subscription.family_auto_renewable) {
            return SubscriptionSummary::AutoRenewable {
                expires: sub.expires.clone(),
                finished: sub.finished,
                vendor: sub.vendor.clone(),
                price_amount: sub.product.as_ref().and_then(|p| p.price.as_ref()).map(|p| p.amount),
                price_currency: sub.product.as_ref().and_then(|p| p.price.as_ref()).map(|p| p.currency.clone()),
                duration_days: sub.product.as_ref().and_then(|p| p.duration),
                is_family: true,
            };
        }

        if let Some(sub) = pick_real(&self.subscription.auto_renewable) {
            return SubscriptionSummary::AutoRenewable {
                expires: sub.expires.clone(),
                finished: sub.finished,
                vendor: sub.vendor.clone(),
                price_amount: sub.product.as_ref().and_then(|p| p.price.as_ref()).map(|p| p.amount),
                price_currency: sub.product.as_ref().and_then(|p| p.price.as_ref()).map(|p| p.currency.clone()),
                duration_days: sub.product.as_ref().and_then(|p| p.duration),
                is_family: false,
            };
        }

        if let Some(ref non_auto) = self.subscription.non_auto_renewable
            && non_auto.end.as_deref().is_some_and(|s| !s.is_empty())
        {
            return SubscriptionSummary::NonAutoRenewable {
                end: non_auto.end.clone(),
                remainder_days: self.subscription.non_auto_renewable_remainder.as_ref().map(|r| r.days),
            };
        }

        if let Some(ref rem) = self.subscription.non_auto_renewable_remainder
            && rem.days > 0
        {
            return SubscriptionSummary::NonAutoRenewable {
                end: None,
                remainder_days: Some(rem.days),
            };
        }

        let has_active = self.plus.has_plus || self.has_music_subscription == Some(true);
        if has_active && self.account.non_owner_family_member {
            let confirmed_until = self
                .subscription
                .auto_renewable
                .iter()
                .chain(self.subscription.family_auto_renewable.iter())
                .filter_map(|s| s.expires.clone())
                .max()
                .or_else(|| self.permissions.until.clone());
            return SubscriptionSummary::FamilyMember {
                access_confirmed_until: confirmed_until,
            };
        }

        if has_active {
            return SubscriptionSummary::ActiveUnknownExpiry;
        }

        SubscriptionSummary::Inactive {
            can_start_trial: self.subscription.can_start_trial,
            had_any_subscription: self.subscription.had_any_subscription,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Cover {
    #[serde(default)]
    pub uri: Option<String>,
    #[serde(default)]
    pub items_uri: Vec<String>,
}

impl Cover {
    pub fn best_uri(&self) -> Option<&str> {
        self.uri
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| self.items_uri.first().map(|s| s.as_str()))
    }
}

pub fn format_cover_url(uri: &str, size: u32) -> String {
    let clean = uri.trim_start_matches("https://").trim_start_matches("http://");
    let sized = if clean.contains("%%") {
        clean.replace("%%", &format!("{size}x{size}"))
    } else {
        clean.to_string()
    };
    format!("https://{sized}")
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct R128Info {
    #[serde(default)]
    pub i: f32,
    #[serde(default)]
    pub tp: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LyricsInfo {
    #[serde(default)]
    pub has_available_sync_lyrics: bool,
    #[serde(default)]
    pub has_available_text_lyrics: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Artist {
    #[serde(default, deserialize_with = "de_string_or_int")]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub cover: Option<Cover>,
    #[serde(default)]
    pub og_image: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
}

impl Artist {
    pub fn cover_url(&self, size: u32) -> Option<String> {
        self.cover
            .as_ref()
            .and_then(|c| c.best_uri())
            .or(self.og_image.as_deref())
            .map(|u| format_cover_url(u, size))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Album {
    #[serde(default, deserialize_with = "de_string_or_int")]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub track_count: Option<u32>,
    #[serde(default)]
    pub cover_uri: Option<String>,
    #[serde(default)]
    pub og_image: Option<String>,
    #[serde(default)]
    pub artists: Vec<Artist>,
    #[serde(default)]
    pub content_warning: Option<String>,
}

impl Album {
    pub fn cover_url(&self, size: u32) -> Option<String> {
        self.cover_uri
            .as_deref()
            .or(self.og_image.as_deref())
            .map(|u| format_cover_url(u, size))
    }

    pub fn artist_names(&self) -> String {
        self.artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    #[serde(default, deserialize_with = "de_string_or_int")]
    pub id: String,
    #[serde(default)]
    pub real_id: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub disclaimers: Vec<String>,
    #[serde(default)]
    pub artists: Vec<Artist>,
    #[serde(default)]
    pub albums: Vec<Album>,
    #[serde(default)]
    pub cover_uri: Option<String>,
    #[serde(default)]
    pub og_image: Option<String>,
    #[serde(default)]
    pub r128: Option<R128Info>,
    #[serde(default)]
    pub lyrics_info: Option<LyricsInfo>,
    #[serde(default)]
    pub content_warning: Option<String>,
    #[serde(default)]
    pub derived_colors: Option<DerivedColors>,
    #[serde(default)]
    pub substituted: Option<Box<Track>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DerivedColors {
    #[serde(default)]
    pub average: Option<String>,
    #[serde(default)]
    pub wave_text: Option<String>,
    #[serde(default)]
    pub mini_player: Option<String>,
    #[serde(default)]
    pub accent: Option<String>,
}

impl Track {
    /// True when Yandex Music marks this track as unavailable / blocked (e.g. RKN / no-rights)
    /// and there is no playable `substituted` counterpart attached.
    pub fn is_unavailable(&self) -> bool {
        let has_playable_sub = self
            .substituted
            .as_deref()
            .is_some_and(|s| s.available && !s.id.is_empty());
        if has_playable_sub {
            return false;
        }
        !self.available || self.error.as_deref().is_some_and(|e| !e.is_empty())
    }

    pub fn display_title(&self) -> String {
        match self.version.as_deref().filter(|v| !v.is_empty()) {
            Some(ver) => format!("{} ({})", self.title, ver),
            None => self.title.clone(),
        }
    }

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

    pub fn album_id(&self) -> Option<&str> {
        self.albums
            .first()
            .map(|a| a.id.as_str())
            .filter(|s| !s.is_empty())
    }

    pub fn album_title(&self) -> String {
        self.albums
            .first()
            .map(|a| a.title.clone())
            .unwrap_or_default()
    }

    /// Exact Yandex Music track URL for MPRIS `xesam:url` and clipboard sharing.
    /// NEVER falls back to `/collection` or bare `/album/<id>`.
    pub fn track_url(&self) -> String {
        if let Some(aid) = self.album_id() {
            format!("https://music.yandex.ru/album/{aid}/track/{}", self.id)
        } else {
            format!("https://music.yandex.ru/track/{}", self.id)
        }
    }

    pub fn cover_uri_raw(&self) -> Option<&str> {
        self.cover_uri
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.albums
                    .first()
                    .and_then(|a| a.cover_uri.as_deref())
                    .filter(|s| !s.is_empty())
            })
            .or(self.og_image.as_deref())
    }

    pub fn cover_url(&self, size: u32) -> Option<String> {
        self.cover_uri_raw().map(|u| format_cover_url(u, size))
    }

    pub fn duration_secs(&self) -> f64 {
        self.duration_ms as f64 / 1000.0
    }

    pub fn is_explicit(&self) -> bool {
        self.content_warning
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case("explicit"))
            .unwrap_or(false)
    }

    pub fn is_clean_version(&self) -> bool {
        self.content_warning
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case("clean"))
            .unwrap_or(false)
            || self
                .version
                .as_deref()
                .map(|v| {
                    let l = v.to_lowercase();
                    l.contains("clean") || l.contains("censored") || l.contains("radio edit")
                })
                .unwrap_or(false)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ShortTrackRef {
    #[serde(default, deserialize_with = "de_string_or_int")]
    pub id: String,
    #[serde(default, deserialize_with = "de_opt_string_or_int")]
    pub album_id: Option<String>,
    #[serde(default)]
    pub timestamp: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LikesTracksResponse {
    #[serde(default)]
    pub library: LikesLibrary,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LikesLibrary {
    #[serde(default)]
    pub uid: u64,
    #[serde(default)]
    pub revision: i64,
    #[serde(default)]
    pub tracks: Vec<ShortTrackRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistOwner {
    #[serde(default)]
    pub uid: u64,
    #[serde(default)]
    pub login: String,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistTrackEntry {
    #[serde(default, deserialize_with = "de_string_or_int")]
    pub id: String,
    #[serde(default)]
    pub track: Option<Track>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Playlist {
    #[serde(default)]
    pub uid: u64,
    #[serde(default)]
    pub kind: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub track_count: u32,
    #[serde(default)]
    pub revision: i64,
    #[serde(default)]
    pub visibility: Option<String>,
    #[serde(default)]
    pub cover: Option<Cover>,
    #[serde(default)]
    pub og_image: Option<String>,
    #[serde(default)]
    pub owner: Option<PlaylistOwner>,
    #[serde(default)]
    pub tracks: Vec<PlaylistTrackEntry>,
}

impl Playlist {
    pub fn owner_uid(&self) -> u64 {
        self.owner.as_ref().map(|o| o.uid).filter(|&u| u > 0).unwrap_or(self.uid)
    }

    pub fn cover_url(&self, size: u32) -> Option<String> {
        self.cover
            .as_ref()
            .and_then(|c| c.best_uri())
            .or(self.og_image.as_deref())
            .map(|u| format_cover_url(u, size))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GetFileInfoResponse {
    pub download_info: DownloadFileInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DownloadFileInfo {
    #[serde(default, deserialize_with = "de_string_or_int")]
    pub track_id: String,
    #[serde(default)]
    pub quality: String,
    #[serde(default)]
    pub codec: String,
    #[serde(default)]
    pub bitrate: u32,
    #[serde(default)]
    pub transport: String,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub urls: Vec<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub real_id: Option<String>,
}

impl DownloadFileInfo {
    pub fn best_url(&self) -> Option<&str> {
        self.urls
            .first()
            .map(|s| s.as_str())
            .or(self.url.as_deref())
    }

    pub fn badge(&self) -> String {
        let c = self.codec.to_lowercase();
        if c.contains("flac") {
            "FLAC".to_string()
        } else if c.contains("aac") {
            if self.bitrate > 0 {
                format!("AAC {}", self.bitrate)
            } else {
                "AAC".to_string()
            }
        } else if c.contains("mp3") {
            if self.bitrate > 0 {
                format!("MP3 {}", self.bitrate)
            } else {
                "MP3".to_string()
            }
        } else {
            self.codec.to_uppercase()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LyricsApiResponse {
    #[serde(default)]
    pub download_url: Option<String>,
    #[serde(default)]
    pub lyric_id: Option<u64>,
    #[serde(default)]
    pub external_lyric_id: Option<String>,
    #[serde(default)]
    pub writers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LyricLine {
    pub time_secs: f64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TrackLyrics {
    pub track_id: String,
    pub synced: bool,
    pub lines: Vec<LyricLine>,
    pub writers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RotorSessionResponse {
    #[serde(default)]
    pub radio_session_id: String,
    #[serde(default)]
    pub batch_id: Option<String>,
    #[serde(default)]
    pub sequence: Vec<RotorSequenceItem>,
    #[serde(default)]
    pub wave: Option<RotorWave>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RotorWave {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub seeds: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RotorMixFade {
    #[serde(default)]
    pub in_start: f64,
    #[serde(default)]
    pub in_stop: f64,
    #[serde(default)]
    pub out_start: f64,
    #[serde(default)]
    pub out_stop: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RotorTrackParameters {
    #[serde(default)]
    pub bpm: Option<f32>,
    #[serde(default)]
    pub energy: Option<f32>,
    #[serde(default)]
    pub hue: Option<f32>,
    #[serde(default)]
    pub user_collection_hue: Option<f32>,
    #[serde(default)]
    pub mix_fade: Option<RotorMixFade>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RotorSequenceItem {
    #[serde(default)]
    pub track: Track,
    #[serde(default)]
    pub liked: bool,
    #[serde(default)]
    pub track_parameters: Option<RotorTrackParameters>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RotorFeedbackEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    pub timestamp: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_played_seconds: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RotorFeedbackPayload {
    pub event: RotorFeedbackEvent,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RotorPriorSession {
    pub session_id: String,
    #[serde(default)]
    pub seeds: Vec<String>,
    #[serde(default)]
    pub feedbacks: Vec<RotorFeedbackPayload>,
}

#[derive(Debug, Clone, Default)]
pub struct RotorSessionNewOptions {
    pub seeds: Vec<String>,
    pub incognito: bool,
    pub allow_explicit: bool,
    pub child: bool,
    pub ai_content_reduced: bool,
    pub track_to_start_from: Option<String>,
    pub queue: Vec<String>,
    pub sessions: Vec<RotorPriorSession>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RotorStationIcon {
    #[serde(default)]
    pub background_color: Option<String>,
    #[serde(default)]
    pub image_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RotorStationSettings {
    #[serde(default)]
    pub mood: Option<u8>,
    #[serde(default)]
    pub energy: Option<u8>,
    #[serde(default)]
    pub diversity: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RotorStationSettings2 {
    #[serde(default)]
    pub diversity: Option<String>,
    #[serde(default)]
    pub mood_energy: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RotorStation {
    #[serde(default)]
    pub id: WaveSettingId,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub icon: Option<RotorStationIcon>,
    #[serde(default)]
    pub id_for_from: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RotorStationItem {
    #[serde(default)]
    pub station: RotorStation,
    #[serde(default)]
    pub settings: Option<RotorStationSettings>,
    #[serde(default)]
    pub settings2: Option<RotorStationSettings2>,
    #[serde(default)]
    pub rup_title: Option<String>,
    #[serde(default)]
    pub rup_description: Option<String>,
}

impl RotorStationItem {
    pub fn seed(&self) -> String {
        self.station.id.seed_str()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RotorDashboardResponse {
    #[serde(default)]
    pub dashboard_id: String,
    #[serde(default)]
    pub stations: Vec<RotorStationItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RotorLastWave {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub station_id: String,
    #[serde(default)]
    pub seeds: Vec<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GenerativeStreamData {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub background_color: Option<String>,
    #[serde(default)]
    pub image_url: Option<String>,
    #[serde(default)]
    pub explanations: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GenerativeStreamInfo {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GenerativeStreamResponse {
    #[serde(default)]
    pub data: GenerativeStreamData,
    #[serde(default)]
    pub stream: GenerativeStreamInfo,
    #[serde(default)]
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MusicHistoryResponse {
    #[serde(default)]
    pub history_tabs: Vec<MusicHistoryTab>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MusicHistoryTab {
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub items: Vec<MusicHistoryContextItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MusicHistoryContextItem {
    #[serde(default)]
    pub tracks: Vec<MusicHistoryTrackEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MusicHistoryTrackEntry {
    #[serde(default)]
    pub data: Option<MusicHistoryTrackData>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MusicHistoryTrackData {
    #[serde(default)]
    pub full_model: Option<Track>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SimilarTracksResponse {
    #[serde(default)]
    pub similar_tracks: Vec<Track>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WaveSettingsResponse {
    #[serde(default)]
    pub blocks: Vec<WaveSettingsBlock>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WaveSettingsBlock {
    #[serde(default, rename = "type")]
    pub block_type: String,
    #[serde(default)]
    pub items: Vec<WaveSettingItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WaveSettingItem {
    #[serde(default)]
    pub id: WaveSettingId,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WaveSettingId {
    #[serde(default, rename = "type")]
    pub item_type: String,
    #[serde(default)]
    pub tag: String,
}

impl WaveSettingId {
    pub fn seed_str(&self) -> String {
        format!("{}:{}", self.item_type, self.tag)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LandingResponse {
    #[serde(default)]
    pub blocks: Vec<LandingBlock>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LandingBlock {
    #[serde(default)]
    pub id: String,
    #[serde(default, rename = "type")]
    pub block_type: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub entities: Vec<LandingEntity>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LandingEntity {
    #[serde(default)]
    pub id: String,
    #[serde(default, rename = "type")]
    pub entity_type: String,
    #[serde(default)]
    pub data: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub tracks: Option<SearchBucket<Track>>,
    #[serde(default)]
    pub artists: Option<SearchBucket<Artist>>,
    #[serde(default)]
    pub albums: Option<SearchBucket<Album>>,
    #[serde(default)]
    pub playlists: Option<SearchBucket<Playlist>>,
    #[serde(default)]
    pub podcasts: Option<SearchBucket<Album>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SearchBucket<T> {
    #[serde(default)]
    pub total: u32,
    #[serde(default)]
    pub results: Vec<T>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ArtistBriefInfo {
    #[serde(default)]
    pub artist: Artist,
    #[serde(default)]
    pub albums: Vec<Album>,
    #[serde(default)]
    pub also_albums: Vec<Album>,
    #[serde(default)]
    pub popular_tracks: Vec<Track>,
    #[serde(default)]
    pub similar_artists: Vec<Artist>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AlbumWithTracks {
    #[serde(default, deserialize_with = "de_string_or_int")]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub cover_uri: Option<String>,
    #[serde(default)]
    pub artists: Vec<Artist>,
    #[serde(default)]
    pub volumes: Vec<Vec<Track>>,
}

impl AlbumWithTracks {
    pub fn all_tracks(&self) -> Vec<Track> {
        self.volumes.iter().flatten().cloned().collect()
    }

    pub fn cover_url(&self, size: u32) -> Option<String> {
        self.cover_uri.as_deref().map(|u| format_cover_url(u, size))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LikedAlbumEntry {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub timestamp: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LikedPlaylistEntry {
    pub playlist: Playlist,
    #[serde(default)]
    pub timestamp: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TrackCreditItem {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TrackCreditsResponse {
    pub credits: Vec<TrackCreditItem>,
}

// ─────────────────────────── Multivibe ("Моя волна на двоих") ───────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MultivibeCover {
    #[serde(default)]
    pub uri: Option<String>,
}

impl MultivibeCover {
    pub fn avatar_url(&self, size: u32) -> Option<String> {
        self.uri
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|u| format_cover_url(u, size))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MultivibeMember {
    #[serde(default)]
    pub uid: Option<u64>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub cover: Option<MultivibeCover>,
    #[serde(default)]
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MultivibeWave {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, rename = "type")]
    pub wave_type: String,
    #[serde(default)]
    pub seeds: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MultivibeRoom {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub owner: Option<MultivibeMember>,
    #[serde(default)]
    pub members: Vec<MultivibeMember>,
    #[serde(default)]
    pub wave: Option<MultivibeWave>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub timestamp: Option<String>,
}

impl MultivibeRoom {
    pub fn display_name(&self) -> String {
        if let Some(w) = self.wave.as_ref().filter(|w| !w.name.trim().is_empty()) {
            return w.name.clone();
        }
        if !self.name.trim().is_empty() {
            return self.name.clone();
        }
        let names: Vec<&str> = self
            .members
            .iter()
            .map(|m| m.name.trim())
            .filter(|n| !n.is_empty())
            .collect();
        if !names.is_empty() {
            names.join(" × ")
        } else {
            "Моя волна на двоих".to_string()
        }
    }

    pub fn invite_url(&self) -> String {
        format!("https://music.yandex.ru/multivibe/{}", self.id)
    }

    pub fn seeds(&self) -> &[String] {
        self.wave
            .as_ref()
            .map(|w| w.seeds.as_slice())
            .unwrap_or(&[])
    }

    pub fn is_ready(&self) -> bool {
        self.seeds().len() >= 2 && self.status.eq_ignore_ascii_case("ENABLED")
    }

    pub fn avatar_urls(&self, size: u32) -> Vec<String> {
        let mut urls: Vec<String> = self
            .members
            .iter()
            .filter_map(|m| m.cover.as_ref().and_then(|c| c.avatar_url(size)))
            .collect();
        if urls.is_empty()
            && let Some(owner_av) = self
                .owner
                .as_ref()
                .and_then(|o| o.cover.as_ref())
                .and_then(|c| c.avatar_url(size))
        {
            urls.push(owner_av);
        }
        urls.truncate(2);
        urls
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MultivibeEnterResult {
    Joined(Box<MultivibeRoom>),
    Duplicate { existing_room_id: String },
}

/// Extracts a clean Multivibe room UUID from either a full Yandex Music link
/// (`https://music.yandex.ru/multivibe/<uuid>?...`) or a raw UUID string.
pub fn parse_multivibe_room_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if let Some(idx) = trimmed.find("multivibe/") {
        &trimmed[idx + "multivibe/".len()..]
    } else {
        trimmed
    };
    let segment = candidate
        .split(['?', '#', '/', ' ', '\n', '\r', '\t'])
        .next()
        .unwrap_or("")
        .trim();
    if segment.len() < 8
        || !segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    Some(segment.to_string())
}

#[cfg(test)]
mod tests {
    use super::{parse_multivibe_room_id, MultivibeRoom, Track};

    #[test]
    fn multivibe_room_deserializes_live_payload_and_parses_links() {
        let raw = r#"[{
            "id": "4fd504fb-3d97-4d26-84a1-722f874233b6",
            "name": "Alice x Bob",
            "owner": {
                "name": "Alice",
                "cover": {"uri": "https://avatars.mds.yandex.net/get-yapic/1/a/%%"},
                "status": "ACTIVE"
            },
            "members": [
                {"name": "Alice", "cover": {"uri": "https://avatars.mds.yandex.net/get-yapic/1/a/%%"}, "status": "ACTIVE"},
                {"uid": 42, "name": "Bob", "cover": {"uri": "https://avatars.mds.yandex.net/get-yapic/2/b/%%"}, "status": "ACTIVE"}
            ],
            "wave": {
                "name": "Alice x Bob",
                "description": "Моя волна на двоих",
                "type": "multivibe",
                "seeds": ["multivibe:aaa", "multivibe:bbb"]
            },
            "status": "ENABLED",
            "timestamp": "2026-11-14T12:03:57Z"
        }]"#;
        let rooms: Vec<MultivibeRoom> = serde_json::from_str(raw).unwrap();
        assert_eq!(rooms.len(), 1);
        let r = &rooms[0];
        assert_eq!(r.display_name(), "Alice x Bob");
        assert!(r.is_ready());
        assert_eq!(
            r.invite_url(),
            "https://music.yandex.ru/multivibe/4fd504fb-3d97-4d26-84a1-722f874233b6"
        );
        assert_eq!(r.avatar_urls(100).len(), 2);
        assert!(r.avatar_urls(100)[0].ends_with("/100x100"));

        assert_eq!(
            parse_multivibe_room_id(
                "https://music.yandex.ru/multivibe/4fd504fb-3d97-4d26-84a1-722f874233b6?utm_source=share"
            )
            .as_deref(),
            Some("4fd504fb-3d97-4d26-84a1-722f874233b6")
        );
        assert_eq!(
            parse_multivibe_room_id("  4fd504fb-3d97-4d26-84a1-722f874233b6  ").as_deref(),
            Some("4fd504fb-3d97-4d26-84a1-722f874233b6")
        );
        assert!(parse_multivibe_room_id("   ").is_none());
        assert!(parse_multivibe_room_id("https://music.yandex.ru/multivibe/").is_none());
    }

    #[test]
    fn track_explicit_clean_and_substituted_helpers() {
        let json = r#"{
            "id": "100",
            "title": "Demo",
            "contentWarning": "clean",
            "substituted": {
                "id": "200",
                "title": "Demo",
                "contentWarning": "explicit"
            }
        }"#;
        let t: Track = serde_json::from_str(json).unwrap();
        assert!(t.is_clean_version());
        assert!(!t.is_explicit());
        let orig = t.substituted.as_deref().unwrap();
        assert_eq!(orig.id, "200");
        assert!(orig.is_explicit());
        assert!(!orig.is_clean_version());

        let radio = Track {
            version: Some("Radio Edit".into()),
            ..Default::default()
        };
        assert!(radio.is_clean_version());
        let censored = Track {
            version: Some("Censored Version".into()),
            ..Default::default()
        };
        assert!(censored.is_clean_version());
    }

    #[test]
    fn account_status_subscription_summary_and_avatar_merge() {
        // 1. Family member with synthetic falllback_id must report FamilyMember, not misleading 7-day expiry.
        let family_json = r#"{
            "account": {
                "uid": 101,
                "login": "nexyxdd",
                "displayName": "nexyxdd",
                "regionCode": "ru",
                "nonOwnerFamilyMember": true
            },
            "subscription": {
                "autoRenewable": [{
                    "expires": "2026-12-24T23:13:36+03:00",
                    "vendor": "Yandex",
                    "productId": "falllback_id",
                    "product": { "productId": "falllback_id", "duration": 1 },
                    "orderId": 0,
                    "finished": false
                }],
                "hadAnySubscription": true,
                "canStartTrial": false
            },
            "plus": { "hasPlus": true, "isTutorialCompleted": true },
            "hasOptions": ["bookmate"]
        }"#;
        let mut status: super::AccountStatus = serde_json::from_str(family_json).unwrap();
        assert_eq!(
            status.subscription_summary(),
            super::SubscriptionSummary::FamilyMember {
                access_confirmed_until: Some("2026-12-24T23:13:36+03:00".into()),
            }
        );

        let about: super::AccountAbout = serde_json::from_str(
            r#"{
                "avatarId": "31078/abc-1",
                "hasPlus": true,
                "hasMusicSubscription": true,
                "publicName": "NeXyS",
                "options": ["bookmate", "lumen"]
            }"#,
        )
        .unwrap();
        status.merge_about(about);
        assert_eq!(
            status.avatar_url().as_deref(),
            Some("https://avatars.yandex.net/get-yapic/31078/abc-1/islands-200")
        );
        assert_eq!(status.best_display_name(), "NeXyS");
        assert_eq!(status.has_options, vec!["bookmate", "lumen"]);

        // Empty Yandex default placeholder avatar "0/0-0" must be ignored.
        assert!(super::normalize_avatar_id(Some("0/0-0")).is_none());

        // 2. Real auto-renewable subscription reports exact expiry, price, and duration.
        let personal_json = r#"{
            "account": { "uid": 202, "login": "owner" },
            "subscription": {
                "autoRenewable": [{
                    "expires": "2027-01-18T12:00:00+03:00",
                    "vendor": "Yandex",
                    "productId": "ru.yandex.plus.monthly",
                    "product": {
                        "productId": "ru.yandex.plus.monthly",
                        "duration": 30,
                        "price": { "amount": 399.0, "currency": "RUB" },
                        "plus": true
                    },
                    "finished": false
                }]
            },
            "plus": { "hasPlus": true }
        }"#;
        let personal: super::AccountStatus = serde_json::from_str(personal_json).unwrap();
        assert_eq!(
            personal.subscription_summary(),
            super::SubscriptionSummary::AutoRenewable {
                expires: Some("2027-01-18T12:00:00+03:00".into()),
                finished: false,
                vendor: Some("Yandex".into()),
                price_amount: Some(399.0),
                price_currency: Some("RUB".into()),
                duration_days: Some(30),
                is_family: false,
            }
        );

        // 3. Prepaid non-auto-renewable subscription.
        let prepaid_json = r#"{
            "account": { "uid": 303, "login": "prepaid" },
            "subscription": {
                "nonAutoRenewable": { "start": "2026-01-01T00:00:00+00:00", "end": "2027-06-01T00:00:00+00:00" },
                "nonAutoRenewableRemainder": { "days": 165 }
            },
            "plus": { "hasPlus": true }
        }"#;
        let prepaid: super::AccountStatus = serde_json::from_str(prepaid_json).unwrap();
        assert_eq!(
            prepaid.subscription_summary(),
            super::SubscriptionSummary::NonAutoRenewable {
                end: Some("2027-06-01T00:00:00+00:00".into()),
                remainder_days: Some(165),
            }
        );
    }

    #[test]
    fn audio_quality_excludes_he_aac_from_primary_codecs() {
        assert_eq!(super::AudioQuality::Lossless.api_str(), "lossless");
        assert_eq!(super::AudioQuality::High.api_str(), "hq");
        assert_eq!(super::AudioQuality::Standard.api_str(), "nq");
        assert_eq!(super::AudioQuality::Lossless.fallback_api_str(), "lossless");
        assert_eq!(super::AudioQuality::High.fallback_api_str(), "nq");
        assert_eq!(super::AudioQuality::Standard.fallback_api_str(), "lq");

        for q in [
            super::AudioQuality::Lossless,
            super::AudioQuality::High,
            super::AudioQuality::Standard,
        ] {
            assert!(
                q.codecs().iter().all(|c| !c.contains("he-aac")),
                "{q:?} must not request HE-AAC in primary codecs: {:?}",
                q.codecs()
            );
            assert!(q.codecs().contains(&"mp3"));
            assert!(q.fallback_codecs().contains(&"he-aac-mp4"));
        }
    }
}
