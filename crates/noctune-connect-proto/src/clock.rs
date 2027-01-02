use serde::{Deserialize, Serialize};

/// Threshold below which drift is ignored (`< 40 ms`).
pub const CLOCK_NOOP_DRIFT_MS: i64 = 40;

/// Threshold at or above which drift triggers an instant seek (`>= 250 ms`).
pub const CLOCK_SNAP_DRIFT_MS: i64 = 250;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClockState {
    Playing,
    #[default]
    Paused,
    Buffering,
    DjTransition {
        next_item_id: u64,
        progress: f32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlaybackClock {
    pub anchor_pos_ms: u64,
    pub anchor_server_ms: i64,
    /// Strictly `0.0` when `Paused | Buffering`; `speed_pitch` (`0.5..=2.0`) when `Playing | DjTransition`.
    pub rate: f32,
    pub state: ClockState,
}

impl<'de> Deserialize<'de> for PlaybackClock {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct RawPlaybackClock {
            anchor_pos_ms: u64,
            anchor_server_ms: i64,
            rate: f32,
            state: ClockState,
        }

        let raw = RawPlaybackClock::deserialize(deserializer)?;
        if !raw.rate.is_finite() {
            return Err(serde::de::Error::custom("PlaybackClock rate must be finite"));
        }
        if let ClockState::DjTransition { progress, .. } = &raw.state
            && !progress.is_finite()
        {
            return Err(serde::de::Error::custom(
                "ClockState::DjTransition progress must be finite",
            ));
        }
        Ok(Self::new(
            raw.anchor_pos_ms,
            raw.anchor_server_ms,
            raw.rate,
            raw.state,
        ))
    }
}

impl Default for PlaybackClock {
    fn default() -> Self {
        Self {
            anchor_pos_ms: 0,
            anchor_server_ms: 0,
            rate: 0.0,
            state: ClockState::Paused,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClockSyncAction {
    Noop,
    Slew { rate_factor: f32 },
    Snap { target_pos_ms: u64 },
}

impl PlaybackClock {
    /// Construct a clock ensuring `rate` strictly obeys state invariants:
    /// `0.0` for `Paused | Buffering`, clamped positive rate for `Playing | DjTransition`.
    pub fn new(anchor_pos_ms: u64, anchor_server_ms: i64, rate: f32, state: ClockState) -> Self {
        let effective_rate = match state {
            ClockState::Paused | ClockState::Buffering => 0.0,
            ClockState::Playing | ClockState::DjTransition { .. } => {
                if rate.is_finite() && rate > 0.0 {
                    rate.clamp(0.5, 2.0)
                } else {
                    1.0
                }
            }
        };
        Self {
            anchor_pos_ms,
            anchor_server_ms,
            rate: effective_rate,
            state,
        }
    }

    /// Project the playback position in milliseconds at `now_server_ms`.
    pub fn project_pos_ms(&self, now_server_ms: i64) -> u64 {
        if matches!(self.state, ClockState::Paused | ClockState::Buffering)
            || !self.rate.is_finite()
            || self.rate <= 0.0
        {
            return self.anchor_pos_ms;
        }
        let clamped_rate = self.rate.clamp(0.5, 2.0);
        let elapsed_ms = now_server_ms.saturating_sub(self.anchor_server_ms).max(0) as f64;
        let delta = (elapsed_ms * f64::from(clamped_rate)).round();
        if delta.is_finite() && delta >= 0.0 {
            self.anchor_pos_ms.saturating_add(delta as u64)
        } else {
            self.anchor_pos_ms
        }
    }

    /// Compute the clock synchronization action given local playback position and current server time.
    pub fn sync_action(&self, local_pos_ms: u64, now_server_ms: i64) -> ClockSyncAction {
        let target_pos_ms = self.project_pos_ms(now_server_ms);
        Self::sync_action_for_positions(target_pos_ms, local_pos_ms)
    }

    /// Compute the clock synchronization action directly from `target_pos_ms` and `local_pos_ms`.
    pub fn sync_action_for_positions(target_pos_ms: u64, local_pos_ms: u64) -> ClockSyncAction {
        let drift_ms = target_pos_ms.min(i64::MAX as u64) as i64
            - local_pos_ms.min(i64::MAX as u64) as i64;
        let abs_drift = drift_ms.saturating_abs();
        if abs_drift < CLOCK_NOOP_DRIFT_MS {
            ClockSyncAction::Noop
        } else if abs_drift < CLOCK_SNAP_DRIFT_MS {
            let rate_factor = 1.0 + (drift_ms as f32 / 2500.0).clamp(-0.04, 0.04);
            ClockSyncAction::Slew { rate_factor }
        } else {
            ClockSyncAction::Snap { target_pos_ms }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_and_buffering_enforce_zero_rate() {
        let paused = PlaybackClock::new(12_345, 1_000, 1.5, ClockState::Paused);
        assert_eq!(paused.rate, 0.0);
        assert_eq!(paused.project_pos_ms(50_000), 12_345);

        let buffering = PlaybackClock::new(9_000, 1_000, 1.0, ClockState::Buffering);
        assert_eq!(buffering.rate, 0.0);
        assert_eq!(buffering.project_pos_ms(50_000), 9_000);
    }

    #[test]
    fn playing_projects_with_speed_pitch_rate() {
        let clock = PlaybackClock::new(10_000, 1_000, 1.25, ClockState::Playing);
        assert_eq!(clock.rate, 1.25);
        assert_eq!(clock.project_pos_ms(5_000), 15_000);
    }

    #[test]
    fn sync_action_thresholds_noop_slew_snap() {
        let clock = PlaybackClock::new(10_000, 1_000, 1.0, ClockState::Playing);
        // target at 2000ms is 11_000ms
        assert_eq!(clock.sync_action(10_970, 2_000), ClockSyncAction::Noop);
        assert_eq!(clock.sync_action(11_039, 2_000), ClockSyncAction::Noop);

        match clock.sync_action(10_900, 2_000) {
            ClockSyncAction::Slew { rate_factor } => {
                assert!((rate_factor - 1.04).abs() < 1e-6);
            }
            other => panic!("expected Slew, got {other:?}"),
        }

        match clock.sync_action(11_150, 2_000) {
            ClockSyncAction::Slew { rate_factor } => {
                assert!(rate_factor < 1.0);
            }
            other => panic!("expected Slew, got {other:?}"),
        }

        assert_eq!(
            clock.sync_action(10_750, 2_000),
            ClockSyncAction::Snap {
                target_pos_ms: 11_000
            }
        );
        assert_eq!(
            clock.sync_action(11_300, 2_000),
            ClockSyncAction::Snap {
                target_pos_ms: 11_000
            }
        );
    }

    #[test]
    fn deserialize_enforces_rate_bounds_and_rejects_non_finite() {
        let paused: PlaybackClock = serde_json::from_str(
            r#"{"anchor_pos_ms":1000,"anchor_server_ms":500,"rate":1.75,"state":{"kind":"paused"}}"#,
        )
        .unwrap();
        assert_eq!(paused.rate, 0.0);

        let high: PlaybackClock = serde_json::from_str(
            r#"{"anchor_pos_ms":1000,"anchor_server_ms":500,"rate":1e30,"state":{"kind":"playing"}}"#,
        )
        .unwrap();
        assert_eq!(high.rate, 2.0);

        let low: PlaybackClock = serde_json::from_str(
            r#"{"anchor_pos_ms":1000,"anchor_server_ms":500,"rate":0.01,"state":{"kind":"playing"}}"#,
        )
        .unwrap();
        assert_eq!(low.rate, 0.5);

        let inf_err = serde_json::from_str::<PlaybackClock>(
            r#"{"anchor_pos_ms":1000,"anchor_server_ms":500,"rate":1e40,"state":{"kind":"playing"}}"#,
        );
        assert!(inf_err.is_err());

        let dj_inf_err = serde_json::from_str::<PlaybackClock>(
            r#"{"anchor_pos_ms":1000,"anchor_server_ms":500,"rate":1.0,"state":{"kind":"dj_transition","next_item_id":7,"progress":1e40}}"#,
        );
        assert!(dj_inf_err.is_err());

        let unclamped = PlaybackClock {
            anchor_pos_ms: 1_000,
            anchor_server_ms: 0,
            rate: 1e30,
            state: ClockState::Playing,
        };
        assert_eq!(unclamped.project_pos_ms(1_000), 3_000);
    }
}
