use crate::{CoreNotification, PlayerCore, RotorState};
use std::sync::Arc;
use ym_api::Track;

impl PlayerCore {
    /// Start Rotor v2 ("My Vibe" or Vibe by track/artist/playlist/mood seeds).
    pub async fn start_wave(self: &Arc<Self>, seeds: Vec<String>, title: String) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::Toast("Сначала войди в аккаунт".into()));
            return;
        };
        match cli.rotor_session_new(seeds.clone()).await {
            Ok(resp) => {
                let tracks: Vec<Track> = resp.sequence.into_iter().map(|s| s.track).collect();
                if tracks.is_empty() {
                    self.emit(CoreNotification::Toast("Волна не вернула треки".into()));
                    return;
                }
                let wave_name = resp
                    .wave
                    .as_ref()
                    .map(|w| w.name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or(title);
                let sid = resp.radio_session_id.clone();
                let bid = resp.batch_id.clone();

                *self.rotor.write() = Some(RotorState {
                    session_id: sid.clone(),
                    batch_id: bid.clone(),
                    refilling: false,
                });
                {
                    let mut st = self.state.write();
                    st.wave_active = true;
                    st.wave_title = wave_name;
                    st.wave_seeds = seeds;
                }
                let cli_fb = cli.clone();
                self.rt_handle.spawn(async move {
                    let _ = cli_fb
                        .rotor_session_feedback(&sid, "radioStarted", None, None, bid.as_deref())
                        .await;
                });

                self.play_queue(tracks, 0, true).await;
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!("Ошибка запуска Волны: {e}")));
            }
        }
    }


    pub(super) async fn maybe_refill_rotor(self: &Arc<Self>) {
        let should_refill = {
            let st = self.state.read();
            let remaining = st.queue.len().saturating_sub(st.queue_index + 1);
            st.wave_active && remaining <= 2
        };
        if !should_refill {
            return;
        }
        let (sid, queue_ids) = {
            let mut rg = self.rotor.write();
            let Some(ref mut r) = *rg else { return };
            if r.refilling {
                return;
            }
            r.refilling = true;
            let st = self.state.read();
            let ids: Vec<String> = st
                .queue
                .iter()
                .rev()
                .take(10)
                .map(|t| t.id.clone())
                .collect();
            (r.session_id.clone(), ids)
        };
        let Some(cli) = self.client() else { return };
        let me = self.clone();
        self.rt_handle.spawn(async move {
            match cli.rotor_session_tracks(&sid, &queue_ids).await {
                Ok(resp) => {
                    let mut st = me.state.write();
                    for item in resp.sequence {
                        st.queue.push(item.track);
                    }
                    if let Some(ref mut r) = *me.rotor.write() {
                        if let Some(bid) = resp.batch_id {
                            r.batch_id = Some(bid);
                        }
                        r.refilling = false;
                    }
                }
                Err(e) => {
                    tracing::warn!("Rotor refill error: {e:#}");
                    if let Some(ref mut r) = *me.rotor.write() {
                        r.refilling = false;
                    }
                }
            }
        });
    }

    pub(super) fn send_rotor_feedback(&self, event_type: &str, track_id: &str, played_secs: Option<f64>) {
        let Some(cli) = self.client() else { return };
        let info = self
            .rotor
            .read()
            .as_ref()
            .map(|r| (r.session_id.clone(), r.batch_id.clone()));
        let Some((sid, bid)) = info else { return };
        let ev = event_type.to_string();
        let tid = track_id.to_string();
        self.rt_handle.spawn(async move {
            let _ = cli
                .rotor_session_feedback(&sid, &ev, Some(&tid), played_secs, bid.as_deref())
                .await;
        });
    }

}
