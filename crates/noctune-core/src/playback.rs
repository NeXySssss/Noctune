use crate::{CoreNotification, PlaybackOrigin, PlayerCore, TrackPlaceholderExt};
use anyhow::Result;
use std::sync::Arc;
use uuid::Uuid;
use noctune_api::{AudioQuality, DownloadFileInfo, NoctuneApiClient, Track};
use noctune_audio::{
    AudioCommand, PlayTrackRequest,
    TrackMediaInput,
};
use noctune_cache::{
    CanonicalLinkKind, CanonicalTrackLink, RepeatMode, is_canonical_track_match,
    normalize_match_text,
};
use noctune_connect_proto::RemotePlaybackCmd;
use noctune_ytmusic::{YtSearchFilter, YtTrack};

pub(crate) fn infer_playback_origin(
    track: &Track,
    badge: &str,
    uncensor_badge: Option<&str>,
) -> PlaybackOrigin {
    if uncensor_badge == Some("YT FALLBACK") || badge == "YT FALLBACK" {
        PlaybackOrigin::YtFallback
    } else if uncensor_badge == Some("YT UNCUT") || badge == "YT UNCUT" {
        PlaybackOrigin::YtUncut
    } else if badge.starts_with("YM")
        || badge.contains("FLAC")
        || badge.contains("MP3")
        || badge.contains("AAC")
        || uncensor_badge == Some("ORIGINAL")
        || uncensor_badge == Some("UNCENSOR")
    {
        PlaybackOrigin::YmFlac
    } else if track.is_youtube() || badge == "YT" || badge.starts_with("YT ") {
        PlaybackOrigin::Yt
    } else {
        PlaybackOrigin::YmFlac
    }
}

pub(crate) fn select_effective_quality(
    configured: AudioQuality,
    adaptive_enabled: bool,
    bandwidth_bps: Option<u64>,
    recent_net_issue: bool,
) -> (AudioQuality, bool) {
    if !adaptive_enabled || configured == AudioQuality::Standard {
        return (configured, false);
    }
    if recent_net_issue {
        return (AudioQuality::Standard, true);
    }
    if let Some(bps) = bandwidth_bps {
        match configured {
            AudioQuality::Lossless => {
                if bps < 180_000 {
                    return (AudioQuality::Standard, true);
                }
                if bps < 300_000 {
                    return (AudioQuality::High, true);
                }
            }
            AudioQuality::High => {
                if bps < 75_000 {
                    return (AudioQuality::Standard, true);
                }
            }
            AudioQuality::Standard => {}
        }
    }
    (configured, false)
}

pub(crate) fn is_yt_auth_or_bot_error(raw: &str) -> bool {
    raw.contains("LOGIN_REQUIRED")
        || raw.contains("Unauthorized")
        || raw.contains("cookies are no longer valid")
        || raw.contains("Sign in to confirm you")
        || raw.contains("confirm you're not a bot")
        || raw.contains("confirm you’re not a bot")
}

pub(crate) fn should_auto_skip_wave_error(
    auto_skip_on_wave_err: bool,
    effective_start_playing: bool,
    transient_err: bool,
    is_wave_active: bool,
    is_yt_login_err: bool,
) -> bool {
    auto_skip_on_wave_err
        && effective_start_playing
        && !transient_err
        && is_wave_active
        && !is_yt_login_err
}

pub(crate) fn is_transient_load_error(raw: &str) -> bool {
    !(raw.contains("no-rights")
        || raw.contains("track-download-info-error")
        || raw.contains("Не авторизован")
        || is_yt_auth_or_bot_error(raw)
        || raw.contains("HTTP 401")
        || raw.contains("HTTP 403")
        || raw.contains("HTTP 404")
        || raw.contains("HTTP 451")
        || raw.contains("playability=UNPLAYABLE")
        || raw.contains("playability=LOGIN_REQUIRED")
        || raw.contains("playability=ERROR")
        || raw.contains("playability=AGE_CHECK_REQUIRED")
        || raw.contains("playability=CONTENT_CHECK_REQUIRED")
        || raw.contains("no playable audio streams")
        || raw.contains("no playable YT audio format")
        || raw.contains("YouTube Music отключён")
        || raw.contains("Пустой YouTube video_id")
        || raw.contains("Недостаточно метаданных для поиска")
        || raw.contains("Совпадение на YouTube Music не найдено"))
}

pub(crate) fn clean_yt_artist_for_ym(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for suffix in [" - Topic", " – Topic", " — Topic", " - topic", " VEVO", " vevo"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            s = stripped.trim().to_string();
        }
    }
    s
}

pub(crate) fn clean_yt_title_for_ym(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for noise in [
        "(Official Music Video)",
        "(Official Video)",
        "(Official Audio)",
        "(Official Lyric Video)",
        "(Lyric Video)",
        "(Lyrics)",
        "(Audio)",
        "(Music Video)",
        "(Visualizer)",
        "(Official Visualizer)",
        "[Official Music Video]",
        "[Official Video]",
        "[Official Audio]",
        "[Lyrics]",
        "(HD)",
        "(4K)",
    ] {
        let needle = noise.to_ascii_lowercase();
        let mut lower = s.to_ascii_lowercase();
        while let Some(pos) = lower.find(&needle) {
            let end = pos + noise.len();
            if end <= s.len() && s.is_char_boundary(pos) && s.is_char_boundary(end) {
                s.replace_range(pos..end, " ");
                lower = s.to_ascii_lowercase();
            } else {
                break;
            }
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn yt_ym_variant_flags(text: &str) -> u16 {
    let l = text.to_lowercase();
    let mut flags = 0u16;
    if l.contains("remix")
        || l.contains("rework")
        || l.contains("bootleg")
        || l.contains("ремикс")
    {
        flags |= 1 << 0;
    }
    if l.contains("slowed") || l.contains("reverb") || l.contains("замедл") {
        flags |= 1 << 1;
    }
    if l.contains("sped up")
        || l.contains("speed up")
        || l.contains("nightcore")
        || l.contains("ускор")
    {
        flags |= 1 << 2;
    }
    if l.contains("acoustic") || l.contains("unplugged") || l.contains("акустик") {
        flags |= 1 << 3;
    }
    if l.contains(" live")
        || l.contains("(live")
        || l.contains("[live")
        || l.contains("концерт")
        || l.contains("лайв")
    {
        flags |= 1 << 4;
    }
    if l.contains("instrumental")
        || l.contains("минус")
        || l.contains("karaoke")
        || l.contains("караоке")
    {
        flags |= 1 << 5;
    }
    if l.contains("cover") || l.contains("кавер") {
        flags |= 1 << 6;
    }
    if l.contains("8d") || l.contains("bass boosted") {
        flags |= 1 << 7;
    }
    flags
}

pub(crate) fn score_ym_candidate_for_yt(yt: &Track, cand: &Track) -> Option<i32> {
    if !cand.available || cand.id.is_empty() || cand.is_youtube() {
        return None;
    }
    let yt_artist = clean_yt_artist_for_ym(&yt.artist_names());
    let yt_title = clean_yt_title_for_ym(&yt.display_title());
    let ym_artist = cand.artist_names();
    let ym_title = cand.display_title();
    if yt_title.is_empty() || ym_title.is_empty() {
        return None;
    }
    // Reject tribute/karaoke/cover-band impostors unless the source YT track itself asks for one.
    const IMPOSTOR_TOKENS: &[&str] = &[
        "tribute",
        "karaoke",
        "cover band",
        "made famous by",
        "originally performed by",
        "ringtone",
        "lullaby",
        "8-bit",
    ];
    let yt_haystack = format!(
        "{} {}",
        yt_artist.to_ascii_lowercase(),
        yt_title.to_ascii_lowercase()
    );
    let ym_haystack = format!(
        "{} {}",
        ym_artist.to_ascii_lowercase(),
        ym_title.to_ascii_lowercase()
    );
    if IMPOSTOR_TOKENS
        .iter()
        .any(|tok| ym_haystack.contains(tok) && !yt_haystack.contains(tok))
    {
        return None;
    }
    if yt_ym_variant_flags(&yt_title) != yt_ym_variant_flags(&ym_title) {
        return None;
    }
    if yt.duration_ms > 0
        && cand.duration_ms > 0
        && yt.duration_ms.abs_diff(cand.duration_ms) > 15_000
    {
        return None;
    }
    let exact_canonical = noctune_cache::is_canonical_track_match(
        &ym_artist,
        &ym_title,
        cand.duration_ms,
        None,
        &yt_artist,
        &yt_title,
        yt.duration_ms,
        None,
    );
    let relaxed_canonical = exact_canonical
        || noctune_cache::is_canonical_track_match(
            &ym_artist,
            &ym_title,
            0,
            None,
            &yt_artist,
            &yt_title,
            0,
            None,
        );
    if !relaxed_canonical {
        return None;
    }
    let mut score = if exact_canonical { 60 } else { 30 };
    if noctune_cache::normalize_match_text(&ym_title)
        == noctune_cache::normalize_match_text(&yt_title)
    {
        score += 30;
    }
    if yt.duration_ms > 0 && cand.duration_ms > 0 {
        let diff = yt.duration_ms.abs_diff(cand.duration_ms);
        if diff <= 3_000 {
            score += 25;
        } else if diff <= 8_000 {
            score += 10;
        }
    }
    if !cand.is_clean_version() {
        score += 40;
    }
    if cand
        .content_warning
        .as_deref()
        .is_some_and(|w| w.eq_ignore_ascii_case("explicit"))
    {
        score += 15;
    }
    Some(score)
}

impl PlayerCore {
    async fn fetch_file_info_resilient(
        &self,
        cli: &NoctuneApiClient,
        track_id: &str,
        quality: AudioQuality,
    ) -> Result<DownloadFileInfo> {
        const FILE_INFO_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
        let primary_res =
            match tokio::time::timeout(FILE_INFO_TIMEOUT, cli.get_file_info(track_id, quality)).await
            {
                Ok(res) => res,
                Err(_) => Err(anyhow::anyhow!(
                    "get_file_info({track_id}, {quality:?}) timed out after {}s",
                    FILE_INFO_TIMEOUT.as_secs()
                )),
            };
        match primary_res {
            Ok(info) => Ok(info),
            Err(err) => {
                let raw = err.to_string();
                if is_transient_load_error(&raw) {
                    noctune_audio::record_network_issue();
                    if quality != AudioQuality::Standard {
                        tracing::warn!(
                            "get_file_info({track_id}, {quality:?}) failed transiently ({raw}); falling back to Standard"
                        );
                        crate::diagnostics::record_diag_event(
                            "quality_fallback",
                            format!("id={track_id} from={quality:?} to=Standard"),
                        );
                        return match tokio::time::timeout(
                            FILE_INFO_TIMEOUT,
                            cli.get_file_info(track_id, AudioQuality::Standard),
                        )
                        .await
                        {
                            Ok(res) => res,
                            Err(_) => Err(anyhow::anyhow!(
                                "get_file_info({track_id}, Standard) timed out after {}s",
                                FILE_INFO_TIMEOUT.as_secs()
                            )),
                        };
                    }
                }
                Err(err)
            }
        }
    }

    async fn resolve_yt_stream_with_meta(
        &self,
        track: &Track,
        video_id: &str,
        badge: &str,
        uncensor_badge: Option<&str>,
        start_playing: bool,
        cached_dj: Option<noctune_audio::TrackDjAnalysis>,
    ) -> Result<(PlayTrackRequest, String, Option<String>, Option<(String, u32)>)> {
        let clean_vid = video_id
            .trim()
            .strip_prefix(noctune_api::YT_ID_PREFIX)
            .unwrap_or(video_id.trim())
            .trim();
        if clean_vid.is_empty() {
            anyhow::bail!("Пустой YouTube video_id");
        }
        let yt_cache_key = crate::stream_cache::yt_stream_cache_key(clean_vid);
        let recovering = {
            let rec = self.mid_track_recovery.read();
            rec.0.as_deref() == Some(track.id.as_str()) && rec.1 > 0
        };
        if recovering {
            self.yt.invalidate_stream(clean_vid);
        } else if let Some(cached) = self.stream_cache.get_exact(&yt_cache_key, AudioQuality::High) {
            let effective_badge = if uncensor_badge.is_some() {
                badge.to_string()
            } else {
                format!("CACHE {}", cached.codec.to_uppercase())
            };
            return Ok((
                local_file_play_request(
                    &track.id,
                    cached.path,
                    Some(cached.codec.clone()),
                    track.duration_ms,
                    (cached.r128_lufs.or_else(|| track.r128.as_ref().map(|r| r.i)), None),
                    start_playing,
                    cached_dj,
                ),
                effective_badge,
                uncensor_badge.map(str::to_string),
                Some((cached.codec, 0)),
            ));
        }

        let mut resolve_res = self.yt.resolve_playable_m4a_or_opus(clean_vid).await;
        if let Err(ref err) = resolve_res
            && is_yt_auth_or_bot_error(&err.to_string())
            && self.try_auto_refresh_yt_cookies_from_browser().await
        {
            self.yt.invalidate_stream(clean_vid);
            resolve_res = self.yt.resolve_playable_m4a_or_opus(clean_vid).await;
        }

        match resolve_res {
            Ok(resolved) => {
                let duration_ms = if track.duration_ms > 0 {
                    track.duration_ms
                } else {
                    resolved.duration_ms
                };
                let r128_lufs = resolved
                    .r128_lufs
                    .or_else(|| track.r128.as_ref().map(|r| r.i));
                if let Some(lufs) = resolved.r128_lufs {
                    self.stream_cache.set_entry_r128_lufs(
                        &yt_cache_key,
                        AudioQuality::High,
                        Some(lufs),
                    );
                }
                let codec_meta = (
                    resolved.format.codec.clone(),
                    resolved.format.bitrate_bps / 1000,
                );
                let out_badge = if uncensor_badge.is_some() || badge != "YT" {
                    badge.to_string()
                } else {
                    resolved.badge
                };
                Ok((
                    PlayTrackRequest {
                        track_id: track.id.clone(),
                        media: resolved.media,
                        duration_ms,
                        r128_lufs,
                        r128_peak: None,
                        start_playing,
                        start_position_secs: 0.0,
                        dj_analysis: cached_dj,
                    },
                    out_badge,
                    uncensor_badge.map(str::to_string),
                    Some(codec_meta),
                ))
            }
            Err(err) => {
                if !recovering
                    && let Some(cached) = self.stream_cache.get_any_fallback(&yt_cache_key)
                {
                    let effective_badge = if uncensor_badge.is_some() {
                        badge.to_string()
                    } else {
                        format!("CACHE {}", cached.codec.to_uppercase())
                    };
                    return Ok((
                        local_file_play_request(
                            &track.id,
                            cached.path,
                            Some(cached.codec.clone()),
                            track.duration_ms,
                            (cached.r128_lufs.or_else(|| track.r128.as_ref().map(|r| r.i)), None),
                            start_playing,
                            cached_dj,
                        ),
                        effective_badge,
                        uncensor_badge.map(str::to_string),
                        Some((cached.codec, 0)),
                    ));
                }
                Err(err)
            }
        }
    }

    async fn try_resolve_canonical_yt_link(
        &self,
        track: &Track,
        kind: CanonicalLinkKind,
        badge: &str,
        start_playing: bool,
        cached_dj: Option<noctune_audio::TrackDjAnalysis>,
    ) -> Option<(PlayTrackRequest, String, Option<String>)> {
        let cache = self.cache.clone();
        let tid = track.id.clone();
        let link = tokio::task::spawn_blocking(move || {
            cache.get_canonical_link_for_ym(&tid, Some(kind))
        })
        .await
        .ok()??;
        match self
            .resolve_yt_stream_with_meta(
                track,
                &link.yt_video_id,
                badge,
                Some(badge),
                start_playing,
                cached_dj,
            )
            .await
        {
            Ok((req, b, unc, _)) => Some((req, b, unc)),
            Err(err) => {
                tracing::warn!(
                    "Cached YT {kind:?} link {} failed for track {}: {err:#}; invalidating stale link",
                    link.yt_video_id,
                    track.id
                );
                let cache = self.cache.clone();
                let tid = track.id.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = cache.delete_canonical_link(&tid, Some(kind));
                })
                .await;
                None
            }
        }
    }

    async fn persist_canonical_yt_link(
        &self,
        track: &Track,
        yt_match: &YtTrack,
        ym_artist: &str,
        ym_title_disp: &str,
        kind: CanonicalLinkKind,
        codec_meta: Option<(String, u32)>,
    ) {
        let link = CanonicalTrackLink {
            ym_track_id: track.id.clone(),
            yt_video_id: yt_match.video_id.clone(),
            isrc: None,
            norm_artist: normalize_match_text(ym_artist),
            norm_title: normalize_match_text(ym_title_disp),
            ym_duration_ms: track.duration_ms,
            yt_duration_ms: yt_match.duration_secs.unwrap_or(0).saturating_mul(1000),
            link_kind: kind,
            yt_codec: codec_meta.as_ref().map(|(c, _)| c.clone()),
            yt_bitrate_kbps: codec_meta.and_then(|(_, kb)| (kb > 0).then_some(kb)),
            updated_at: chrono::Utc::now().timestamp(),
        };
        let cache = self.cache.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _ = cache.upsert_canonical_link(&link);
        })
        .await;
    }

    async fn resolve_yt_fallback_for_track(
        &self,
        track: &Track,
        start_playing: bool,
        cached_dj: Option<noctune_audio::TrackDjAnalysis>,
    ) -> Result<(PlayTrackRequest, String, Option<String>)> {
        for kind in [CanonicalLinkKind::Manual, CanonicalLinkKind::Fallback] {
            if let Some(res) = self
                .try_resolve_canonical_yt_link(
                    track,
                    kind,
                    "YT FALLBACK",
                    start_playing,
                    cached_dj.clone(),
                )
                .await
            {
                return Ok(res);
            }
        }

        if track.artists.is_empty() || track.title.trim().is_empty() {
            anyhow::bail!("Недостаточно метаданных для поиска замены на YouTube Music");
        }
        let ym_artist = track.artist_names();
        let ym_title_disp = track.display_title();
        let base = crate::uncensor::base_title(&track.title);
        let title_q = if base.is_empty() {
            track.title.trim()
        } else {
            base.as_str()
        };
        let query = format!("{ym_artist} {title_q}");

        let pick_canonical = |tracks: &[YtTrack], videos: &[YtTrack]| -> Option<YtTrack> {
            tracks.iter().chain(videos.iter()).find(|yt| {
                let yt_ms = yt.duration_secs.unwrap_or(0).saturating_mul(1000);
                let yt_artist = yt.artist_names();
                is_canonical_track_match(
                    &ym_artist,
                    &ym_title_disp,
                    track.duration_ms,
                    None,
                    &yt_artist,
                    &yt.title,
                    yt_ms,
                    None,
                ) || is_canonical_track_match(
                    &ym_artist,
                    &track.title,
                    track.duration_ms,
                    None,
                    &yt_artist,
                    &yt.title,
                    yt_ms,
                    None,
                )
            })
            .cloned()
        };

        let songs_res = self
            .yt
            .client()
            .search(&query, YtSearchFilter::Songs)
            .await?;
        let mut matched = pick_canonical(&songs_res.tracks, &songs_res.videos);
        if matched.is_none()
            && let Ok(all_res) = self.yt.client().search(&query, YtSearchFilter::All).await
        {
            matched = pick_canonical(&all_res.tracks, &all_res.videos);
        }
        let Some(yt_match) = matched else {
            anyhow::bail!("Совпадение на YouTube Music не найдено");
        };

        let (req, badge, unc, codec_meta) = self
            .resolve_yt_stream_with_meta(
                track,
                &yt_match.video_id,
                "YT FALLBACK",
                Some("YT FALLBACK"),
                start_playing,
                cached_dj,
            )
            .await?;
        self.persist_canonical_yt_link(
            track,
            &yt_match,
            &ym_artist,
            &ym_title_disp,
            CanonicalLinkKind::Fallback,
            codec_meta,
        )
        .await;
        Ok((req, badge, unc))
    }

    async fn resolve_yt_uncut_for_track(
        &self,
        track: &Track,
        start_playing: bool,
        cached_dj: Option<noctune_audio::TrackDjAnalysis>,
    ) -> Result<(PlayTrackRequest, String, Option<String>)> {
        if let Some(res) = self
            .try_resolve_canonical_yt_link(
                track,
                CanonicalLinkKind::Uncut,
                "YT UNCUT",
                start_playing,
                cached_dj.clone(),
            )
            .await
        {
            return Ok(res);
        }

        if track.artists.is_empty() || track.title.trim().is_empty() {
            anyhow::bail!("Недостаточно метаданных для поиска оригинала на YouTube Music");
        }
        let ym_artist = track.artist_names();
        let ym_title_disp = track.display_title();
        let base = crate::uncensor::base_title(&track.title);
        let title_q = if base.is_empty() {
            track.title.trim()
        } else {
            base.as_str()
        };

        let pick_uncut = |tracks: &[YtTrack], videos: &[YtTrack]| -> Option<YtTrack> {
            let mut matches: Vec<YtTrack> = tracks
                .iter()
                .chain(videos.iter())
                .filter(|yt| {
                    if crate::uncensor::yt_title_looks_clean(&yt.title) {
                        return false;
                    }
                    let yt_ms = yt.duration_secs.unwrap_or(0).saturating_mul(1000);
                    let yt_artist = yt.artist_names();
                    is_canonical_track_match(
                        &ym_artist,
                        title_q,
                        track.duration_ms,
                        None,
                        &yt_artist,
                        &yt.title,
                        yt_ms,
                        None,
                    ) || is_canonical_track_match(
                        &ym_artist,
                        &ym_title_disp,
                        track.duration_ms,
                        None,
                        &yt_artist,
                        &yt.title,
                        yt_ms,
                        None,
                    )
                })
                .cloned()
                .collect();
            matches.sort_by_key(|yt| !yt.is_explicit);
            matches.into_iter().next()
        };

        let query_exp = format!("{ym_artist} {title_q} explicit");
        let exp_res = self
            .yt
            .client()
            .search(&query_exp, YtSearchFilter::Songs)
            .await;
        let mut matched = exp_res
            .as_ref()
            .ok()
            .and_then(|r| pick_uncut(&r.tracks, &r.videos));
        if matched.is_none() {
            let query_plain = format!("{ym_artist} {title_q}");
            if let Ok(plain_res) = self
                .yt
                .client()
                .search(&query_plain, YtSearchFilter::Songs)
                .await
            {
                matched = pick_uncut(&plain_res.tracks, &plain_res.videos);
            }
        }
        let Some(yt_match) = matched else {
            anyhow::bail!("Оригинальная версия на YouTube Music не найдена");
        };

        let (req, badge, unc, codec_meta) = self
            .resolve_yt_stream_with_meta(
                track,
                &yt_match.video_id,
                "YT UNCUT",
                Some("YT UNCUT"),
                start_playing,
                cached_dj,
            )
            .await?;
        self.persist_canonical_yt_link(
            track,
            &yt_match,
            &ym_artist,
            &ym_title_disp,
            CanonicalLinkKind::Uncut,
            codec_meta,
        )
        .await;
        Ok((req, badge, unc))
    }

    pub(super) async fn resolve_track_request(
        &self,
        track: &Track,
        start_playing: bool,
    ) -> Result<(PlayTrackRequest, String, Option<String>)> {
        let (cached_dj, local_override, local_audio_dir, quality, adaptive_quality, yt_settings) = {
            let st = self.state.read();
            (
                st.dj_analyses.get(&track.id).cloned(),
                st.settings.modules.local_audio_overrides.get(&track.id).cloned(),
                st.settings.modules.local_audio_dir.trim().to_string(),
                self.locked_quality.unwrap_or(st.settings.quality),
                st.settings.adaptive_quality && self.locked_quality.is_none(),
                st.settings.yt_music.clone(),
            )
        };
        let prefer_original = self.effective_uncensor_enabled();
        let (manual_track_override, manual_track_label) =
            self.effective_uncensor_track_override(&track.id);
        let (effective_quality, stepped_down) = select_effective_quality(
            quality,
            adaptive_quality,
            noctune_audio::estimated_bandwidth_bps(),
            noctune_audio::had_recent_network_issue(120),
        );
        if stepped_down {
            crate::diagnostics::record_diag_event(
                "adaptive_quality",
                format!("id={} configured={quality:?} effective={effective_quality:?}", track.id),
            );
        }
        let pinned_original = manual_track_override.as_deref() == Some(track.id.as_str());
        let manual_catalog_id =
            manual_track_override.filter(|id| !id.is_empty() && id != &track.id);
        let mut auto_uncensor = prefer_original && !pinned_original;

        // 1. Local audio override takes highest priority
        if let Some(path_str) = local_override {
            let path = crate::uncensor::normalize_local_path_input(&path_str);
            if path.is_file() {
                let codec_hint = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_lowercase());
                return Ok((
                    local_file_play_request(
                        &track.id,
                        path,
                        codec_hint,
                        track.duration_ms,
                        (
                            track.r128.as_ref().map(|r| r.i),
                            track.r128.as_ref().map(|r| r.tp),
                        ),
                        start_playing,
                        cached_dj,
                    ),
                    "LOCAL".to_string(),
                    Some("LOCAL".to_string()),
                ));
            }
            self.emit(CoreNotification::Toast(format!(
                "Локальная подмена для «{}» не найдена: {}",
                track.display_title(),
                path.display()
            )));
        } else if auto_uncensor
            && !local_audio_dir.is_empty()
            && !track.id.is_empty()
            && track
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            let dir_path = crate::uncensor::normalize_local_path_input(&local_audio_dir);
            for ext in ["flac", "wav", "mp3", "m4a", "ogg", "opus"] {
                let candidate = dir_path.join(format!("{}.{ext}", track.id));
                if candidate.is_file() {
                    return Ok((
                        local_file_play_request(
                            &track.id,
                            candidate,
                            Some(ext.to_string()),
                            track.duration_ms,
                            (
                                track.r128.as_ref().map(|r| r.i),
                                track.r128.as_ref().map(|r| r.tp),
                            ),
                            start_playing,
                            cached_dj,
                        ),
                        "LOCAL".to_string(),
                        Some("LOCAL".to_string()),
                    ));
                }
            }
        }

        // 1b. Explicit per-track Yandex catalog version override takes priority over original offline cache
        if let Some(ref alt_id) = manual_catalog_id {
            let manual_badge = if manual_track_label
                .as_deref()
                .is_some_and(|l| l.to_ascii_lowercase().contains("explicit") || l.contains("[E]"))
            {
                "EXPLICIT".to_string()
            } else {
                "ORIGINAL".to_string()
            };
            if let Some(off) = self.cache.get_offline_track(alt_id) {
                let badge = format!("OFFLINE {}", off.codec.to_uppercase());
                return Ok((
                    local_file_play_request(
                        &track.id,
                        off.file_path,
                        Some(off.codec),
                        track.duration_ms,
                        (
                            track.r128.as_ref().map(|r| r.i),
                            track.r128.as_ref().map(|r| r.tp),
                        ),
                        start_playing,
                        cached_dj,
                    ),
                    badge,
                    Some(manual_badge),
                ));
            }
            if let Some(cli) = self.client() {
                match self
                    .fetch_file_info_resilient(&cli, alt_id, effective_quality)
                    .await
                {
                    Ok(info) => {
                        if let Some(url) = info.best_url().map(|s| s.to_string()) {
                            let badge = info.badge();
                            let key_hex = if info.transport == "encraw" {
                                info.key.clone()
                            } else {
                                None
                            };
                            return Ok((
                                PlayTrackRequest {
                                    track_id: track.id.clone(),
                                    media: TrackMediaInput::EncrawUrl {
                                        url,
                                        key_hex,
                                        codec_hint: Some(info.codec.clone()),
                                    },
                                    duration_ms: track.duration_ms,
                                    r128_lufs: track.r128.as_ref().map(|r| r.i),
                                    r128_peak: track.r128.as_ref().map(|r| r.tp),
                                    start_playing,
                                    start_position_secs: 0.0,
                                    dj_analysis: cached_dj,
                                },
                                badge,
                                Some(manual_badge),
                            ));
                        }
                        self.emit(CoreNotification::Toast(format!(
                            "Выбранная версия для «{}» недоступна — играет исходный трек",
                            track.display_title()
                        )));
                        auto_uncensor = false;
                    }
                    Err(err) => {
                        tracing::warn!(
                            "Manual uncensor catalog override {} failed for track {} ({err}); falling back",
                            alt_id,
                            track.id
                        );
                        self.emit(CoreNotification::Toast(format!(
                            "Выбранная версия для «{}» недоступна — играет исходный трек",
                            track.display_title()
                        )));
                        auto_uncensor = false;
                    }
                }
            } else {
                auto_uncensor = false;
            }
        }

        // 2. Offline local file takes priority — zero network, instant play!
        if let Some(off) = self.cache.get_offline_track(&track.id) {
            let badge = format!("OFFLINE {}", off.codec.to_uppercase());
            return Ok((
                local_file_play_request(
                    &track.id,
                    off.file_path,
                    Some(off.codec),
                    track.duration_ms,
                    (
                        track.r128.as_ref().map(|r| r.i),
                        track.r128.as_ref().map(|r| r.tp),
                    ),
                    start_playing,
                    cached_dj,
                ),
                badge,
                None,
            ));
        }

        // 2a. YouTube Music tracks: when Yandex Music is logged in, try matching & playing
        // the track in Yandex Music (FLAC/AAC) FIRST, and fall back to YouTube Music audio
        // only when YM has no match or cannot stream it!
        let yt_enabled = self.is_youtube_enabled();
        if let Some(vid) = track.youtube_video_id() {
            let mut matched_ym: Option<Track> = None;
            let mut tried_ym = false;
            let mut yt_uncut_preferred = false;
            if let Some(cli) = self.client()
                && let Some(ym_match) = self.find_matching_ym_track_for_yt(&cli, track, vid).await
            {
                let linked_as_uncut = self
                    .cache
                    .get_canonical_link_for_yt(vid)
                    .is_some_and(|l| l.link_kind == CanonicalLinkKind::Uncut);
                let ym_censored = ym_match.is_clean_version() || linked_as_uncut;
                let want_yt_uncut_first =
                    auto_uncensor && yt_enabled && yt_settings.auto_uncensor && ym_censored;
                yt_uncut_preferred = want_yt_uncut_first;
                if !want_yt_uncut_first {
                    tried_ym = true;
                    if let Ok(res) = self
                        .resolve_ym_stream_for_yt_track(
                            &cli,
                            track,
                            &ym_match,
                            auto_uncensor,
                            effective_quality,
                            start_playing,
                            cached_dj.clone(),
                        )
                        .await
                    {
                        return Ok(res);
                    }
                }
                matched_ym = Some(ym_match);
            }

            if !yt_enabled {
                let yt_key = crate::stream_cache::yt_stream_cache_key(vid);
                if let Some(cached) = self.stream_cache.get_any_fallback(&yt_key) {
                    let badge = format!("CACHE {}", cached.codec.to_uppercase());
                    return Ok((
                        local_file_play_request(
                            &track.id,
                            cached.path,
                            Some(cached.codec),
                            track.duration_ms,
                            (cached.r128_lufs.or_else(|| track.r128.as_ref().map(|r| r.i)), None),
                            start_playing,
                            cached_dj,
                        ),
                        badge,
                        None,
                    ));
                }
                anyhow::bail!("YouTube Music отключён в настройках");
            }
            let yt_uncensor_tag = yt_uncut_preferred.then_some("YT UNCUT");
            match self
                .resolve_yt_stream_with_meta(
                    track,
                    vid,
                    "YT",
                    yt_uncensor_tag,
                    start_playing,
                    cached_dj.clone(),
                )
                .await
            {
                Ok((req, badge, unc, _)) => return Ok((req, badge, unc)),
                Err(yt_err) => {
                    // If YM had a clean/censored match that we skipped for YT Uncut, fall back to it
                    // rather than leaving the user with a dead track!
                    if !tried_ym
                        && let Some(ym_match) = matched_ym
                        && let Some(cli) = self.client()
                        && let Ok(res) = self
                            .resolve_ym_stream_for_yt_track(
                                &cli,
                                track,
                                &ym_match,
                                auto_uncensor,
                                effective_quality,
                                start_playing,
                                cached_dj,
                            )
                            .await
                    {
                        return Ok(res);
                    }
                    return Err(yt_err);
                }
            }
        }

        // 2aa. Pinned manual YouTube version (`pin_yt_version`) takes priority over YM default when active
        if yt_enabled
            && !pinned_original
            && manual_catalog_id.is_none()
            && let Some(manual_yt) = self
                .cache
                .get_canonical_link_for_ym(&track.id, Some(CanonicalLinkKind::Manual))
        {
            match self
                .resolve_yt_stream_with_meta(
                    track,
                    &manual_yt.yt_video_id,
                    "YT",
                    Some("YT VERSION"),
                    start_playing,
                    cached_dj.clone(),
                )
                .await
            {
                Ok((req, badge, unc, _)) => return Ok((req, badge, unc)),
                Err(err) => {
                    tracing::warn!(
                        "Pinned YT version {} failed for track {} ({err}); falling back to YM",
                        manual_yt.yt_video_id,
                        track.id
                    );
                }
            }
        }

        // 2b. Optional user-configured `list_v2.json` replacement manifest + rolling disk stream cache
        let active_manifest = self.active_uncensor_manifest();
        let needs_uncensor_check = auto_uncensor
            && (track.is_clean_version()
                || crate::uncensor::has_censorship_disclaimer(&track.disclaimers)
                || active_manifest
                    .as_ref()
                    .is_some_and(|m| m.has_audio_replacement(&track.id))
                || track.substituted.as_deref().is_some_and(|orig| {
                    orig.available
                        && !orig.id.is_empty()
                        && orig.id != track.id
                        && (orig.is_explicit() || !track.available)
                }));
        if !needs_uncensor_check
            && manual_catalog_id.is_none()
            && let Some(cached) = self.stream_cache.get_exact(&track.id, effective_quality)
        {
            let badge = format!("CACHE {}", cached.codec.to_uppercase());
            return Ok((
                local_file_play_request(
                    &track.id,
                    cached.path,
                    Some(cached.codec),
                    track.duration_ms,
                    (
                        track.r128.as_ref().map(|r| r.i).or(cached.r128_lufs),
                        track.r128.as_ref().map(|r| r.tp),
                    ),
                    start_playing,
                    cached_dj,
                ),
                badge,
                None,
            ));
        }

        // 3. Optional user-configured `list_v2.json` replacement manifest
        let resolved_dur_ms = if track.duration_ms > 0 {
            track.duration_ms
        } else {
            active_manifest
                .as_ref()
                .and_then(|m| m.duration_ms_for(&track.id))
                .unwrap_or(0)
        };
        if auto_uncensor {
            let manifest_urls = active_manifest
                .as_ref()
                .and_then(|m| m.audio_urls.get(&track.id).cloned())
                .unwrap_or_default();
            for url in manifest_urls {
                let probe = match self
                    .http
                    .head(&url)
                    .timeout(std::time::Duration::from_secs(2))
                    .send()
                    .await
                {
                    Ok(resp) if !resp.status().is_success() => {
                        self.http
                            .get(&url)
                            .header("Range", "bytes=0-0")
                            .timeout(std::time::Duration::from_secs(2))
                            .send()
                            .await
                    }
                    other => other,
                };
                match probe {
                    Ok(resp) if resp.status().is_success() => {
                        let codec_hint = infer_codec_from_url(&url);
                        return Ok((
                            PlayTrackRequest {
                                track_id: track.id.clone(),
                                media: TrackMediaInput::EncrawUrl {
                                    url,
                                    key_hex: None,
                                    codec_hint,
                                },
                                duration_ms: resolved_dur_ms,
                                r128_lufs: track.r128.as_ref().map(|r| r.i),
                                r128_peak: track.r128.as_ref().map(|r| r.tp),
                                start_playing,
                                start_position_secs: 0.0,
                                dj_analysis: cached_dj,
                            },
                            "MANIFEST".to_string(),
                            Some("UNCENSOR".to_string()),
                        ));
                    }
                    Ok(resp) => {
                        tracing::warn!(
                            "Manifest audio URL {} returned HTTP {} for track {}",
                            url,
                            resp.status(),
                            track.id
                        );
                    }
                    Err(e) => {
                        tracing::warn!(
                            "Manifest audio URL {} unreachable for track {}: {e}",
                            url,
                            track.id
                        );
                    }
                }
            }
        }

        // Synthetic `F_ckCensor` tracks do not exist in Yandex Music API — never call `get_file_info`.
        if crate::uncensor::is_synthetic_track_id(&track.id) {
            let mode = self.provider_mode();
            if mode.uses_youtube() && yt_enabled && yt_settings.auto_fallback {
                match tokio::time::timeout(
                    std::time::Duration::from_secs(6),
                    self.resolve_yt_fallback_for_track(track, start_playing, cached_dj),
                )
                .await
                {
                    Ok(Ok(res)) => return Ok(res),
                    Ok(Err(err)) => {
                        tracing::warn!(
                            "YT fallback failed for synthetic track {}: {err:#}",
                            track.id
                        );
                        if mode.is_youtube_only() || is_transient_load_error(&err.to_string()) {
                            return Err(err);
                        }
                    }
                    Err(_) => {
                        tracing::warn!("YT fallback timed out for synthetic track {}", track.id);
                        anyhow::bail!("Таймаут поиска трека на YouTube Music");
                    }
                }
            }
            anyhow::bail!(
                "Восстановленный трек недоступен — подключите базу FkCensorData в модуле Uncensor"
            );
        }

        // 4. Network stream (manifest audioSourceId / catalog Uncensor twin / YT Fallback & Uncut)
        let Some(cli) = self.client() else {
            if let Some(cached) = self.stream_cache.get_any_fallback(&track.id) {
                let badge = format!("CACHE {}", cached.codec.to_uppercase());
                return Ok((
                    local_file_play_request(
                        &track.id,
                        cached.path,
                        Some(cached.codec),
                        track.duration_ms,
                        (
                            track.r128.as_ref().map(|r| r.i).or(cached.r128_lufs),
                            track.r128.as_ref().map(|r| r.tp),
                        ),
                        start_playing,
                        cached_dj,
                    ),
                    badge,
                    None,
                ));
            }
            let mode = self.provider_mode();
            let yt_fallback_ok = mode.is_youtube_only()
                || (mode.uses_youtube()
                    && crate::uncensor::should_trigger_yt_fallback(
                        yt_enabled,
                        yt_settings.auto_fallback,
                        track,
                    ));
            if yt_fallback_ok {
                match tokio::time::timeout(
                    std::time::Duration::from_secs(6),
                    self.resolve_yt_fallback_for_track(track, start_playing, cached_dj),
                )
                .await
                {
                    Ok(Ok(res)) => return Ok(res),
                    Ok(Err(err)) => {
                        tracing::warn!(
                            "YT fallback failed for unauthenticated track {}: {err:#}",
                            track.id
                        );
                        return Err(err);
                    }
                    Err(_) => {
                        tracing::warn!(
                            "YT fallback timed out for unauthenticated track {}",
                            track.id
                        );
                        anyhow::bail!("Таймаут поиска трека на YouTube Music");
                    }
                }
            }
            anyhow::bail!("Не авторизован");
        };

        if auto_uncensor {
            let alt_source_id = active_manifest
                .as_ref()
                .and_then(|m| m.audio_source_ids.get(&track.id).cloned())
                .filter(|id| !id.is_empty() && id != &track.id);
            if let Some(alt_id) = alt_source_id
                && let Ok(info) = self
                    .fetch_file_info_resilient(&cli, &alt_id, effective_quality)
                    .await
                    && let Some(url) = info.best_url().map(|s| s.to_string()) {
                        let badge = info.badge();
                        let key_hex = if info.transport == "encraw" {
                            info.key.clone()
                        } else {
                            None
                        };
                        return Ok((
                            PlayTrackRequest {
                                track_id: track.id.clone(),
                                media: TrackMediaInput::EncrawUrl {
                                    url,
                                    key_hex,
                                    codec_hint: Some(info.codec.clone()),
                                },
                                duration_ms: resolved_dur_ms,
                                r128_lufs: track.r128.as_ref().map(|r| r.i),
                                r128_peak: track.r128.as_ref().map(|r| r.tp),
                                start_playing,
                                start_position_secs: 0.0,
                                dj_analysis: cached_dj,
                            },
                            badge,
                            Some("UNCENSOR".to_string()),
                        ));
                    }
        }

        let (stream_track_id, mut uncensor_badge) = if auto_uncensor {
            let (resolved, tag) =
                crate::uncensor::resolve_original_track(&cli, track, &self.uncensor_cache).await;
            (resolved.id, tag.map(|s| s.to_uppercase()))
        } else {
            (track.id.clone(), None)
        };
        let resolved_ym_twin_id = (stream_track_id != track.id).then_some(stream_track_id.as_str());

        // 4a. Auto-Fallback (`YT FALLBACK`) when YM marks the track unavailable & no YM twin exists
        if resolved_ym_twin_id.is_none()
            && crate::uncensor::should_trigger_yt_fallback(
                yt_enabled,
                yt_settings.auto_fallback,
                track,
            )
            && let Ok(Ok(res)) = tokio::time::timeout(
                std::time::Duration::from_secs(6),
                self.resolve_yt_fallback_for_track(track, start_playing, cached_dj.clone()),
            )
            .await
        {
            return Ok(res);
        }

        // 4b. Auto-Uncensor (`YT UNCUT`): ONLY for clean/censored YM tracks without a YM twin!
        // Intact YM tracks strictly remain in YM FLAC.
        if crate::uncensor::should_trigger_yt_uncensor(
            auto_uncensor,
            yt_enabled,
            yt_settings.auto_uncensor,
            track,
            resolved_ym_twin_id,
        ) {
            match tokio::time::timeout(
                std::time::Duration::from_secs(6),
                self.resolve_yt_uncut_for_track(track, start_playing, cached_dj.clone()),
            )
            .await
            {
                Ok(Ok(res)) => return Ok(res),
                Ok(Err(err)) => {
                    tracing::debug!(
                        "YT Uncut lookup skipped for track {} ({err}); using YM catalog",
                        track.id
                    );
                }
                Err(_) => {
                    tracing::debug!(
                        "YT Uncut lookup timed out for track {}; using YM catalog",
                        track.id
                    );
                }
            }
        }

        if let Some(cached) = self
            .stream_cache
            .get_exact(&stream_track_id, effective_quality)
        {
            let badge = format!("CACHE {}", cached.codec.to_uppercase());
            return Ok((
                local_file_play_request(
                    &track.id,
                    cached.path,
                    Some(cached.codec),
                    track.duration_ms,
                    (
                        track.r128.as_ref().map(|r| r.i),
                        track.r128.as_ref().map(|r| r.tp),
                    ),
                    start_playing,
                    cached_dj,
                ),
                badge,
                uncensor_badge,
            ));
        }

        let info_res = if stream_track_id != track.id {
            match self
                .fetch_file_info_resilient(&cli, &stream_track_id, effective_quality)
                .await
            {
                Ok(info) => Ok(info),
                Err(err) => {
                    tracing::warn!(
                        "Uncensor twin {} failed for track {} ({err}); falling back to catalog track",
                        stream_track_id,
                        track.id
                    );
                    self.uncensor_cache.write().insert(track.id.clone(), None);
                    uncensor_badge = None;
                    self.fetch_file_info_resilient(&cli, &track.id, effective_quality)
                        .await
                }
            }
        } else {
            match self
                .fetch_file_info_resilient(&cli, &track.id, effective_quality)
                .await
            {
                Ok(info) => Ok(info),
                Err(primary_err) => {
                    if let Some(sub) = track
                        .substituted
                        .as_deref()
                        .filter(|s| !s.id.is_empty() && s.id != track.id)
                    {
                        match self
                            .fetch_file_info_resilient(&cli, &sub.id, effective_quality)
                            .await
                        {
                            Ok(info) => {
                                uncensor_badge = Some("ORIGINAL".to_string());
                                Ok(info)
                            }
                            Err(_) => Err(primary_err),
                        }
                    } else {
                        Err(primary_err)
                    }
                }
            }
        };
        let info = match info_res {
            Ok(i) => i,
            Err(err) => {
                let raw_err = err.to_string();
                let has_plus = self
                    .state
                    .read()
                    .account
                    .as_ref()
                    .map(|a| a.has_active_plus())
                    .unwrap_or(true);
                let is_fatal_unavail = !is_transient_load_error(&raw_err)
                    && !raw_err.contains("Не авторизован")
                    && !raw_err.contains("HTTP 401")
                    && (has_plus || !raw_err.contains("no-rights"));
                if is_fatal_unavail
                    && yt_enabled
                    && yt_settings.auto_fallback
                    && let Ok(Ok(res)) = tokio::time::timeout(
                        std::time::Duration::from_secs(6),
                        self.resolve_yt_fallback_for_track(track, start_playing, cached_dj.clone()),
                    )
                    .await
                {
                    return Ok(res);
                }
                if is_transient_load_error(&raw_err)
                    && let Some(cached) = self
                        .stream_cache
                        .get_any_fallback(&stream_track_id)
                        .or_else(|| self.stream_cache.get_any_fallback(&track.id))
                {
                    let badge = format!("CACHE {}", cached.codec.to_uppercase());
                    return Ok((
                        local_file_play_request(
                            &track.id,
                            cached.path,
                            Some(cached.codec),
                            track.duration_ms,
                            (
                                track.r128.as_ref().map(|r| r.i).or(cached.r128_lufs),
                                track.r128.as_ref().map(|r| r.tp),
                            ),
                            start_playing,
                            cached_dj,
                        ),
                        badge,
                        uncensor_badge,
                    ));
                }
                return Err(err);
            }
        };
        let url = info
            .best_url()
            .ok_or_else(|| anyhow::anyhow!("Пустой URL аудиопотока"))?
            .to_string();
        let badge = info.badge();
        let key_hex = if info.transport == "encraw" {
            info.key.clone()
        } else {
            None
        };
        Ok((
            PlayTrackRequest {
                track_id: track.id.clone(),
                media: TrackMediaInput::EncrawUrl {
                    url,
                    key_hex,
                    codec_hint: Some(info.codec.clone()),
                },
                duration_ms: track.duration_ms,
                r128_lufs: track.r128.as_ref().map(|r| r.i),
                r128_peak: track.r128.as_ref().map(|r| r.tp),
                start_playing,
                start_position_secs: 0.0,
                dj_analysis: cached_dj,
            },
            badge,
            uncensor_badge,
        ))
    }


    fn insert_yt_to_ym_cache(&self, vid: &str, value: Option<Track>) {
        const MAX_ENTRIES: usize = 512;
        const EVICT_BATCH: usize = 128;
        let mut cache = self.yt_to_ym_cache.write();
        if !cache.contains_key(vid) && cache.len() >= MAX_ENTRIES {
            // Evict negative cache entries first so positive YM matches survive longer.
            cache.retain(|_, v| v.is_some());
            if cache.len() >= MAX_ENTRIES {
                let drop_keys: Vec<String> = cache.keys().take(EVICT_BATCH).cloned().collect();
                for k in drop_keys {
                    cache.remove(&k);
                }
            }
        }
        cache.insert(vid.to_string(), value);
    }

    pub(crate) async fn find_matching_ym_track_for_yt(
        &self,
        cli: &NoctuneApiClient,
        yt_track: &Track,
        vid: &str,
    ) -> Option<Track> {
        if let Some(cached) = self.yt_to_ym_cache.read().get(vid).cloned() {
            match cached {
                Some(tr) => {
                    let blocked = {
                        let st = self.state.read();
                        Self::is_track_blocked_in_state(&st, &tr)
                            || st.unavailable_track_ids.contains(&tr.id)
                    };
                    if !blocked {
                        return Some(tr);
                    }
                    self.yt_to_ym_cache.write().remove(vid);
                }
                None => return None,
            }
        }
        // Check persisted canonical link first (zero network latency!).
        let (canonical_link, cached_ym_track) = {
            let cache = self.cache.clone();
            let vid_owned = vid.to_string();
            tokio::task::spawn_blocking(move || {
                let link = cache.get_canonical_link_for_yt(&vid_owned);
                let tr = link
                    .as_ref()
                    .filter(|l| {
                        !l.ym_track_id.is_empty()
                            && !l.ym_track_id.starts_with(noctune_api::YT_ID_PREFIX)
                    })
                    .and_then(|l| cache.get_track(&l.ym_track_id));
                (link, tr)
            })
            .await
            .ok()
            .unwrap_or((None, None))
        };
        if let Some(link) = canonical_link
            && !link.ym_track_id.is_empty()
            && !link.ym_track_id.starts_with(noctune_api::YT_ID_PREFIX)
        {
            if let Some(tr) = cached_ym_track
                && tr.available
            {
                let blocked = {
                    let st = self.state.read();
                    Self::is_track_blocked_in_state(&st, &tr)
                        || st.unavailable_track_ids.contains(&tr.id)
                };
                if !blocked {
                    self.insert_yt_to_ym_cache(vid, Some(tr.clone()));
                    return Some(tr);
                }
            }
            if let Ok(Ok(fetched)) = tokio::time::timeout(
                std::time::Duration::from_secs(3),
                cli.get_tracks(std::slice::from_ref(&link.ym_track_id)),
            )
            .await
                && let Some(tr) = fetched.into_iter().next()
                && tr.available
            {
                let blocked = {
                    let st = self.state.read();
                    Self::is_track_blocked_in_state(&st, &tr)
                        || st.unavailable_track_ids.contains(&tr.id)
                };
                if !blocked {
                    let cache = self.cache.clone();
                    let tr_save = tr.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = cache.upsert_tracks(std::slice::from_ref(&tr_save));
                    })
                    .await;
                    self.insert_yt_to_ym_cache(vid, Some(tr.clone()));
                    return Some(tr);
                }
            }
        }

        let clean_artist = clean_yt_artist_for_ym(&yt_track.artist_names());
        let clean_title = clean_yt_title_for_ym(&yt_track.display_title());
        let query = if clean_artist.is_empty() || clean_artist == "Неизвестный исполнитель" {
            clean_title.clone()
        } else {
            format!("{clean_artist} {clean_title}")
        };
        if query.trim().is_empty() {
            self.insert_yt_to_ym_cache(vid, None);
            return None;
        }

        let search_res = tokio::time::timeout(
            std::time::Duration::from_secs(4),
            cli.search(&query, "track", 0),
        )
        .await;
        let Ok(Ok(resp)) = search_res else {
            return None;
        };
        let candidates = resp.tracks.map(|t| t.results).unwrap_or_default();
        let best = {
            let st = self.state.read();
            candidates
                .into_iter()
                .filter(|c| {
                    !Self::is_track_blocked_in_state(&st, c)
                        && !st.unavailable_track_ids.contains(&c.id)
                })
                .filter_map(|c| score_ym_candidate_for_yt(yt_track, &c).map(|sc| (sc, c)))
                .max_by_key(|(sc, _)| *sc)
                .map(|(_, c)| c)
        };
        if let Some(ref ym) = best {
            let cache = self.cache.clone();
            let ym_save = ym.clone();
            let vid_owned = vid.to_string();
            let norm_artist = noctune_cache::normalize_match_text(&clean_artist);
            let norm_title = noctune_cache::normalize_match_text(&clean_title);
            let yt_duration_ms = yt_track.duration_ms;
            let _ = tokio::task::spawn_blocking(move || {
                let _ = cache.upsert_tracks(std::slice::from_ref(&ym_save));
                if cache.get_canonical_link_for_yt(&vid_owned).is_none() {
                    let _ = cache.upsert_canonical_link(&CanonicalTrackLink {
                        ym_track_id: ym_save.id.clone(),
                        yt_video_id: vid_owned,
                        isrc: None,
                        norm_artist,
                        norm_title,
                        ym_duration_ms: ym_save.duration_ms,
                        yt_duration_ms,
                        link_kind: CanonicalLinkKind::Version,
                        yt_codec: None,
                        yt_bitrate_kbps: None,
                        updated_at: chrono::Utc::now().timestamp(),
                    });
                }
            })
            .await;
            tracing::info!(
                yt_vid = %vid,
                ym_id = %ym.id,
                title = %ym.display_title(),
                "Matched YouTube track to Yandex Music catalog (YM-first)"
            );
        }
        self.insert_yt_to_ym_cache(vid, best.clone());
        best
    }

    #[allow(clippy::too_many_arguments)]
    async fn resolve_ym_stream_for_yt_track(
        &self,
        cli: &NoctuneApiClient,
        yt_track: &Track,
        ym_track: &Track,
        auto_uncensor: bool,
        effective_quality: AudioQuality,
        start_playing: bool,
        cached_dj: Option<noctune_audio::TrackDjAnalysis>,
    ) -> Result<(PlayTrackRequest, String, Option<String>)> {
        let (stream_track_id, uncensor_badge) = if auto_uncensor {
            let (resolved, tag) =
                crate::uncensor::resolve_original_track(cli, ym_track, &self.uncensor_cache).await;
            (resolved.id, tag.map(|s| s.to_uppercase()))
        } else {
            (ym_track.id.clone(), None)
        };
        if let Some(cached) = self
            .stream_cache
            .get_exact(&stream_track_id, effective_quality)
        {
            let badge = format!("CACHE {}", cached.codec.to_uppercase());
            return Ok((
                local_file_play_request(
                    &yt_track.id,
                    cached.path,
                    Some(cached.codec),
                    if ym_track.duration_ms > 0 {
                        ym_track.duration_ms
                    } else {
                        yt_track.duration_ms
                    },
                    (
                        ym_track.r128.as_ref().map(|r| r.i).or(cached.r128_lufs),
                        ym_track.r128.as_ref().map(|r| r.tp),
                    ),
                    start_playing,
                    cached_dj,
                ),
                badge,
                uncensor_badge,
            ));
        }

        let info = self
            .fetch_file_info_resilient(cli, &stream_track_id, effective_quality)
            .await?;
        let url = info
            .best_url()
            .ok_or_else(|| anyhow::anyhow!("Пустой URL аудиопотока"))?
            .to_string();
        let badge = info.badge();
        let key_hex = if info.transport == "encraw" {
            info.key.clone()
        } else {
            None
        };
        Ok((
            PlayTrackRequest {
                track_id: yt_track.id.clone(),
                media: TrackMediaInput::EncrawUrl {
                    url,
                    key_hex,
                    codec_hint: Some(info.codec.clone()),
                },
                duration_ms: if ym_track.duration_ms > 0 {
                    ym_track.duration_ms
                } else {
                    yt_track.duration_ms
                },
                r128_lufs: ym_track.r128.as_ref().map(|r| r.i),
                r128_peak: ym_track.r128.as_ref().map(|r| r.tp),
                start_playing,
                start_position_secs: 0.0,
                dj_analysis: cached_dj,
            },
            badge,
            uncensor_badge,
        ))
    }

    pub(super) fn play_current_index<'a>(
        self: &'a Arc<Self>,
        start_playing: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(self.play_current_index_inner(start_playing, 0.0, false))
    }

    pub(super) fn play_current_index_auto_skip<'a>(
        self: &'a Arc<Self>,
        start_playing: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(self.play_current_index_inner(start_playing, 0.0, true))
    }

    pub(super) async fn play_current_index_at(
        self: &Arc<Self>,
        start_playing: bool,
        start_position_secs: f64,
    ) {
        self.play_current_index_inner(start_playing, start_position_secs, false)
            .await;
    }

    async fn play_current_index_inner(
        self: &Arc<Self>,
        start_playing: bool,
        start_position_secs: f64,
        auto_skip_on_wave_err: bool,
    ) {
        self.cancel_clock_sync();
        let my_load_gen = self
            .load_generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        let my_gen = self
            .play_generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        let mut effective_start_playing = start_playing;
        let (target_idx, track) = {
            let mut st = self.state.write();
            let len = st.queue.len();
            if len == 0 {
                return;
            }
            let start_idx = st.queue_index.min(len - 1);
            if !Self::is_track_blocked_in_state(&st, &st.queue[start_idx]) {
                (start_idx, st.queue[start_idx].clone())
            } else {
                let mut found = None;
                for idx in (start_idx + 1)..len {
                    if !Self::is_track_blocked_in_state(&st, &st.queue[idx]) {
                        found = Some((idx, st.queue[idx].clone()));
                        break;
                    }
                }
                if found.is_none() && st.repeat == RepeatMode::Playlist {
                    for idx in 0..start_idx {
                        if !Self::is_track_blocked_in_state(&st, &st.queue[idx]) {
                            found = Some((idx, st.queue[idx].clone()));
                            break;
                        }
                    }
                }
                match found {
                    Some((idx, tr)) => {
                        st.queue_index = idx;
                        (idx, tr)
                    }
                    None => {
                        drop(st);
                        self.pause();
                        self.emit(CoreNotification::Toast(
                            "Все треки в очереди в чёрном списке".into(),
                        ));
                        return;
                    }
                }
            }
        };

        // Mark an async track load in-flight so tick()'s safety-net NEVER rewinds queue_index
        // back to the previous track while resolve_track_request() is awaiting network!
        self.loading_inflight
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        let _load_guard = LoadGuard(self.loading_inflight.clone());

        // Scrobble previous track if any
        self.report_previous_play(false).await;
        if self.load_generation.load(std::sync::atomic::Ordering::Acquire) != my_load_gen {
            return;
        }
        if self.play_generation.load(std::sync::atomic::Ordering::Acquire) != my_gen {
            // Do NOT abort after queue_index was already mutated by the caller; instead adopt
            // the latest play/pause intent so current_track and AudioEngine stay in sync.
            effective_start_playing = self.state.read().is_playing;
        }

        *self.play_session_id.write() = Uuid::new_v4().to_string();
        {
            let mut rec = self.mid_track_recovery.write();
            if rec.0.as_deref() != Some(track.id.as_str()) {
                *rec = (None, 0);
            }
        }
        // Preserve AudioEngine's already-opened (or in-flight) `preloaded` decoder whenever the
        // user manually skips onto the preloaded next track — turning Next into an instant ~10ms
        // handoff instead of throwing away GVS warmup + Symphonia probing and re-resolving!
        let (matching_preload, clear_preload_audio) = {
            let mut pre_id = self.preloaded_track_id.write();
            if pre_id.as_deref() == Some(track.id.as_str()) {
                let mut pre_meta = self.preloaded_track_meta.write();
                let badges_opt = self.preloaded_track_badges.write().take();
                let req_opt = self.next_track_req.write().take();
                *pre_id = None;
                *pre_meta = None;
                if let (Some(mut req), Some((bid, badge, unc_badge, _origin))) =
                    (req_opt, badges_opt)
                    && bid == track.id
                {
                    req.start_playing = effective_start_playing;
                    (Some((req, badge, unc_badge)), false)
                } else {
                    // `maybe_preload_next` is still resolving this exact track in-flight: clear
                    // core preload markers WITHOUT sending ClearPreload so AudioEngine stays intact
                    // while single-flight dedup joins the active resolution cleanly.
                    (None, false)
                }
            } else {
                (None, true)
            }
        };
        if clear_preload_audio {
            self.clear_preload_sync();
        }
        // Immediately invalidate the outgoing track's live audio clock BEFORE async URL resolution
        // so seekbars & lyrics never render the previous track's position against the new duration.
        let audio_load_gen = self.audio.prepare_track_switch();

        {
            let dur = track.duration_secs();
            let initial_pos = clamp_start_pos(start_position_secs, dur);
            let mut st = self.state.write();
            st.queue_index = st
                .queue
                .get(target_idx)
                .is_some_and(|t| t.id == track.id)
                .then_some(target_idx)
                .or_else(|| st.queue.iter().position(|t| t.id == track.id))
                .unwrap_or_else(|| st.queue_index.min(st.queue.len().saturating_sub(1)));
            st.current_track = Some(track.clone());
            st.is_playing = effective_start_playing;
            st.is_buffering = effective_start_playing;
            st.position_secs = initial_pos;
            st.duration_secs = dur;
            st.last_error = None;
            st.ab_loop_a = None;
            st.ab_loop_b = None;
            st.quality_badge.clear();
            st.current_track_uncensor_badge = None;
            st.current_playback_origin = if track.is_youtube() {
                PlaybackOrigin::Yt
            } else {
                PlaybackOrigin::YmFlac
            };
            st.current_cover_path = track
                .cover_url(300)
                .and_then(|u| self.cover_map.read().get(&u).cloned());
        }

        // Notify connected controllers IMMEDIATELY that track switching/buffering started
        // instead of waiting for network URL resolution to finish.
        self.tick_wake.notify_one();
        self.publish_connect_state();

        // Lazily hydrate upcoming tracks on advance/jump (essential on headless/lite speakers
        // where initial queue hydration is capped to a small window around the start index).
        if track.is_placeholder() || self.is_headless_speaker || cfg!(feature = "lite") {
            let q_len = self.state.read().queue.len();
            let end = (target_idx + 5).min(q_len);
            if target_idx < end {
                self.hydrate_queue_range(target_idx..end);
            }
        }

        // Cache cover in background (for GUI + local file:// MPRIS artUrl)
        if let Some(cover_url) = track.cover_url(300) {
            self.request_cover(cover_url);
        }
        if effective_start_playing {
            if self
                .app_in_background
                .load(std::sync::atomic::Ordering::Acquire)
                && self.playback_target().is_local()
            {
                self.connect.set_backgrounded(true, true);
            }
            noctune_os_media::mobile_bridge::request_playback_service_start();
        }
        // Trigger background Wave refill early so rapid skips never exhaust the queue.
        self.maybe_refill_rotor_bg();

        if self.is_headless_speaker || cfg!(feature = "lite") {
            noctune_audio::trim_process_heap();
        }

        let resolved_res = if let Some(pre) = matching_preload {
            Ok(pre)
        } else {
            self.resolve_track_request(&track, effective_start_playing).await
        };

        match resolved_res {
            Ok((mut req, badge, uncensor_badge)) => {
                // Drop stale async load if a newer skip, stop, or logout superseded us.
                if self.load_generation.load(std::sync::atomic::Ordering::Acquire) != my_load_gen {
                    return;
                }
                if self.play_generation.load(std::sync::atomic::Ordering::Acquire) != my_gen {
                    // Downgrade/upgrade play state rather than aborting after queue_index switched,
                    // so current_track and AudioEngine stay loaded with the target track.
                    let wants_play = self.state.read().is_playing;
                    effective_start_playing = wants_play;
                    req.start_playing = wants_play;
                }
                if start_position_secs.is_finite() && start_position_secs > 0.0 {
                    let dur = if req.duration_ms > 0 {
                        req.duration_ms as f64 / 1000.0
                    } else {
                        track.duration_secs()
                    };
                    req.start_position_secs = clamp_start_pos(start_position_secs, dur);
                }
                self.commit_and_start_track(
                    my_load_gen,
                    target_idx,
                    &track,
                    effective_start_playing,
                    req,
                    badge,
                    uncensor_badge,
                    audio_load_gen,
                );
            }
            Err(e) => {
                self.handle_track_load_error(
                    my_load_gen,
                    my_gen,
                    &track,
                    effective_start_playing,
                    start_position_secs,
                    auto_skip_on_wave_err,
                    e,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn commit_and_start_track(
        self: &Arc<Self>,
        my_load_gen: u64,
        target_idx: usize,
        track: &Track,
        effective_start_playing: bool,
        req: PlayTrackRequest,
        badge: String,
        uncensor_badge: Option<String>,
        audio_load_gen: u64,
    ) -> bool {
        let start_pos = req.start_position_secs;
        {
            let mut st = self.state.write();
            if self.load_generation.load(std::sync::atomic::Ordering::Acquire) != my_load_gen {
                return false;
            }
            // Verify track.id against queue so a concurrent remove_queue_item_local cannot be overwritten.
            st.queue_index = st
                .queue
                .get(target_idx)
                .is_some_and(|t| t.id == track.id)
                .then_some(target_idx)
                .or_else(|| st.queue.iter().position(|t| t.id == track.id))
                .unwrap_or_else(|| st.queue_index.min(st.queue.len().saturating_sub(1)));
            let hydrated_cur = st
                .queue
                .get(st.queue_index)
                .filter(|t| t.id == track.id && !t.is_placeholder())
                .cloned()
                .or_else(|| {
                    st.current_track
                        .as_ref()
                        .filter(|t| t.id == track.id && !t.is_placeholder())
                        .cloned()
                })
                .unwrap_or_else(|| track.clone());
            let cur_dur = hydrated_cur.duration_secs();
            st.current_track = Some(hydrated_cur);
            if req.duration_ms > 0 {
                st.duration_secs = req.duration_ms as f64 / 1000.0;
            } else if cur_dur > 0.0 {
                st.duration_secs = cur_dur;
            }
            st.current_playback_origin =
                infer_playback_origin(track, &badge, uncensor_badge.as_deref());
            st.quality_badge = badge;
            st.current_track_uncensor_badge = uncensor_badge;
            st.position_secs = start_pos;
            st.is_playing = effective_start_playing;
            if !effective_start_playing {
                st.is_buffering = false;
            }
            st.dj_neural_status.clear();
        }
        let req_copy = req.clone();
        let is_network_media = req_copy.media.is_network();
        if !self.audio.load_track_for_switch(req, audio_load_gen) {
            if self.load_generation.load(std::sync::atomic::Ordering::Acquire) != my_load_gen {
                return false;
            }
            let audio_err = self
                .audio
                .snapshot()
                .last_error
                .unwrap_or_else(|| "Не удалось открыть аудиоустройство".to_string());
            let msg = format!("Не удалось воспроизвести «{}»: {audio_err}", track.title);
            {
                let mut st = self.state.write();
                st.is_playing = false;
                st.is_buffering = false;
                st.last_error = Some(msg.clone());
            }
            self.tick_wake.notify_one();
            self.publish_connect_state();
            self.emit(CoreNotification::Toast(msg));
            return false;
        }
        // Record local history only after AudioEngine accepted the track, off the async worker thread.
        if !self.is_headless_speaker {
            let me_hist = self.clone();
            let tr_hist = track.clone();
            self.rt_handle.spawn(async move {
                let cache = me_hist.cache.clone();
                if let Ok(hist) = tokio::task::spawn_blocking(move || {
                    let _ = cache.record_history(&tr_hist);
                    cache.load_history(100)
                })
                .await
                {
                    me_hist.state.write().history_tracks = hist;
                }
            });
        }
        self.wave_consecutive_err_skips
            .store(0, std::sync::atomic::Ordering::Release);
        self.current_track_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.kill_neural_worker();
        self.spawn_dj_analyze(&req_copy);
        *self.active_track_req.write() = Some(req_copy);
        *self.next_track_req.write() = None;
        if effective_start_playing {
            noctune_os_media::mobile_bridge::request_playback_service_start();
        }
        self.tick_wake.notify_one();
        self.save_session_at(Some(start_pos));
        self.trigger_dynamic_lights_for_track(track);
        self.broadcast_jam_state_if_host();
        self.publish_connect_state();
        self.publish_connect_queue_window();
        self.send_rotor_feedback("trackStarted", &track.id, None);
        self.maybe_refill_rotor_bg();
        let me_mpris = self.clone();
        self.rt_handle.spawn(async move {
            me_mpris.push_mpris_now().await;
        });
        let me_preload = self.clone();
        self.rt_handle.spawn(async move {
            if me_preload
                .load_generation
                .load(std::sync::atomic::Ordering::Acquire)
                == my_load_gen
            {
                me_preload.maybe_preload_next().await;
            }
        });
        self.spawn_lookahead_prefetch(is_network_media);
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_track_load_error(
        self: &Arc<Self>,
        my_load_gen: u64,
        my_gen: u64,
        track: &Track,
        effective_start_playing: bool,
        start_position_secs: f64,
        auto_skip_on_wave_err: bool,
        e: anyhow::Error,
    ) {
        if self.load_generation.load(std::sync::atomic::Ordering::Acquire) != my_load_gen {
            return;
        }
        // Silence the outgoing track immediately so it cannot keep playing or emit a
        // spurious `finished_now` auto-advance after this track fails to resolve.
        self.audio.send(AudioCommand::Stop);
        let raw = e.to_string();
        let is_no_rights = raw.contains("no-rights") || raw.contains("track-download-info-error");
        let transient_err = is_transient_load_error(&raw);
        let (has_plus, yt_logged_in) = {
            let st = self.state.read();
            (
                st.account
                    .as_ref()
                    .map(|a| a.has_active_plus())
                    .unwrap_or(true),
                !st.settings.yt_music.cookie_header.trim().is_empty()
                    || !st.settings.yt_music.oauth_token.trim().is_empty(),
            )
        };
        let is_yt_login_err = track.is_youtube()
            && (is_yt_auth_or_bot_error(&raw)
                || (!yt_logged_in && raw.contains("playability=UNPLAYABLE")));
        let msg = if is_no_rights && !has_plus {
            "Для прослушивания нужна подписка Яндекс Плюс".to_string()
        } else if is_no_rights {
            format!(
                "«{}» заблокирован или недоступен в Яндекс Музыке (нет прав)",
                track.title
            )
        } else if is_yt_login_err {
            if yt_logged_in {
                if cfg!(any(target_os = "android", target_os = "ios")) {
                    format!(
                        "«{}»: YouTube отклонил сессию или IP — проверь аккаунт или VPN в Настройках → YouTube Music",
                        track.title
                    )
                } else {
                    format!(
                        "«{}»: сессия YouTube устарела — нажми «Войти из браузера» в Настройках → YouTube Music",
                        track.title
                    )
                }
            } else {
                format!(
                    "«{}»: YouTube требует вход в аккаунт (Настройки → YouTube Music)",
                    track.title
                )
            }
        } else if effective_start_playing && transient_err {
            "Нет сети — продолжу автоматически при подключении".to_string()
        } else {
            let clean: String = raw.chars().take(120).collect();
            if raw.chars().count() > 120 {
                format!("Не удалось загрузить «{}»: {clean}…", track.title)
            } else {
                format!("Не удалось загрузить «{}»: {clean}", track.title)
            }
        };
        tracing::error!("Track load failed ({}): {raw}", track.id);
        crate::diagnostics::record_diag_event(
            "track_load_err",
            format!("id={} err={raw}", track.id),
        );
        let is_wave_active = {
            let mut st = self.state.write();
            // Only mark genuine Yandex Music copyright/no-rights blocks in `unavailable_track_ids`
            // (rendered in UI as a red "Заблокирован" badge). Never mark YouTube auth/stream
            // failures as "Заблокирован".
            if is_no_rights && has_plus && !track.is_youtube() {
                st.unavailable_track_ids.insert(track.id.clone());
            }
            st.is_buffering = false;
            st.is_playing = false;
            st.last_error = Some(msg.clone());
            st.wave_active
        };
        self.tick_wake.notify_one();
        self.publish_connect_state();
        if should_auto_skip_wave_error(
            auto_skip_on_wave_err,
            effective_start_playing,
            transient_err,
            is_wave_active,
            is_yt_login_err,
        ) {
            let skips = self
                .wave_consecutive_err_skips
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                + 1;
            if skips <= 5 {
                tracing::warn!(
                    track_id = %track.id,
                    skips,
                    "Skipping unplayable Wave track automatically"
                );
                if skips == 1 {
                    self.emit(CoreNotification::Toast(format!(
                        "«{}» недоступен — пропускаю",
                        track.title
                    )));
                }
                let me_skip = self.clone();
                self.rt_handle.spawn(async move {
                    if me_skip
                        .load_generation
                        .load(std::sync::atomic::Ordering::Acquire)
                        == my_load_gen
                    {
                        me_skip.advance_track_local(true).await;
                    }
                });
                return;
            }
            self.wave_consecutive_err_skips
                .store(0, std::sync::atomic::Ordering::Release);
        }
        self.emit(CoreNotification::Toast(msg));
        if effective_start_playing && transient_err {
            noctune_audio::record_network_issue();
            self.spawn_auto_reconnect(my_load_gen, my_gen, track.clone(), start_position_secs);
        }
    }

    /// Background single-worker prefetcher caching the current track + next 2 tracks to disk
    /// (`stream_cache`) so driving through tunnels / dead zones plays seamlessly.
    pub(super) fn spawn_lookahead_prefetch(self: &Arc<Self>, current_is_network: bool) {
        if self.is_headless_speaker || cfg!(feature = "lite") {
            let _ = current_is_network;
            return;
        }
        let my_gen = self
            .prefetch_gen
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
            + 1;
        let (targets, cur_track_id, configured_q, adaptive_q) = {
            let st = self.state.read();
            let mut list: Vec<Track> = Vec::with_capacity(4);
            if !st.queue.is_empty() {
                let start = st.queue_index.min(st.queue.len() - 1);
                // Prioritize UPCOMING tracks (+1, +2, +3) FIRST so skipping feels instant (URLs
                // pre-warm past Google's ~2.5s GVS activation window and disk-cache before Next!),
                // then cache the currently playing track last (it already has RAM readahead).
                let cur_opt = st.queue.get(start).cloned();
                for tr in st.queue.iter().skip(start + 1) {
                    if tr.id.starts_with("generative:")
                        || Self::is_track_blocked_in_state(&st, tr)
                        || st.settings.modules.local_audio_overrides.contains_key(&tr.id)
                    {
                        continue;
                    }
                    if !list.iter().any(|x| x.id == tr.id) {
                        list.push(tr.clone());
                        if list.len() >= 3 {
                            break;
                        }
                    }
                }
                if let Some(cur_tr) = cur_opt
                    && !cur_tr.id.starts_with("generative:")
                    && !Self::is_track_blocked_in_state(&st, &cur_tr)
                    && !st
                        .settings
                        .modules
                        .local_audio_overrides
                        .contains_key(&cur_tr.id)
                    && !list.iter().any(|x| x.id == cur_tr.id)
                {
                    list.push(cur_tr);
                }
            }
            (
                list,
                st.current_track.as_ref().map(|t| t.id.clone()),
                self.locked_quality.unwrap_or(st.settings.quality),
                st.settings.adaptive_quality && self.locked_quality.is_none(),
            )
        };
        if targets.is_empty() {
            return;
        }
        let me = self.clone();
        self.rt_handle.spawn(async move {
            let _lock = me.prefetch_lock.lock().await;
            if me.prefetch_gen.load(std::sync::atomic::Ordering::Acquire) != my_gen {
                return;
            }
            let has_yt_targets = targets.iter().any(|t| t.is_youtube());
            if current_is_network && !has_yt_targets {
                // Give the active stream a brief head start so it opens instantaneously.
                for _ in 0..15 {
                    if me.prefetch_gen.load(std::sync::atomic::Ordering::Acquire) != my_gen {
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            } else if current_is_network {
                // Short 250ms head start for YT queues so URL pre-warming starts right away and
                // upcoming tracks pass GVS's ~2.5s activation window before the user clicks Next.
                for _ in 0..5 {
                    if me.prefetch_gen.load(std::sync::atomic::Ordering::Acquire) != my_gen {
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            }
            let cli_opt = me.client();
            let yt_enabled = me.is_youtube_enabled();
            let cancel = || me.prefetch_gen.load(std::sync::atomic::Ordering::Acquire) != my_gen;

            // Phase 1 for YT queues: quickly pre-resolve stream URLs for upcoming tracks (+1, +2, +3)
            // BEFORE downloading multi-megabyte files to disk, so every upcoming track's URL ages
            // past Google's ~2.5s GVS warmup window in the background!
            if yt_enabled && has_yt_targets && cli_opt.is_none() {
                for target in targets.iter().take(3) {
                    if cancel() {
                        return;
                    }
                    let Some(vid) = target.youtube_video_id() else {
                        continue;
                    };
                    if me.cache.get_offline_track(&target.id).is_some() {
                        continue;
                    }
                    let yt_key = crate::stream_cache::yt_stream_cache_key(vid);
                    if me.stream_cache.get_exact(&yt_key, AudioQuality::High).is_some() {
                        continue;
                    }
                    let _ = me
                        .yt
                        .resolve_playable_m4a_or_opus_priority(vid, false)
                        .await;
                }
            }

            for target in targets {
                if me.prefetch_gen.load(std::sync::atomic::Ordering::Acquire) != my_gen {
                    return;
                }
                if me.cache.get_offline_track(&target.id).is_some() {
                    continue;
                }
                if let Some(vid) = target.youtube_video_id() {
                    // Prefer Yandex Music match for YT Wave tracks when YM is logged in!
                    if let Some(ref cli) = cli_opt
                        && let Some(ym_match) = me.find_matching_ym_track_for_yt(cli, &target, vid).await
                    {
                        let (effective_q, _) = select_effective_quality(
                            configured_q,
                            adaptive_q,
                            noctune_audio::estimated_bandwidth_bps(),
                            noctune_audio::had_recent_network_issue(120),
                        );
                        if me.stream_cache.get_exact(&ym_match.id, effective_q).is_none()
                            && let Ok(info) = me
                                .fetch_file_info_resilient(cli, &ym_match.id, effective_q)
                                .await
                            && me.prefetch_gen.load(std::sync::atomic::Ordering::Acquire) == my_gen
                            && let Some(url) = info.best_url().map(str::to_string)
                        {
                            let key_hex = if info.transport == "encraw" {
                                info.key.as_deref()
                            } else {
                                None
                            };
                            let _ = me
                                .stream_cache
                                .download_to_cache(
                                    &me.stream_http,
                                    &ym_match.id,
                                    effective_q,
                                    &url,
                                    key_hex,
                                    &info.codec,
                                    &cancel,
                                    cur_track_id.as_deref(),
                                )
                                .await;
                        }
                        continue;
                    }
                    if !yt_enabled {
                        continue;
                    }
                    let yt_key = crate::stream_cache::yt_stream_cache_key(vid);
                    if me.stream_cache.get_exact(&yt_key, AudioQuality::High).is_some() {
                        continue;
                    }
                    let Ok(resolved) = me
                        .yt
                        .resolve_playable_m4a_or_opus_priority(vid, false)
                        .await
                    else {
                        continue;
                    };
                    if me.prefetch_gen.load(std::sync::atomic::Ordering::Acquire) != my_gen {
                        return;
                    }
                    let yt_lufs = resolved.r128_lufs;
                    if let TrackMediaInput::YtStreamUrl {
                        url,
                        codec_hint,
                        proxy_url,
                        headers,
                        ..
                    } = resolved.media
                    {
                        let codec = codec_hint.as_deref().unwrap_or("m4a");
                        match me
                            .stream_cache
                            .download_to_cache_routed(
                                None,
                                proxy_url.as_deref(),
                                &headers,
                                &yt_key,
                                AudioQuality::High,
                                &url,
                                None,
                                codec,
                                &cancel,
                                cur_track_id.as_deref(),
                            )
                            .await
                        {
                            Ok(entry) => {
                                if yt_lufs.is_some() {
                                    me.stream_cache
                                        .set_entry_r128_lufs(&yt_key, entry.tier, yt_lufs);
                                }
                                tracing::debug!(
                                    "Lookahead cached YT track {} ({:?}, {} bytes)",
                                    yt_key,
                                    entry.tier,
                                    entry.size_bytes
                                );
                            }
                            Err(e) => {
                                tracing::debug!(
                                    "Lookahead YT cache skipped for {}: {e:#}",
                                    yt_key
                                );
                            }
                        }
                    }
                    continue;
                }
                let Some(ref cli) = cli_opt else {
                    continue;
                };
                let (effective_q, _) = select_effective_quality(
                    configured_q,
                    adaptive_q,
                    noctune_audio::estimated_bandwidth_bps(),
                    noctune_audio::had_recent_network_issue(120),
                );
                if me.stream_cache.get_exact(&target.id, effective_q).is_some() {
                    continue;
                }
                let Ok(info) = me
                    .fetch_file_info_resilient(cli, &target.id, effective_q)
                    .await
                else {
                    continue;
                };
                if me.prefetch_gen.load(std::sync::atomic::Ordering::Acquire) != my_gen {
                    return;
                }
                let Some(url) = info.best_url().map(str::to_string) else {
                    continue;
                };
                let key_hex = if info.transport == "encraw" {
                    info.key.as_deref()
                } else {
                    None
                };
                match me
                    .stream_cache
                    .download_to_cache(
                        &me.stream_http,
                        &target.id,
                        effective_q,
                        &url,
                        key_hex,
                        &info.codec,
                        &cancel,
                        cur_track_id.as_deref(),
                    )
                    .await
                {
                    Ok(entry) => {
                        tracing::debug!(
                            "Lookahead cached track {} ({:?}, {} bytes)",
                            target.id,
                            entry.tier,
                            entry.size_bytes
                        );
                    }
                    Err(e) => {
                        tracing::debug!("Lookahead cache skipped for {}: {e:#}", target.id);
                    }
                }
            }
        });
    }

    fn spawn_auto_reconnect(
        self: &Arc<Self>,
        expected_load_gen: u64,
        expected_play_gen: u64,
        track: Track,
        resume_pos: f64,
    ) {
        let me = self.clone();
        self.rt_handle.spawn(async move {
            const DELAYS_SECS: [u64; 8] = [3, 5, 8, 12, 15, 20, 25, 30];
            for attempt in 0..20usize {
                let wait_secs = DELAYS_SECS[attempt.min(DELAYS_SECS.len() - 1)];
                for _ in 0..(wait_secs * 2) {
                    if me.load_generation.load(std::sync::atomic::Ordering::Acquire)
                        != expected_load_gen
                        || me.play_generation.load(std::sync::atomic::Ordering::Acquire)
                            != expected_play_gen
                    {
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
                if me.load_generation.load(std::sync::atomic::Ordering::Acquire)
                    != expected_load_gen
                    || me.play_generation.load(std::sync::atomic::Ordering::Acquire)
                        != expected_play_gen
                {
                    return;
                }
                match me.resolve_track_request(&track, true).await {
                    Ok((mut req, badge, uncensor_badge)) => {
                        if me.play_generation.load(std::sync::atomic::Ordering::Acquire)
                            != expected_play_gen
                        {
                            return;
                        }
                        let Ok(prev_gen) = me.load_generation.compare_exchange(
                            expected_load_gen,
                            expected_load_gen + 1,
                            std::sync::atomic::Ordering::AcqRel,
                            std::sync::atomic::Ordering::Acquire,
                        ) else {
                            return;
                        };
                        let my_load_gen = prev_gen + 1;
                        let target_idx = {
                            let st = me.state.read();
                            st.queue
                                .iter()
                                .position(|t| t.id == track.id)
                                .unwrap_or_else(|| st.queue_index.min(st.queue.len().saturating_sub(1)))
                        };
                        let dur = if req.duration_ms > 0 {
                            req.duration_ms as f64 / 1000.0
                        } else {
                            track.duration_secs()
                        };
                        req.start_position_secs = clamp_start_pos(resume_pos, dur);
                        let audio_load_gen = me.audio.prepare_track_switch();
                        let start_playing = me.play_generation.load(std::sync::atomic::Ordering::Acquire)
                            == expected_play_gen
                            || me.state.read().is_playing;
                        req.start_playing = start_playing;
                        if me.commit_and_start_track(
                            my_load_gen,
                            target_idx,
                            &track,
                            start_playing,
                            req,
                            badge,
                            uncensor_badge,
                            audio_load_gen,
                        ) {
                            crate::diagnostics::record_diag_event(
                                "auto_reconnect_ok",
                                format!("id={} attempt={}", track.id, attempt + 1),
                            );
                        }
                        return;
                    }
                    Err(err) => {
                        if !is_transient_load_error(&err.to_string()) {
                            return;
                        }
                    }
                }
            }
        });
    }

    pub(super) async fn maybe_preload_next(self: &Arc<Self>) {
        if self.is_headless_speaker || cfg!(feature = "lite") {
            self.clear_preload_sync();
            return;
        }
        let next_track = {
            let st = self.state.read();
            if st.sleep_after_current {
                None
            } else {
                let cur_id = st.current_track.as_ref().map(|t| t.id.as_str());
                if st.repeat == RepeatMode::Track {
                    st.queue
                        .get(st.queue_index)
                        .filter(|t| !Self::is_track_blocked_in_state(&st, t))
                        .cloned()
                } else {
                    let mut found = None;
                    if st.queue_index + 1 < st.queue.len() {
                        for tr in &st.queue[(st.queue_index + 1)..] {
                            if !Self::is_track_blocked_in_state(&st, tr)
                                && cur_id != Some(tr.id.as_str())
                            {
                                found = Some(tr.clone());
                                break;
                            }
                        }
                    }
                    let is_rotor_wave = st.wave_active && !st.wave_generative_active;
                    if found.is_none()
                        && !is_rotor_wave
                        && st.repeat == RepeatMode::Playlist
                        && !st.queue.is_empty()
                    {
                        for tr in st.queue.iter().take(st.queue_index + 1) {
                            if !Self::is_track_blocked_in_state(&st, tr)
                                && (st.queue.len() == 1 || cur_id != Some(tr.id.as_str()))
                            {
                                found = Some(tr.clone());
                                break;
                            }
                        }
                    }
                    found
                }
            }
        };
        let Some(next) = next_track else {
            self.clear_preload_sync();
            return;
        };
        if next.id.starts_with("generative:") {
            self.clear_preload_sync();
            return;
        }
        if self.preloaded_track_id.read().as_deref() == Some(next.id.as_str()) {
            return;
        }
        if self.preloaded_track_id.read().is_some() {
            self.clear_preload_sync();
        }
        *self.preloaded_track_id.write() = Some(next.id.clone());
        *self.preloaded_track_meta.write() = Some(next.clone());
        if let Some(u) = next.cover_url(200) {
            self.request_cover(u);
        }

        let expected_id = next.id.clone();
        let me = self.clone();
        self.rt_handle.spawn(async move {
            match me.resolve_track_request(&next, true).await {
                Ok((req, badge, uncensor_badge)) => {
                    // Hold `preloaded_track_id` read lock across state update AND FIFO channel
                    // send so `clear_preload_sync()` / `play_current_index_inner()` cannot
                    // interleave and leave a stale `PreloadNext` queued after `ClearPreload`.
                    let send_req = {
                        let expected = me.preloaded_track_id.read();
                        if expected.as_deref() != Some(expected_id.as_str()) {
                            return;
                        }
                        let origin = infer_playback_origin(&next, &badge, uncensor_badge.as_deref());
                        *me.preloaded_track_badges.write() =
                            Some((expected_id, badge, uncensor_badge, origin));
                        *me.next_track_req.write() = Some(req.clone());
                        me.audio.send(AudioCommand::PreloadNext(req.clone()));
                        req
                    };
                    me.spawn_dj_analyze(&send_req);
                    me.maybe_spawn_neural_dj_render(None);
                }
                Err(_) => {
                    // Clear preload marker on resolution failure so future calls can retry.
                    let mut pre_id = me.preloaded_track_id.write();
                    if pre_id.as_deref() == Some(expected_id.as_str()) {
                        *pre_id = None;
                        let mut pre_meta = me.preloaded_track_meta.write();
                        if pre_meta.as_ref().is_some_and(|t| t.id == expected_id) {
                            *pre_meta = None;
                        }
                    }
                }
            }
        });
    }


    pub(super) async fn report_previous_play(&self, finished: bool) {
        let tr_gen = self
            .current_track_gen
            .load(std::sync::atomic::Ordering::Acquire);
        if tr_gen == 0
            || self
                .last_reported_track_gen
                .swap(tr_gen, std::sync::atomic::Ordering::AcqRel)
                == tr_gen
        {
            return;
        }
        let (track, pos, dur, wave, stats_enabled, bpm) = {
            let st = self.state.read();
            let tr = st.current_track.clone();
            let bpm = tr
                .as_ref()
                .and_then(|t| st.dj_analyses.get(&t.id).map(|a| a.bpm))
                .or_else(|| {
                    tr.as_ref()
                        .and_then(|t| st.wave_track_params.get(&t.id).and_then(|p| p.bpm))
                });
            (
                tr,
                st.position_secs,
                st.duration_secs,
                st.wave_active,
                st.settings.modules.listening_stats,
                bpm,
            )
        };
        let Some(track) = track else { return };
        if track.id.starts_with("generative:") {
            return;
        }
        if stats_enabled && (finished || pos >= 5.0) {
            let effective_dur = if dur > 0.0 { dur } else { track.duration_secs() };
            let played_secs = if finished && effective_dur > 0.0 && pos < effective_dur * 0.5 {
                effective_dur
            } else {
                pos.max(0.0)
            };
            let skipped = !finished && played_secs < (effective_dur * 0.7).max(20.0);
            let ev = noctune_cache::PlayEventRecord {
                track_id: track.id.clone(),
                title: track.display_title(),
                artist: track.artist_names(),
                duration_secs: effective_dur,
                played_secs,
                skipped,
                bpm,
                played_at: chrono::Utc::now().timestamp(),
            };
            let cache = self.cache.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let _ = cache.record_play_event(&ev);
            })
            .await;
            self.mark_sync_dirty();
        }
        if track.is_youtube() || crate::uncensor::is_synthetic_track_id(&track.id) {
            return;
        }
        let Some(cli) = self.client() else { return };
        let pid = self.play_session_id.read().clone();
        let from = if wave { "desktop_win-radio" } else { "desktop_win-own_playlists" };
        if wave {
            self.send_rotor_feedback(
                if finished { "trackFinished" } else { "skip" },
                &track.id,
                Some(pos),
            );
        }
        if pos < 3.0 {
            return;
        }
        self.rt_handle.spawn(async move {
            let _ = cli.send_play_audio(&track, &pid, from, pos, pos).await;
        });
    }

    pub(super) fn guard_jam_guest_transport(&self) -> bool {
        if self.state.read().jam.role == crate::jam::JamRole::Guest {
            self.emit(CoreNotification::Toast(
                "Воспроизведением управляет хост Jam · треки можно добавить в очередь".into(),
            ));
            true
        } else {
            false
        }
    }

    pub fn play(self: &Arc<Self>) {
        if self.guard_jam_guest_transport() {
            return;
        }
        self.record_user_action();
        if self.playback_target().is_remote() {
            let (pos_ms, speed) = {
                let mut st = self.state.write();
                st.is_playing = true;
                (
                    (st.position_secs.max(0.0) * 1000.0).round() as u64,
                    st.playback_speed,
                )
            };
            self.connect.optimistically_update_remote_clock(|prev, now| {
                let anchor_ms = prev.map_or(pos_ms, |c| c.project_pos_ms(now));
                noctune_connect_proto::PlaybackClock::new(
                    anchor_ms,
                    now,
                    speed,
                    noctune_connect_proto::ClockState::Playing,
                )
            });
            self.send_remote_cmd(RemotePlaybackCmd::Play);
            self.tick_wake.notify_one();
            return;
        }
        self.play_internal();
    }

    pub(super) fn play_internal(self: &Arc<Self>) {
        if self.loading_inflight.load(std::sync::atomic::Ordering::Acquire) > 0 {
            self.play_generation
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            {
                let mut st = self.state.write();
                if st.current_track.is_some() {
                    st.is_playing = true;
                    st.is_buffering = true;
                }
            }
            noctune_os_media::mobile_bridge::request_playback_service_start();
            self.tick_wake.notify_one();
            self.publish_connect_state();
            return;
        }
        if self.audio.snapshot().track_id.is_none() && self.state.read().current_track.is_some() {
            // Restored session (or post-error retry) hasn't loaded into the audio engine yet.
            // Mark loading_inflight + buffering immediately so repeated Play presses join instead
            // of re-spawning, and share full clamping/error/auto-reconnect handling.
            let (track_opt, pos, queue_idx_opt) = {
                let st = self.state.read();
                let cur = st.current_track.clone();
                let q_idx = cur.as_ref().and_then(|c| {
                    if !st.queue.is_empty() {
                        let clamped_idx = st.queue_index.min(st.queue.len() - 1);
                        if st.queue[clamped_idx].id == c.id {
                            Some(clamped_idx)
                        } else {
                            st.queue.iter().position(|t| t.id == c.id)
                        }
                    } else {
                        None
                    }
                });
                let safe_pos = if st.position_secs.is_finite() {
                    st.position_secs.max(0.0)
                } else {
                    0.0
                };
                (cur, safe_pos, q_idx)
            };
            self.loading_inflight
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            let load_guard = LoadGuard(self.loading_inflight.clone());
            {
                let mut st = self.state.write();
                if let Some(idx) = queue_idx_opt {
                    st.queue_index = idx;
                }
                st.is_playing = true;
                st.is_buffering = true;
                st.last_error = None;
            }
            noctune_os_media::mobile_bridge::request_playback_service_start();
            self.tick_wake.notify_one();
            self.publish_connect_state();
            let me = self.clone();
            self.rt_handle.spawn(async move {
                let _load_guard = load_guard;
                if queue_idx_opt.is_some() {
                    let wants_play = me.state.read().is_playing;
                    me.play_current_index_at(wants_play, pos).await;
                    return;
                }
                let Some(tr) = track_opt else {
                    return;
                };
                let my_load_gen = me
                    .load_generation
                    .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                    + 1;
                let my_gen = me
                    .play_generation
                    .fetch_add(1, std::sync::atomic::Ordering::AcqRel)
                    + 1;
                let audio_load_gen = me.audio.prepare_track_switch();
                match me.resolve_track_request(&tr, true).await {
                    Ok((mut req, badge, uncensor_badge)) => {
                        if me.load_generation.load(std::sync::atomic::Ordering::Acquire)
                            != my_load_gen
                        {
                            return;
                        }
                        let mut effective_start_playing = true;
                        if me.play_generation.load(std::sync::atomic::Ordering::Acquire) != my_gen {
                            effective_start_playing = me.state.read().is_playing;
                            req.start_playing = effective_start_playing;
                        }
                        let dur = if req.duration_ms > 0 {
                            req.duration_ms as f64 / 1000.0
                        } else {
                            tr.duration_secs()
                        };
                        req.start_position_secs = clamp_start_pos(pos, dur);
                        me.commit_and_start_track(
                            my_load_gen,
                            0,
                            &tr,
                            effective_start_playing,
                            req,
                            badge,
                            uncensor_badge,
                            audio_load_gen,
                        );
                    }
                    Err(err) => {
                        me.handle_track_load_error(
                            my_load_gen,
                            my_gen,
                            &tr,
                            true,
                            pos,
                            false,
                            err,
                        );
                    }
                }
            });
            return;
        }
        self.play_generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.audio.send(AudioCommand::SetPlaying(true));
        self.state.write().is_playing = true;
        if self
            .app_in_background
            .load(std::sync::atomic::Ordering::Acquire)
            && self.playback_target().is_local()
        {
            self.connect.set_backgrounded(true, true);
        }
        noctune_os_media::mobile_bridge::request_playback_service_start();
        self.tick_wake.notify_one();
        self.broadcast_jam_state_if_host();
        self.publish_connect_state();
        self.maybe_spawn_neural_dj_render(None);
    }

    pub fn pause(&self) {
        if self.guard_jam_guest_transport() {
            return;
        }
        self.record_user_action();
        if self.playback_target().is_remote() {
            let pos_ms = {
                let mut st = self.state.write();
                st.is_playing = false;
                (st.position_secs.max(0.0) * 1000.0).round() as u64
            };
            self.connect.optimistically_update_remote_clock(|prev, now| {
                let anchor_ms = prev.map_or(pos_ms, |c| c.project_pos_ms(now));
                noctune_connect_proto::PlaybackClock::new(
                    anchor_ms,
                    now,
                    0.0,
                    noctune_connect_proto::ClockState::Paused,
                )
            });
            self.send_remote_cmd(RemotePlaybackCmd::Pause);
            self.tick_wake.notify_one();
            return;
        }
        self.pause_internal();
    }

    pub(super) fn pause_internal(&self) {
        self.cancel_clock_sync();
        self.play_generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.audio.send(AudioCommand::SetPlaying(false));
        self.state.write().is_playing = false;
        self.tick_wake.notify_one();
        self.publish_connect_state();
        self.broadcast_jam_state_if_host();
        noctune_os_media::mobile_bridge::notify_playback_service_if_alive();
        self.save_session_now();
        self.notify_connect_background_pause_check();
    }

    pub fn toggle_play_pause(self: &Arc<Self>) {
        if self.guard_jam_guest_transport() {
            return;
        }
        self.record_user_action();
        if self.playback_target().is_remote() {
            let (next_playing, pos_ms, speed) = {
                let mut st = self.state.write();
                st.is_playing = !st.is_playing;
                (
                    st.is_playing,
                    (st.position_secs.max(0.0) * 1000.0).round() as u64,
                    st.playback_speed,
                )
            };
            self.connect.optimistically_update_remote_clock(|prev, now| {
                let anchor_ms = prev.map_or(pos_ms, |c| c.project_pos_ms(now));
                noctune_connect_proto::PlaybackClock::new(
                    anchor_ms,
                    now,
                    if next_playing { speed } else { 0.0 },
                    if next_playing {
                        noctune_connect_proto::ClockState::Playing
                    } else {
                        noctune_connect_proto::ClockState::Paused
                    },
                )
            });
            self.send_remote_cmd(RemotePlaybackCmd::TogglePause);
            self.tick_wake.notify_one();
            return;
        }
        self.toggle_play_pause_local();
    }

    pub(crate) fn toggle_play_pause_local(self: &Arc<Self>) {
        let playing = self.state.read().is_playing;
        if playing {
            self.pause_internal();
        } else {
            self.play_internal();
        }
    }

    pub fn stop(&self) {
        self.record_user_action();
        if self.playback_target().is_remote() {
            self.send_remote_cmd(RemotePlaybackCmd::Stop);
            return;
        }
        self.stop_local();
    }

    pub(crate) fn stop_local(&self) {
        self.cancel_clock_sync();
        self.load_generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.play_generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.clear_preload_sync();
        self.audio.send(AudioCommand::Stop);
        let mut st = self.state.write();
        st.is_playing = false;
        st.is_buffering = false;
        st.discord_played_track = None;
        st.position_secs = 0.0;
        drop(st);
        self.sync_live_activity();
        self.tick_wake.notify_one();
        self.publish_connect_state();
        noctune_os_media::mobile_bridge::notify_playback_service_if_alive();
        self.notify_connect_background_pause_check();
        if self.is_headless_speaker || cfg!(feature = "lite") {
            noctune_audio::trim_process_heap();
        }
    }

    pub async fn seek_secs(&self, secs: f64) {
        if !secs.is_finite() {
            return;
        }
        if self.guard_jam_guest_transport() {
            return;
        }
        self.record_user_action();
        if self.playback_target().is_remote() {
            let (clamped, playing, speed) = {
                let mut st = self.state.write();
                let dur = st.duration_secs;
                let clamped = if dur.is_finite() && dur > 0.0 {
                    secs.clamp(0.0, dur)
                } else {
                    secs.max(0.0)
                };
                st.position_secs = clamped;
                (clamped, st.is_playing, st.playback_speed)
            };
            let pos_ms = (clamped * 1000.0).round() as u64;
            self.connect.optimistically_update_remote_clock(|prev, now| {
                let state = prev.map(|c| c.state.clone()).unwrap_or(if playing {
                    noctune_connect_proto::ClockState::Playing
                } else {
                    noctune_connect_proto::ClockState::Paused
                });
                let rate = prev
                    .map(|c| c.rate)
                    .unwrap_or(if playing { speed } else { 0.0 });
                noctune_connect_proto::PlaybackClock::new(pos_ms, now, rate, state)
            });
            self.send_remote_cmd(RemotePlaybackCmd::Seek {
                position_ms: pos_ms,
            });
            self.tick_wake.notify_one();
            return;
        }
        self.cancel_clock_sync();
        self.seek_secs_internal(secs).await;
    }

    pub(super) async fn seek_secs_internal(&self, secs: f64) {
        if !secs.is_finite() {
            return;
        }
        let dur = self.state.read().duration_secs;
        let clamped = if dur.is_finite() && dur > 0.0 {
            secs.clamp(0.0, dur)
        } else {
            secs.max(0.0)
        };
        self.audio.send(AudioCommand::SeekSecs(clamped));
        self.state.write().position_secs = clamped;
        self.tick_wake.notify_one();
        self.publish_connect_state();
        self.broadcast_jam_state_if_host();
        noctune_os_media::mobile_bridge::notify_playback_service_if_alive();
        self.save_session_at(Some(clamped));
        self.os_media
            .emit_seeked((clamped * 1_000_000.0) as i64)
            .await;
    }

    /// User transport keeps the pause state. Automatic advances and explicit play
    /// requests still use next_track, even if the decoder has just stopped.
    pub async fn mobile_skip(self: &Arc<Self>, next: bool, restart_previous: bool) {
        self.record_user_action();
        if self.playback_target().is_remote() {
            if next {
                self.send_remote_cmd(RemotePlaybackCmd::NextTrack);
            } else if restart_previous && self.live_position_secs() > 4.0 {
                self.send_remote_cmd(RemotePlaybackCmd::Seek { position_ms: 0 });
            } else {
                self.send_remote_cmd(RemotePlaybackCmd::PrevTrack);
            }
            return;
        }
        let playing = self.state.read().is_playing;
        if next {
            self.advance_track_local(playing).await;
        } else {
            self.previous_track_local(playing, restart_previous).await;
        }
    }

    pub async fn next_track(self: &Arc<Self>) {
        self.record_user_action();
        if self.playback_target().is_remote() {
            {
                let mut st = self.state.write();
                st.is_playing = true;
                st.is_buffering = true;
                st.position_secs = 0.0;
            }
            self.connect.optimistically_update_remote_clock(|_, now| {
                noctune_connect_proto::PlaybackClock::new(
                    0,
                    now,
                    0.0,
                    noctune_connect_proto::ClockState::Buffering,
                )
            });
            self.send_remote_cmd(RemotePlaybackCmd::NextTrack);
            self.tick_wake.notify_one();
            return;
        }
        self.advance_track_local(true).await;
    }

    pub(crate) async fn advance_track_local(self: &Arc<Self>, start_playing: bool) {
        if self.guard_jam_guest_transport() {
            return;
        }
        // If user skips a Wave track while its URL is still resolving (before current_track_gen
        // bumped for it), still send a skip feedback to Yandex Rotor.
        if self.loading_inflight.load(std::sync::atomic::Ordering::Acquire) > 0 {
            let skip_ctx = {
                let st = self.state.read();
                if st.wave_active && !st.wave_generative_active {
                    st.current_track
                        .as_ref()
                        .map(|t| (t.id.clone(), st.position_secs))
                } else {
                    None
                }
            };
            if let Some((tid, pos)) = skip_ctx {
                self.send_rotor_feedback("skip", &tid, Some(pos));
            }
        }
        let (mut next_idx, is_rotor_wave) = {
            let st = self.state.read();
            let is_rotor_wave = st.wave_active && !st.wave_generative_active;
            let found = if st.queue.is_empty() {
                None
            } else {
                let mut f = None;
                let start = (st.queue_index + 1).min(st.queue.len());
                for idx in start..st.queue.len() {
                    if !Self::is_track_blocked_in_state(&st, &st.queue[idx])
                        && (!is_rotor_wave || !st.unavailable_track_ids.contains(&st.queue[idx].id))
                    {
                        f = Some(idx);
                        break;
                    }
                }
                if f.is_none() && !is_rotor_wave && st.repeat == RepeatMode::Playlist {
                    for idx in 0..st.queue_index.min(st.queue.len()) {
                        if !Self::is_track_blocked_in_state(&st, &st.queue[idx]) {
                            f = Some(idx);
                            break;
                        }
                    }
                }
                f
            };
            (found, is_rotor_wave)
        };
        if next_idx.is_none() && is_rotor_wave {
            let _ = self.ensure_rotor_refilled_for_advance().await;
            let st = self.state.read();
            let start = (st.queue_index + 1).min(st.queue.len());
            for idx in start..st.queue.len() {
                if !Self::is_track_blocked_in_state(&st, &st.queue[idx])
                    && !st.unavailable_track_ids.contains(&st.queue[idx].id)
                {
                    next_idx = Some(idx);
                    break;
                }
            }
        }
        if let Some(idx) = next_idx {
            self.state.write().queue_index = idx;
            self.play_current_index_auto_skip(start_playing).await;
            self.sync_mobile_browse_tree();
        } else {
            if is_rotor_wave {
                let (q_len, q_idx) = {
                    let st = self.state.read();
                    (st.queue.len(), st.queue_index)
                };
                crate::diagnostics::record_diag_event(
                    "wave_advance_empty",
                    format!("queue_len={q_len} queue_index={q_idx} start_playing={start_playing}"),
                );
                self.emit(CoreNotification::Toast(
                    "Волна не смогла подгрузить следующие треки — проверь сеть".into(),
                ));
            }
            self.pause_internal();
        }
    }

    pub async fn prev_track(self: &Arc<Self>) {
        self.record_user_action();
        if self.playback_target().is_remote() {
            let restart_only = self.live_position_secs() > 4.0;
            let speed = {
                let mut st = self.state.write();
                st.is_playing = true;
                st.position_secs = 0.0;
                if !restart_only {
                    st.is_buffering = true;
                }
                st.playback_speed
            };
            self.connect.optimistically_update_remote_clock(|_, now| {
                noctune_connect_proto::PlaybackClock::new(
                    0,
                    now,
                    if restart_only { speed } else { 0.0 },
                    if restart_only {
                        noctune_connect_proto::ClockState::Playing
                    } else {
                        noctune_connect_proto::ClockState::Buffering
                    },
                )
            });
            self.send_remote_cmd(RemotePlaybackCmd::PrevTrack);
            self.tick_wake.notify_one();
            return;
        }
        self.previous_track_local(true, true).await;
    }

    pub(crate) async fn previous_track_local(
        self: &Arc<Self>,
        start_playing: bool,
        restart: bool,
    ) {
        if self.guard_jam_guest_transport() {
            return;
        }
        let pos = self.state.read().position_secs;
        if restart && pos > 4.0 {
            self.seek_secs_internal(0.0).await;
            return;
        }
        let prev_idx = {
            let st = self.state.read();
            let len = st.queue.len();
            if len == 0 {
                None
            } else {
                let cur = st.queue_index.min(len - 1);
                let mut found = None;
                for idx in (0..cur).rev() {
                    if !Self::is_track_blocked_in_state(&st, &st.queue[idx]) {
                        found = Some(idx);
                        break;
                    }
                }
                if found.is_none() && st.repeat == RepeatMode::Playlist {
                    for idx in (cur + 1..len).rev() {
                        if !Self::is_track_blocked_in_state(&st, &st.queue[idx]) {
                            found = Some(idx);
                            break;
                        }
                    }
                }
                if found.is_none() && !Self::is_track_blocked_in_state(&st, &st.queue[cur]) {
                    found = Some(cur);
                }
                found
            }
        };
        if let Some(idx) = prev_idx {
            self.state.write().queue_index = idx;
            self.play_current_index(start_playing).await;
            self.sync_mobile_browse_tree();
        } else {
            self.seek_secs_internal(0.0).await;
        }
    }

    pub fn set_volume(&self, v: f32) {
        let v = if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if self.playback_target().is_remote() {
            self.connect_set_active_volume(v);
            return;
        }
        self.set_volume_local(v);
    }

    pub(crate) fn set_volume_local(&self, v: f32) {
        let v = if v.is_finite() {
            v.clamp(0.0, self.max_volume)
        } else {
            0.0
        };
        self.audio.send(AudioCommand::SetVolume(v));
        let settings_to_save = {
            let mut st = self.state.write();
            st.volume = v;
            if v > 0.0 && st.muted {
                st.muted = false;
                self.audio.send(AudioCommand::SetMuted(false));
            }
            st.settings.volume = v;
            st.settings.muted = st.muted;
            st.settings.clone()
        };
        self.publish_connect_state();
        self.save_settings_async_if_persistent(settings_to_save);
    }

    pub fn toggle_mute(&self) {
        if self.playback_target().is_remote() {
            let next = !self.state.read().connect.active_device_muted;
            self.connect_set_active_muted(next);
            return;
        }
        let next = !self.state.read().muted;
        self.set_muted_local(next);
    }

    pub fn set_muted(&self, muted: bool) {
        self.connect_set_active_muted(muted);
    }

    pub(crate) fn set_muted_local(&self, muted: bool) {
        self.audio.send(AudioCommand::SetMuted(muted));
        let settings_to_save = {
            let mut st = self.state.write();
            st.muted = muted;
            st.settings.muted = muted;
            st.settings.clone()
        };
        self.publish_connect_state();
        self.save_settings_async_if_persistent(settings_to_save);
    }
}

struct LoadGuard(Arc<std::sync::atomic::AtomicUsize>);

impl Drop for LoadGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

fn clamp_start_pos(start_position_secs: f64, dur: f64) -> f64 {
    if !start_position_secs.is_finite() || start_position_secs <= 0.0 {
        return 0.0;
    }
    if dur.is_finite() && dur > 1.0 {
        start_position_secs.clamp(0.0, (dur - 0.5).max(0.0))
    } else {
        start_position_secs
    }
}

fn local_file_play_request(
    track_id: &str,
    path: std::path::PathBuf,
    codec_hint: Option<String>,
    duration_ms: u64,
    r128: (Option<f32>, Option<f32>),
    start_playing: bool,
    dj_analysis: Option<noctune_audio::TrackDjAnalysis>,
) -> PlayTrackRequest {
    PlayTrackRequest {
        track_id: track_id.to_string(),
        media: TrackMediaInput::LocalFile { path, codec_hint },
        duration_ms,
        r128_lufs: r128.0,
        r128_peak: r128.1,
        start_playing,
        start_position_secs: 0.0,
        dj_analysis,
    }
}

fn infer_codec_from_url(url: &str) -> Option<String> {
    let clean = url.split(['?', '#']).next().unwrap_or(url);
    let ext = clean.rsplit('.').next()?.to_ascii_lowercase();
    match ext.as_str() {
        "flac" => Some("flac".to_string()),
        "mp3" => Some("mp3".to_string()),
        "ogg" | "opus" => Some("ogg".to_string()),
        "m4a" | "aac" | "mp4" => Some("aac".to_string()),
        "wav" => Some("wav".to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_test_wav(path: &std::path::Path, secs: f64) {
        let sr = noctune_audio::OUTPUT_SAMPLE_RATE;
        let total_frames = (sr as f64 * secs).round() as usize;
        let data_bytes = (total_frames * 4) as u32;
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(b"RIFF").unwrap();
        f.write_all(&(36 + data_bytes).to_le_bytes()).unwrap();
        f.write_all(b"WAVEfmt ").unwrap();
        f.write_all(&16u32.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap();
        f.write_all(&2u16.to_le_bytes()).unwrap();
        f.write_all(&sr.to_le_bytes()).unwrap();
        f.write_all(&(sr * 4).to_le_bytes()).unwrap();
        f.write_all(&4u16.to_le_bytes()).unwrap();
        f.write_all(&16u16.to_le_bytes()).unwrap();
        f.write_all(b"data").unwrap();
        f.write_all(&data_bytes.to_le_bytes()).unwrap();
        f.write_all(&vec![0u8; data_bytes as usize]).unwrap();
    }

    #[tokio::test]
    async fn resolve_error_and_seek_without_active_track_stop_audio_and_clear_buffering() {
        let (_guard, root) = crate::test_core_lock().await;
        let tmp = root.join(format!("playback-err-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let wav_a = tmp.join("track_a.wav");
        write_test_wav(&wav_a, 2.0);

        let (core, _rx) = PlayerCore::start(Some("noctune_playback_err_test"), false)
            .await
            .unwrap();

        // Seek when no track is active must be ignored by AudioEngine (never leak pending_seek_frames)
        core.audio.send(AudioCommand::SeekSecs(30.0));
        assert_eq!(core.audio.position_secs(), None);
        let idle_snap = core.audio.snapshot();
        assert_eq!(idle_snap.track_id, None);
        assert_eq!(idle_snap.position_secs, 0.0);

        // Start playing Track A via local override
        let track_a = Track {
            id: "track-a".into(),
            title: "Track A".into(),
            duration_ms: 2000,
            ..Default::default()
        };
        let track_b = Track {
            id: "track-b-fails".into(),
            title: "Track B".into(),
            duration_ms: 2000,
            ..Default::default()
        };
        core.set_local_audio_override("track-a".into(), wav_a.display().to_string());
        {
            let mut st = core.state.write();
            st.queue = vec![track_a, track_b];
            st.queue_index = 0;
        }
        core.play_current_index(true).await;

        // Wait briefly for Track A to become active in decoder_loop
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            if core.audio.snapshot().track_id.as_deref() == Some("track-a") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(core.audio.snapshot().track_id.as_deref(), Some("track-a"));

        // Switch to Track B which has no local override and no logged-in client -> resolve fails!
        core.state.write().queue_index = 1;
        core.play_current_index(true).await;

        // Outgoing Track A MUST be stopped, and neither audio nor UI may stay stuck buffering!
        let snap = core.audio.snapshot();
        assert_eq!(snap.track_id, None);
        assert!(!snap.is_playing);
        assert!(!snap.is_buffering);
        {
            let st = core.state.read();
            assert!(!st.is_playing);
            assert!(!st.is_buffering);
            assert!(st.last_error.is_some());
        }
        let clock = core.playback_clock_snapshot();
        assert_eq!(clock.track_id.as_deref(), Some("track-b-fails"));
        assert!(!clock.is_playing);
        assert!(!clock.is_buffering);
        assert_eq!(clock.position_secs, 0.0);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn wave_never_wraps_preload_to_queue_start_on_repeat_playlist() {
        let (_guard, _root) = crate::test_core_lock().await;
        let (core, _rx) = PlayerCore::start(Some("noctune_wave_wrap_test"), false)
            .await
            .unwrap();
        let t0 = Track {
            id: "w-0".into(),
            title: "Wave 0".into(),
            available: true,
            ..Default::default()
        };
        let t1 = Track {
            id: "w-1".into(),
            title: "Wave 1".into(),
            available: true,
            ..Default::default()
        };
        {
            let mut st = core.state.write();
            st.queue = vec![t0, t1.clone()];
            st.queue_index = 1;
            st.current_track = Some(t1);
            st.repeat = RepeatMode::Playlist;
            st.wave_active = true;
            st.wave_generative_active = false;
        }
        core.maybe_preload_next().await;
        assert_eq!(core.preloaded_track_id.read().as_deref(), None);

        // Regular playlist (non-wave) still wraps normally.
        core.state.write().wave_active = false;
        core.maybe_preload_next().await;
        assert_eq!(core.preloaded_track_id.read().as_deref(), Some("w-0"));
    }

    #[test]
    fn adaptive_quality_steps_down_on_low_bandwidth_and_recent_issues() {
        // Disabled -> never changes quality
        assert_eq!(
            select_effective_quality(AudioQuality::Lossless, false, Some(20_000), true),
            (AudioQuality::Lossless, false)
        );
        // Recent network issue -> drops straight to Standard
        assert_eq!(
            select_effective_quality(AudioQuality::Lossless, true, Some(900_000), true),
            (AudioQuality::Standard, true)
        );
        assert_eq!(
            select_effective_quality(AudioQuality::High, true, Some(900_000), true),
            (AudioQuality::Standard, true)
        );
        // Low / medium bandwidth step-down for Lossless
        assert_eq!(
            select_effective_quality(AudioQuality::Lossless, true, Some(120_000), false),
            (AudioQuality::Standard, true)
        );
        assert_eq!(
            select_effective_quality(AudioQuality::Lossless, true, Some(240_000), false),
            (AudioQuality::High, true)
        );
        assert_eq!(
            select_effective_quality(AudioQuality::Lossless, true, Some(450_000), false),
            (AudioQuality::Lossless, false)
        );
        // Bandwidth step-down for High
        assert_eq!(
            select_effective_quality(AudioQuality::High, true, Some(50_000), false),
            (AudioQuality::Standard, true)
        );
        assert_eq!(
            select_effective_quality(AudioQuality::High, true, Some(150_000), false),
            (AudioQuality::High, false)
        );
    }

    #[test]
    fn is_transient_load_error_distinguishes_network_from_rights_and_auth() {
        assert!(is_transient_load_error("error sending request for url: connection timed out"));
        assert!(is_transient_load_error("Yandex API HTTP 503: upstream error"));
        assert!(!is_transient_load_error("no-rights"));
        assert!(!is_transient_load_error("track-download-info-error"));
        assert!(!is_transient_load_error("Не авторизован"));
        assert!(!is_transient_load_error("Yandex API HTTP 401: Unauthorized"));
        assert!(!is_transient_load_error("Yandex API HTTP 403: Forbidden"));
        assert!(!is_transient_load_error("Yandex API HTTP 404: Not Found"));
        assert!(!is_transient_load_error("Yandex API HTTP 451: Unavailable"));
        assert!(!is_transient_load_error(
            "YouTube stream extraction failed: WEB_REMIX playability=UNPLAYABLE: Необходимо перезагрузить страницу."
        ));
        assert!(!is_transient_load_error(
            "YouTube stream extraction failed: ANDROID_VR playability=LOGIN_REQUIRED: Войдите в аккаунт"
        ));
        assert!(!is_transient_load_error("no playable audio streams"));
        assert!(!is_transient_load_error("YouTube Music отключён в настройках"));
    }

    #[test]
    fn yt_to_ym_matcher_cleans_topic_noise_enforces_variant_parity_and_prefers_intact_ym() {
        assert_eq!(
            clean_yt_artist_for_ym("Три дня дождя - Topic"),
            "Три дня дождя"
        );
        assert_eq!(clean_yt_artist_for_ym("Linkin Park VEVO"), "Linkin Park");
        assert_eq!(
            clean_yt_title_for_ym("Отрицание (Official Video) [HD]"),
            "Отрицание [HD]"
        );
        assert_eq!(
            clean_yt_title_for_ym("Отрицание (Official Music Video)"),
            "Отрицание"
        );

        let yt_track = Track::from_youtube(
            "uFfZzHKiT4Y",
            "Отрицание (Official Audio)".into(),
            vec![noctune_api::Artist {
                id: "yt_a1".into(),
                name: "Три дня дождя - Topic".into(),
                ..Default::default()
            }],
            None,
            185_000,
            None,
            false,
        );
        let ym_intact = Track {
            id: "1001".into(),
            title: "Отрицание".into(),
            artists: vec![noctune_api::Artist {
                id: "a1".into(),
                name: "Три дня дождя".into(),
                ..Default::default()
            }],
            duration_ms: 184_500,
            available: true,
            content_warning: Some("explicit".into()),
            ..Default::default()
        };
        let ym_clean = Track {
            id: "1002".into(),
            version: Some("clean".into()),
            content_warning: Some("clean".into()),
            ..ym_intact.clone()
        };
        let ym_slowed = Track {
            id: "1003".into(),
            title: "Отрицание (Slowed + Reverb)".into(),
            ..ym_intact.clone()
        };
        let ym_long = Track {
            id: "1004".into(),
            duration_ms: 230_000,
            ..ym_intact.clone()
        };
        let ym_unavail = Track {
            id: "1005".into(),
            available: false,
            ..ym_intact.clone()
        };

        let s_intact = score_ym_candidate_for_yt(&yt_track, &ym_intact);
        let s_clean = score_ym_candidate_for_yt(&yt_track, &ym_clean);
        assert!(s_intact.is_some());
        assert!(s_clean.is_some());
        assert!(s_intact > s_clean, "intact YM track must outscore clean version");
        assert!(score_ym_candidate_for_yt(&yt_track, &ym_slowed).is_none());
        assert!(score_ym_candidate_for_yt(&yt_track, &ym_long).is_none());
        assert!(score_ym_candidate_for_yt(&yt_track, &ym_unavail).is_none());
        assert_eq!(
            infer_playback_origin(&yt_track, "FLAC", None),
            PlaybackOrigin::YmFlac
        );
        assert_eq!(
            infer_playback_origin(&yt_track, "CACHE FLAC", None),
            PlaybackOrigin::YmFlac
        );
        assert_eq!(
            infer_playback_origin(&yt_track, "AAC 320", None),
            PlaybackOrigin::YmFlac
        );
    }

    #[test]
    fn infer_playback_origin_preserves_intact_ym_flac_and_identifies_yt_modes() {
        let ym_intact = Track {
            id: "12345".into(),
            title: "Intact".into(),
            available: true,
            ..Default::default()
        };
        let yt_track = Track::from_youtube(
            "dQw4w9WgXcQ",
            "YT Track".into(),
            Vec::new(),
            None,
            210_000,
            None,
            false,
        );
        assert_eq!(infer_playback_origin(&ym_intact, "FLAC", None), PlaybackOrigin::YmFlac);
        assert_eq!(
            infer_playback_origin(&ym_intact, "YT FALLBACK", Some("YT FALLBACK")),
            PlaybackOrigin::YtFallback
        );
        assert_eq!(
            infer_playback_origin(&ym_intact, "YT UNCUT", Some("YT UNCUT")),
            PlaybackOrigin::YtUncut
        );
        assert_eq!(infer_playback_origin(&yt_track, "YT", None), PlaybackOrigin::Yt);
        assert_eq!(infer_playback_origin(&yt_track, "CACHE M4A", None), PlaybackOrigin::Yt);

        let net_media = TrackMediaInput::YtStreamUrl {
            url: "https://rr1.googlevideo.com/videoplayback".into(),
            head_url: None,
            codec_hint: Some("m4a".into()),
            proxy_url: None,
            headers: Vec::new(),
            content_length: None,
        };
        assert!(net_media.is_network());
    }

    #[tokio::test]
    async fn guest_yt_fallback_and_uncut_resolve_via_isolated_yt_stream_cache_keys() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let (_guard, root) = crate::test_core_lock().await;
        let iso = root.join(format!("playback-yt-iso-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&iso).unwrap();
        let (core, _rx) = PlayerCore::start_with_options(crate::PlayerCoreOptions {
            bus_suffix: Some("noctune_playback_yt_test".into()),
            headless_audio: true,
            isolated_dir: Some(iso.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
        assert!(core.client().is_none(), "test runs in guest mode without YM login");

        // Serve a tiny dummy m4a payload over loopback to populate StreamCache under yt:<vid>
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let payload = b"DUMMY_M4A_BYTES_0123456789";
            for _ in 0..4 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = sock.write_all(hdr.as_bytes()).await;
                let _ = sock.write_all(payload).await;
            }
        });

        let url = format!("http://{addr}/stream.m4a");
        for vid in ["guestVid1", "fbVid1", "uncutVid1"] {
            let key = crate::stream_cache::yt_stream_cache_key(vid);
            core.stream_cache
                .download_to_cache_routed(
                    None,
                    None,
                    &[],
                    &key,
                    AudioQuality::High,
                    &url,
                    None,
                    "m4a",
                    &|| false,
                    None,
                )
                .await
                .unwrap();
        }
        srv.abort();

        // 1. Guest YT playback works with no YM auth
        let yt_track = Track::from_youtube(
            "guestVid1",
            "Guest Song".into(),
            Vec::new(),
            None,
            180_000,
            None,
            false,
        );
        let (req_yt, badge_yt, unc_yt) = core.resolve_track_request(&yt_track, true).await.unwrap();
        assert_eq!(req_yt.track_id, "yt:guestVid1");
        assert_eq!(req_yt.r128_peak, None);
        assert_eq!(infer_playback_origin(&yt_track, &badge_yt, unc_yt.as_deref()), PlaybackOrigin::Yt);

        // 2. Auto-Fallback resolves unavailable YM track via canonical Fallback link & yt:<vid> cache key
        let ym_blocked = Track {
            id: "555001".into(),
            title: "Blocked Song".into(),
            available: false,
            artists: vec![noctune_api::Artist {
                id: "1".into(),
                name: "Artist".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        core.cache
            .upsert_canonical_link(&CanonicalTrackLink {
                ym_track_id: "555001".into(),
                yt_video_id: "fbVid1".into(),
                isrc: None,
                norm_artist: "artist".into(),
                norm_title: "blocked song".into(),
                ym_duration_ms: 180_000,
                yt_duration_ms: 180_000,
                link_kind: CanonicalLinkKind::Fallback,
                yt_codec: Some("aac".into()),
                yt_bitrate_kbps: Some(256),
                updated_at: 1,
            })
            .unwrap();
        assert!(core.stream_cache.get_any_fallback("555001").is_none());
        let (req_fb, badge_fb, unc_fb) = core.resolve_track_request(&ym_blocked, true).await.unwrap();
        assert_eq!(req_fb.track_id, "555001");
        assert_eq!(req_fb.r128_peak, None);
        assert_eq!(badge_fb, "YT FALLBACK");
        assert_eq!(unc_fb.as_deref(), Some("YT FALLBACK"));
        assert_eq!(
            infer_playback_origin(&ym_blocked, &badge_fb, unc_fb.as_deref()),
            PlaybackOrigin::YtFallback
        );
        // Disabling auto_fallback must NOT replay YT audio cached under ym_track_id
        core.set_yt_auto_fallback(false);
        assert!(core.resolve_track_request(&ym_blocked, true).await.is_err());

        // 3. Intact YM track NEVER triggers YT Uncut; clean YM track DOES when uncensor + auto_uncensor are on
        let ym_intact = Track {
            id: "555002".into(),
            title: "Intact Song".into(),
            available: true,
            ..Default::default()
        };
        assert!(!crate::uncensor::should_trigger_yt_uncensor(
            true,
            true,
            true,
            &ym_intact,
            None
        ));

        let ym_clean = Track {
            id: "555003".into(),
            title: "Clean Song (Clean)".into(),
            available: true,
            content_warning: Some("clean".into()),
            ..Default::default()
        };
        core.cache
            .upsert_canonical_link(&CanonicalTrackLink {
                ym_track_id: "555003".into(),
                yt_video_id: "uncutVid1".into(),
                isrc: None,
                norm_artist: "artist".into(),
                norm_title: "clean song".into(),
                ym_duration_ms: 180_000,
                yt_duration_ms: 180_000,
                link_kind: CanonicalLinkKind::Uncut,
                yt_codec: Some("aac".into()),
                yt_bitrate_kbps: Some(256),
                updated_at: 1,
            })
            .unwrap();
        let (req_uc, badge_uc, unc_uc) = core
            .resolve_yt_uncut_for_track(&ym_clean, true, None)
            .await
            .unwrap();
        assert_eq!(req_uc.track_id, "555003");
        assert_eq!(req_uc.r128_peak, None);
        assert_eq!(badge_uc, "YT UNCUT");
        assert_eq!(unc_uc.as_deref(), Some("YT UNCUT"));
        assert_eq!(
            infer_playback_origin(&ym_clean, &badge_uc, unc_uc.as_deref()),
            PlaybackOrigin::YtUncut
        );

        // 4. StreamCache hit preserves persisted r128_lufs sidecar for YT tracks
        let yt_key_lufs = crate::stream_cache::yt_stream_cache_key("guestVid1");
        core.stream_cache
            .set_entry_r128_lufs(&yt_key_lufs, AudioQuality::High, Some(-11.4));
        let (req_yt_lufs, _, _) = core.resolve_track_request(&yt_track, true).await.unwrap();
        assert_eq!(req_yt_lufs.r128_lufs, Some(-11.4));

        // 5. Stale cached Fallback & Uncut links that fail resolution are invalidated and fall through
        core.set_yt_proxy("http://127.0.0.1:9".into());
        let dead_fb_track = Track {
            id: "555004".into(),
            title: String::new(),
            available: false,
            ..Default::default()
        };
        core.cache
            .upsert_canonical_link(&CanonicalTrackLink {
                ym_track_id: "555004".into(),
                yt_video_id: "deadVid999".into(),
                isrc: None,
                norm_artist: "artist".into(),
                norm_title: "dead song".into(),
                ym_duration_ms: 180_000,
                yt_duration_ms: 180_000,
                link_kind: CanonicalLinkKind::Fallback,
                yt_codec: None,
                yt_bitrate_kbps: None,
                updated_at: 1,
            })
            .unwrap();
        assert!(core
            .resolve_yt_fallback_for_track(&dead_fb_track, true, None)
            .await
            .is_err());
        assert!(core
            .cache
            .get_canonical_link_for_ym("555004", Some(CanonicalLinkKind::Fallback))
            .is_none());

        let dead_uncut_track = Track {
            id: "555005".into(),
            title: String::new(),
            available: true,
            content_warning: Some("clean".into()),
            ..Default::default()
        };
        core.cache
            .upsert_canonical_link(&CanonicalTrackLink {
                ym_track_id: "555005".into(),
                yt_video_id: "deadUncut999".into(),
                isrc: None,
                norm_artist: "artist".into(),
                norm_title: "dead uncut".into(),
                ym_duration_ms: 180_000,
                yt_duration_ms: 180_000,
                link_kind: CanonicalLinkKind::Uncut,
                yt_codec: None,
                yt_bitrate_kbps: None,
                updated_at: 1,
            })
            .unwrap();
        assert!(core
            .resolve_yt_uncut_for_track(&dead_uncut_track, true, None)
            .await
            .is_err());
        assert!(core
            .cache
            .get_canonical_link_for_ym("555005", Some(CanonicalLinkKind::Uncut))
            .is_none());

        let _ = std::fs::remove_dir_all(&iso);
    }

    #[tokio::test]
    async fn manual_click_on_failed_yt_wave_track_never_marks_blocked_or_instaskips() {
        let iso = std::env::temp_dir().join(format!(
            "noctune-yt-manual-click-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&iso).unwrap();
        let (core, mut rx) = PlayerCore::start_with_options(crate::PlayerCoreOptions {
            bus_suffix: Some("noctune_playback_yt_manual_test".into()),
            headless_audio: true,
            isolated_dir: Some(iso.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
        let yt_dead = Track::from_youtube(
            "BV2ONkNfUP0",
            "Erase me".into(),
            vec![noctune_api::Artist {
                id: "yt_a1".into(),
                name: "Amira Elfeky".into(),
                ..Default::default()
            }],
            None,
            226_000,
            None,
            false,
        );
        let next_track = Track {
            id: "159123020".into(),
            title: "Ivory".into(),
            available: true,
            ..Default::default()
        };
        {
            let mut st = core.state.write();
            st.settings.yt_music.enabled = false;
            core.sync_provider_atomics_from(&st.settings);
            st.wave_active = true;
            st.queue = vec![yt_dead.clone(), next_track];
            st.queue_index = 0;
        }

        // Manual click (play_current_index) MUST NOT mark yt track as "Заблокирован" or insta-skip!
        core.play_current_index(true).await;
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        {
            let st = core.state.read();
            assert_eq!(st.queue_index, 0, "manual click must not insta-skip");
            assert!(
                !st.unavailable_track_ids.contains(&yt_dead.id),
                "YT track must never be marked red [Заблокирован] in unavailable_track_ids"
            );
            assert!(
                st.last_error.is_some(),
                "manual click failure must surface a clear error"
            );
        }
        let mut saw_toast = false;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev, CoreNotification::Toast(_)) {
                saw_toast = true;
            }
        }
        assert!(saw_toast, "manual click failure must emit a Toast to the user");

        let _ = std::fs::remove_dir_all(&iso);
    }

    #[test]
    fn yt_auth_or_bot_errors_detected_and_never_auto_skipped_in_wave() {
        for sample in [
            "yt-dlp LOGIN_REQUIRED (cookies rotated or bot-check)",
            "Unauthorized: session expired",
            "WARNING: The provided YouTube account cookies are no longer valid",
            "ERROR: [youtube] Sign in to confirm you’re not a bot.",
            "ERROR: [youtube] Sign in to confirm you're not a bot.",
        ] {
            assert!(
                is_yt_auth_or_bot_error(sample),
                "expected auth/bot classification for: {sample}"
            );
        }
        assert!(!is_yt_auth_or_bot_error("Video unavailable in your country"));
        assert!(!is_yt_auth_or_bot_error("connection reset by peer"));

        // Global YT auth/bot errors must stop immediately instead of burning 5 wave skips.
        assert!(!should_auto_skip_wave_error(true, true, false, true, true));
        // Genuine single-track dead videos in Wave still auto-skip cleanly.
        assert!(should_auto_skip_wave_error(true, true, false, true, false));
        // Transient network errors reconnect instead of skipping.
        assert!(!should_auto_skip_wave_error(true, true, true, true, false));
        // Non-wave / paused / manual-click loads never auto-skip.
        assert!(!should_auto_skip_wave_error(false, true, false, true, false));
        assert!(!should_auto_skip_wave_error(true, false, false, true, false));
        assert!(!should_auto_skip_wave_error(true, true, false, false, false));
    }

    #[test]
    fn score_ym_candidate_rejects_tribute_and_karaoke_impostors() {
        use noctune_api::Artist;
        let yt = Track::from_youtube(
            "dQw4w9WgXcQ",
            "Never Gonna Give You Up".into(),
            vec![Artist {
                id: "yt:rick".into(),
                name: "Rick Astley".into(),
                ..Default::default()
            }],
            None,
            213_000,
            None,
            false,
        );
        let tribute = Track {
            id: "6228762".into(),
            title: "Never Gonna Give You Up".into(),
            artists: vec![Artist {
                id: "1158960".into(),
                name: "Rick Astley Tribute Band".into(),
                ..Default::default()
            }],
            duration_ms: 211_270,
            available: true,
            ..Default::default()
        };
        let karaoke = Track {
            id: "9999991".into(),
            title: "Never Gonna Give You Up (Karaoke)".into(),
            artists: vec![Artist {
                id: "123".into(),
                name: "Rick Astley".into(),
                ..Default::default()
            }],
            duration_ms: 213_000,
            available: true,
            ..Default::default()
        };
        let real_ym = Track {
            id: "1112223".into(),
            title: "Never Gonna Give You Up".into(),
            artists: vec![Artist {
                id: "100".into(),
                name: "Rick Astley".into(),
                ..Default::default()
            }],
            duration_ms: 213_000,
            available: true,
            ..Default::default()
        };
        assert_eq!(score_ym_candidate_for_yt(&yt, &tribute), None);
        assert_eq!(score_ym_candidate_for_yt(&yt, &karaoke), None);
        assert!(score_ym_candidate_for_yt(&yt, &real_ym).is_some());
    }
}
