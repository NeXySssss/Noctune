use chrono::{DateTime, Local, Timelike};
use std::collections::HashMap;
use noctune_cache::PlayEventRecord;

const MIN_PLAY_SECS_WHEN_SKIPPED: f64 = 15.0;
const MIN_VALID_BPM: f32 = 50.0;
const MAX_VALID_BPM: f32 = 220.0;
const TOP_TRACKS_LIMIT: usize = 10;
const TOP_ARTISTS_LIMIT: usize = 10;
const MOST_SKIPPED_LIMIT: usize = 8;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TopTrackStat {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub plays: u32,
    pub total_secs: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TopArtistStat {
    pub artist: String,
    pub plays: u32,
    pub total_secs: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ListeningStatsReport {
    pub total_plays: u32,
    pub total_skips: u32,
    pub total_hours: f64,
    pub completion_pct: u8,
    pub avg_bpm: Option<f32>,
    pub hourly_plays: [u32; 24],
    pub top_tracks: Vec<TopTrackStat>,
    pub top_artists: Vec<TopArtistStat>,
    pub most_skipped: Vec<TopTrackStat>,
}

pub fn build_stats_report(events: &[PlayEventRecord]) -> ListeningStatsReport {
    if events.is_empty() {
        return ListeningStatsReport::default();
    }

    let mut total_plays: u32 = 0;
    let mut total_skips: u32 = 0;
    let mut total_secs_all: f64 = 0.0;
    let mut completion_sum: f64 = 0.0;
    let mut completion_count: u32 = 0;
    let mut bpm_sum: f64 = 0.0;
    let mut bpm_count: u32 = 0;
    let mut hourly_plays = [0u32; 24];

    let mut track_map: HashMap<String, TopTrackStat> = HashMap::new();
    let mut artist_map: HashMap<String, TopArtistStat> = HashMap::new();
    let mut skip_map: HashMap<String, TopTrackStat> = HashMap::new();

    for ev in events {
        let played_secs = if ev.played_secs.is_finite() {
            ev.played_secs.max(0.0)
        } else {
            0.0
        };
        total_secs_all += played_secs;

        let completion_ratio = if ev.duration_secs.is_finite() && ev.duration_secs > 0.0 {
            (played_secs / ev.duration_secs).clamp(0.0, 1.0)
        } else if ev.skipped {
            0.0
        } else {
            1.0
        };
        completion_sum += completion_ratio;
        completion_count += 1;

        if let Some(bpm) = ev.bpm
            && bpm.is_finite() && (MIN_VALID_BPM..=MAX_VALID_BPM).contains(&bpm) {
                bpm_sum += bpm as f64;
                bpm_count += 1;
            }

        let track_key = if !ev.track_id.is_empty() {
            ev.track_id.clone()
        } else {
            format!("{}::{}", ev.artist.trim(), ev.title.trim())
        };

        let is_play = !ev.skipped || played_secs >= MIN_PLAY_SECS_WHEN_SKIPPED;
        if is_play {
            total_plays += 1;

            if let Some(dt) = DateTime::from_timestamp(ev.played_at, 0) {
                let hour = dt.with_timezone(&Local).hour() as usize;
                if hour < 24 {
                    hourly_plays[hour] += 1;
                }
            }

            let track_entry = track_map
                .entry(track_key.clone())
                .or_insert_with(|| TopTrackStat {
                    track_id: ev.track_id.clone(),
                    title: ev.title.clone(),
                    artist: ev.artist.clone(),
                    plays: 0,
                    total_secs: 0.0,
                });
            track_entry.plays += 1;
            track_entry.total_secs += played_secs;
            if track_entry.title.is_empty() && !ev.title.is_empty() {
                track_entry.title = ev.title.clone();
            }
            if track_entry.artist.is_empty() && !ev.artist.is_empty() {
                track_entry.artist = ev.artist.clone();
            }

            for raw_artist in ev.artist.split(", ") {
                let artist_name = raw_artist.trim();
                if !artist_name.is_empty() {
                    let artist_entry = artist_map
                        .entry(artist_name.to_string())
                        .or_insert_with(|| TopArtistStat {
                            artist: artist_name.to_string(),
                            plays: 0,
                            total_secs: 0.0,
                        });
                    artist_entry.plays += 1;
                    artist_entry.total_secs += played_secs;
                }
            }
        }

        if ev.skipped {
            total_skips += 1;

            let skip_entry = skip_map
                .entry(track_key)
                .or_insert_with(|| TopTrackStat {
                    track_id: ev.track_id.clone(),
                    title: ev.title.clone(),
                    artist: ev.artist.clone(),
                    plays: 0,
                    total_secs: 0.0,
                });
            skip_entry.plays += 1;
            skip_entry.total_secs += played_secs;
            if skip_entry.title.is_empty() && !ev.title.is_empty() {
                skip_entry.title = ev.title.clone();
            }
            if skip_entry.artist.is_empty() && !ev.artist.is_empty() {
                skip_entry.artist = ev.artist.clone();
            }
        }
    }

    let completion_pct = if completion_count > 0 {
        ((completion_sum / completion_count as f64) * 100.0)
            .round()
            .clamp(0.0, 100.0) as u8
    } else {
        0
    };

    let avg_bpm = if bpm_count > 0 {
        Some((bpm_sum / bpm_count as f64) as f32)
    } else {
        None
    };

    let mut top_tracks: Vec<TopTrackStat> = track_map.into_values().collect();
    sort_track_stats(&mut top_tracks);
    top_tracks.truncate(TOP_TRACKS_LIMIT);

    let mut top_artists: Vec<TopArtistStat> = artist_map.into_values().collect();
    top_artists.sort_by(|a, b| {
        b.plays
            .cmp(&a.plays)
            .then_with(|| b.total_secs.total_cmp(&a.total_secs))
            .then_with(|| a.artist.cmp(&b.artist))
    });
    top_artists.truncate(TOP_ARTISTS_LIMIT);

    let mut most_skipped: Vec<TopTrackStat> = skip_map.into_values().collect();
    sort_track_stats(&mut most_skipped);
    most_skipped.truncate(MOST_SKIPPED_LIMIT);

    ListeningStatsReport {
        total_plays,
        total_skips,
        total_hours: total_secs_all / 3600.0,
        completion_pct,
        avg_bpm,
        hourly_plays,
        top_tracks,
        top_artists,
        most_skipped,
    }
}

fn sort_track_stats(items: &mut [TopTrackStat]) {
    items.sort_by(|a, b| {
        b.plays
            .cmp(&a.plays)
            .then_with(|| b.total_secs.total_cmp(&a.total_secs))
            .then_with(|| a.title.cmp(&b.title))
            .then_with(|| a.track_id.cmp(&b.track_id))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn make_event(
        track_id: &str,
        title: &str,
        artist: &str,
        timing: (f64, f64, bool),
        bpm: Option<f32>,
        played_at: i64,
    ) -> PlayEventRecord {
        let (duration_secs, played_secs, skipped) = timing;
        PlayEventRecord {
            track_id: track_id.to_string(),
            title: title.to_string(),
            artist: artist.to_string(),
            duration_secs,
            played_secs,
            skipped,
            bpm,
            played_at,
        }
    }

    #[test]
    fn empty_events_returns_default_report() {
        let report = build_stats_report(&[]);
        assert_eq!(report, ListeningStatsReport::default());
    }

    #[test]
    fn build_stats_report_aggregates_plays_skips_bpm_hours_and_rankings() {
        let ts_morning = Local
            .with_ymd_and_hms(2026, 3, 15, 9, 30, 0)
            .single()
            .unwrap()
            .timestamp();
        let ts_evening = Local
            .with_ymd_and_hms(2026, 3, 15, 21, 15, 0)
            .single()
            .unwrap()
            .timestamp();

        let events = vec![
            // Full play of t1 (Artist A) at 09:30, valid BPM 120
            make_event("t1", "Alpha", "Artist A", (200.0, 200.0, false), Some(120.0), ts_morning),
            // Second full play of t1 (Artist A) at 09:30, valid BPM 140
            make_event("t1", "Alpha", "Artist A", (200.0, 180.0, false), Some(140.0), ts_morning),
            // Skipped after 20s (>= 15s -> counts as BOTH play and skip!), BPM out of bounds (ignored)
            make_event("t2", "Beta", "Artist B", (200.0, 20.0, true), Some(30.0), ts_evening),
            // Quick skip of t3 after 10s (< 15s -> skip only, NOT a play), BPM out of bounds (ignored)
            make_event("t3", "Gamma", "Artist C", (200.0, 10.0, true), Some(260.0), ts_evening),
            // Second quick skip of t3 -> t3 should be #1 most skipped
            make_event("t3", "Gamma", "Artist C", (200.0, 10.0, true), None, ts_evening),
        ];

        let report = build_stats_report(&events);

        // Plays: t1 (x2) + t2 (skipped at 20s >= 15s) = 3
        assert_eq!(report.total_plays, 3);
        // Skips: t2 + t3 (x2) = 3
        assert_eq!(report.total_skips, 3);

        // Total hours: (200 + 180 + 20 + 10 + 10) / 3600 = 420 / 3600
        assert!((report.total_hours - (420.0 / 3600.0)).abs() < 1e-6);

        // Completion pct: ratios = 1.0, 0.9, 0.1, 0.05, 0.05 => sum = 2.1 / 5 = 0.42 => 42%
        assert_eq!(report.completion_pct, 42);

        // Avg BPM: only 120.0 and 140.0 are in 50..=220 => 130.0
        assert_eq!(report.avg_bpm, Some(130.0));

        // Hourly buckets (local time)
        assert_eq!(report.hourly_plays[9], 2);
        assert_eq!(report.hourly_plays[21], 1);
        assert_eq!(report.hourly_plays.iter().sum::<u32>(), 3);

        // Top tracks
        assert_eq!(report.top_tracks.len(), 2);
        assert_eq!(report.top_tracks[0].track_id, "t1");
        assert_eq!(report.top_tracks[0].plays, 2);
        assert!((report.top_tracks[0].total_secs - 380.0).abs() < 1e-6);
        assert_eq!(report.top_tracks[1].track_id, "t2");
        assert_eq!(report.top_tracks[1].plays, 1);

        // Top artists
        assert_eq!(report.top_artists.len(), 2);
        assert_eq!(report.top_artists[0].artist, "Artist A");
        assert_eq!(report.top_artists[0].plays, 2);
        assert_eq!(report.top_artists[1].artist, "Artist B");
        assert_eq!(report.top_artists[1].plays, 1);

        // Most skipped
        assert_eq!(report.most_skipped.len(), 2);
        assert_eq!(report.most_skipped[0].track_id, "t3");
        assert_eq!(report.most_skipped[0].plays, 2);
        assert_eq!(report.most_skipped[1].track_id, "t2");
        assert_eq!(report.most_skipped[1].plays, 1);
    }

    #[test]
    fn build_stats_report_enforces_top_limits() {
        let ts = 1_700_000_000i64;
        let mut events = Vec::new();
        for i in 0..15 {
            events.push(make_event(
                &format!("play-{i}"),
                &format!("Track {i}"),
                &format!("Artist {i}"),
                (180.0, 180.0, false),
                Some(110.0),
                ts,
            ));
            events.push(make_event(
                &format!("skip-{i}"),
                &format!("Skipped {i}"),
                &format!("SkipArtist {i}"),
                (180.0, 4.0, true),
                None,
                ts,
            ));
        }

        let report = build_stats_report(&events);
        assert_eq!(report.top_tracks.len(), 10);
        assert_eq!(report.top_artists.len(), 10);
        assert_eq!(report.most_skipped.len(), 8);
    }

    #[test]
    fn build_stats_report_handles_youtube_track_ids_alongside_yandex() {
        let ts = 1_766_000_000i64;
        let events = vec![
            make_event(
                "yt:dQw4w9WgXcQ",
                "Never Gonna Give You Up",
                "Rick Astley",
                (213.0, 210.0, false),
                Some(113.0),
                ts,
            ),
            make_event(
                "yt:dQw4w9WgXcQ",
                "Never Gonna Give You Up",
                "Rick Astley",
                (213.0, 200.0, false),
                Some(114.0),
                ts + 300,
            ),
            make_event(
                "12345678",
                "Yandex Track",
                "YM Artist",
                (180.0, 5.0, true),
                None,
                ts + 600,
            ),
        ];
        let report = build_stats_report(&events);
        assert_eq!(report.total_plays, 2);
        assert_eq!(report.total_skips, 1);
        assert_eq!(report.top_tracks.len(), 1);
        assert_eq!(report.top_tracks[0].track_id, "yt:dQw4w9WgXcQ");
        assert_eq!(report.top_tracks[0].plays, 2);
        assert_eq!(report.top_artists[0].artist, "Rick Astley");
        assert_eq!(report.most_skipped[0].track_id, "12345678");
    }
}
