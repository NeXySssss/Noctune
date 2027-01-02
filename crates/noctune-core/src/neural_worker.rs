//! One HTDemucs process per player. A new request supersedes the old one,
//! but cannot start its child until the old child has been reaped.
use anyhow::Result;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::oneshot;
use uuid::Uuid;
use noctune_audio::{NeuralWorkerJob, PreRenderedTransition, read_transition_file};

const MAX_STDERR_LINE_BYTES: usize = 16 * 1024;
const STDERR_DRAIN_GRACE: std::time::Duration = std::time::Duration::from_millis(250);

type Pair = (String, String);

struct Request {
    id: Uuid,
    pair: Pair,
    // Replacing or clearing the request closes the receiver, even for A→B→A.
    _cancel: oneshot::Sender<()>,
}

#[derive(Default)]
pub(super) struct NeuralWorker {
    // Keep successful requests here too, to deduplicate already armed transitions.
    current: Mutex<Option<Request>>,
    process: tokio::sync::Mutex<()>,
}

impl NeuralWorker {
    pub fn reserve(&self, pair: Pair, forced: bool) -> Option<(Uuid, oneshot::Receiver<()>)> {
        let mut current = self.current.lock();
        if !forced && current.as_ref().is_some_and(|r| r.pair == pair) {
            return None;
        }
        let id = Uuid::new_v4();
        let (tx, rx) = oneshot::channel();
        *current = Some(Request {
            id,
            pair,
            _cancel: tx,
        });
        Some((id, rx))
    }

    pub fn cancel(&self) {
        *self.current.lock() = None;
    }

    pub fn is_current(&self, id: Uuid) -> bool {
        self.current.lock().as_ref().is_some_and(|r| r.id == id)
    }

    // Validate and publish under the same lock. An obsolete task must never
    // arm old PCM or clear a newer reservation for the same track pair.
    pub fn finish(&self, id: Uuid, publish: impl FnOnce() -> bool) {
        let mut current = self.current.lock();
        if current.as_ref().is_some_and(|r| r.id == id) && !publish() {
            *current = None;
        }
    }

    pub async fn render(
        &self,
        id: Uuid,
        job: NeuralWorkerJob,
        cancel: oneshot::Receiver<()>,
        status: impl FnMut(&str),
    ) -> Result<PreRenderedTransition> {
        let tmp = std::env::temp_dir();
        let input = TempFile(tmp.join(format!("noctune-dj-job-{id}.json")));
        let output = TempFile(tmp.join(format!("noctune-dj-out-{id}.bin")));
        tokio::fs::write(&input.0, serde_json::to_vec(&job)?).await?;

        let mut cmd = Command::new(std::env::current_exe()?);
        cmd.arg("--neural-dj-worker").arg(&input.0).arg(&output.0);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        self.run(cmd, cancel, status).await?;
        tokio::task::spawn_blocking(move || read_transition_file(&output.0)).await?
    }

    async fn run(
        &self,
        mut cmd: Command,
        mut cancel: oneshot::Receiver<()>,
        mut status: impl FnMut(&str),
    ) -> Result<()> {
        let _permit = self.process.lock().await;
        // A queued request may already have been replaced before acquiring the lock.
        if !matches!(cancel.try_recv(), Err(oneshot::error::TryRecvError::Empty)) {
            anyhow::bail!("DJ render cancelled");
        }
        let mut child = cmd
            .env("NOCTUNE_WATCH_PARENT_STDIN", "1")
            .stdin(Stdio::piped())
            .kill_on_drop(true)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;
        // Child::wait closes stdin by default. Keep the watchdog pipe open
        // until the child exits, including while its stderr is being drained.
        let _watchdog = child.stdin.take();
        let mut stderr = BufReader::new(
            child
                .stderr
                .take()
                .ok_or_else(|| anyhow::anyhow!("missing piped stderr"))?,
        );
        let drain = async {
            let mut line = Vec::new();
            let mut discarding = false;
            loop {
                let chunk = match stderr.fill_buf().await {
                    Ok(buf) if !buf.is_empty() => buf,
                    _ => break,
                };
                let (consumed, saw_newline) = match chunk.iter().position(|&b| b == b'\n') {
                    Some(idx) => (idx + 1, true),
                    None => (chunk.len(), false),
                };
                if !discarding {
                    let slice = &chunk[..consumed];
                    let remaining = MAX_STDERR_LINE_BYTES.saturating_sub(line.len());
                    if slice.len() <= remaining {
                        line.extend_from_slice(slice);
                    } else {
                        line.extend_from_slice(&slice[..remaining]);
                        discarding = true;
                    }
                }
                stderr.consume(consumed);
                if saw_newline {
                    if let Some(msg) = line.strip_prefix(b"STATUS:") {
                        status(String::from_utf8_lossy(msg).trim_end());
                    }
                    line.clear();
                    discarding = false;
                }
            }
            if !line.is_empty()
                && let Some(msg) = line.strip_prefix(b"STATUS:")
            {
                status(String::from_utf8_lossy(msg).trim_end());
            }
        };
        // Do not block on a silent stderr pipe when a track changes, and do not
        // hang waiting for EOF if a grandchild inherits stderr after exit.
        let mut child_exit = None;
        let mut drain_done = false;
        tokio::pin!(drain);
        let cancelled = loop {
            tokio::select! {
                biased;
                _ = &mut cancel => {
                    break true;
                }
                () = &mut drain, if !drain_done => {
                    drain_done = true;
                    if child_exit.is_some() {
                        break false;
                    }
                }
                res = child.wait(), if child_exit.is_none() => {
                    child_exit = Some(res);
                    if drain_done {
                        break false;
                    }
                    let _ = tokio::time::timeout(STDERR_DRAIN_GRACE, &mut drain).await;
                    break false;
                }
            }
        };
        if cancelled {
            child.kill().await?;
            anyhow::bail!("DJ render cancelled");
        }
        let exit = match child_exit {
            Some(res) => res?,
            None => child.wait().await?,
        };
        anyhow::ensure!(exit.success(), "AI worker exited with {exit}");
        Ok(())
    }
}

struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(b: &str) -> Pair {
        ("a".into(), b.into())
    }

    #[test]
    fn deduplicates_running_and_armed_pairs_but_allows_retry_and_mix_now() {
        let worker = NeuralWorker::default();
        let (first, _rx) = worker.reserve(pair("b"), false).unwrap();
        assert!(worker.reserve(pair("b"), false).is_none());
        worker.finish(first, || true);
        assert!(worker.reserve(pair("b"), false).is_none());
        let (forced, _rx) = worker.reserve(pair("b"), true).unwrap();
        worker.finish(forced, || false);
        assert!(worker.reserve(pair("b"), false).is_some());
    }

    #[test]
    fn stale_completion_cannot_publish_or_clear_a_reused_pair() {
        let worker = NeuralWorker::default();
        let (first, mut old) = worker.reserve(pair("b"), false).unwrap();
        let (_, mut skipped) = worker.reserve(pair("c"), false).unwrap();
        let (last, mut current) = worker.reserve(pair("b"), false).unwrap();
        assert_eq!(old.try_recv(), Err(oneshot::error::TryRecvError::Closed));
        assert_eq!(
            skipped.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        );
        worker.finish(first, || panic!("stale result"));
        assert!(worker.is_current(last));
        worker.cancel();
        assert_eq!(
            current.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        );
        worker.finish(last, || panic!("result after cancellation"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn replacing_silent_child_reaps_it_before_starting_next() {
        use tokio::time::{Duration, timeout};
        let worker = NeuralWorker::default();
        let (_, cancel) = worker.reserve(pair("b"), false).unwrap();
        let (ready, pid) = oneshot::channel::<u32>();
        let mut ready = Some(ready);
        let mut first = Command::new("/bin/sh");
        first.args(["-c", "echo STATUS:$$ >&2; exec sleep 30"]);
        let running = worker.run(first, cancel, |msg| {
            ready.take().unwrap().send(msg.parse().unwrap()).unwrap();
        });
        let replace = async {
            let pid = pid.await.unwrap();
            let (_, cancel) = worker.reserve(pair("c"), false).unwrap();
            let mut next = Command::new("/bin/sh");
            // A zombie would still answer kill -0.
            next.args(["-c", &format!("! kill -0 {pid} 2>/dev/null")]);
            worker.run(next, cancel, |_| {}).await.unwrap();
        };
        let (cancelled, ()) = timeout(Duration::from_secs(5), async {
            tokio::join!(running, replace)
        })
        .await
        .expect("cancellation blocked by silent stderr");
        assert!(cancelled.is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn wait_keeps_parent_watchdog_open_and_drains_status() {
        let worker = NeuralWorker::default();
        let (_, cancel) = worker.reserve(pair("b"), false).unwrap();
        use tokio::time::{Duration, timeout};
        let mut cmd = Command::new("/bin/sh");
        cmd.args([
            "-c",
            r#"
            test "$NOCTUNE_WATCH_PARENT_STDIN" = 1 || exit 1
            echo STATUS:ready >&2
            read line
        "#,
        ]);
        let (ready, mut signal) = tokio::sync::mpsc::unbounded_channel();
        let running = worker.run(cmd, cancel, |s| ready.send(s.to_string()).unwrap());
        tokio::pin!(running);
        timeout(Duration::from_secs(5), async {
            tokio::select! {
                result = &mut running => panic!("worker exited before cancellation: {result:?}"),
                status = signal.recv() => assert_eq!(status.as_deref(), Some("ready")),
            }
            // read must block until cancellation. Premature EOF would exit the child.
            assert!(
                timeout(Duration::from_millis(100), &mut running)
                    .await
                    .is_err()
            );
            worker.cancel();
            assert!(running.await.is_err());
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn invalidated_request_never_launches() {
        let worker = NeuralWorker::default();
        let (_, cancel) = worker.reserve(pair("b"), false).unwrap();
        worker.cancel();
        let result = worker
            .run(Command::new("nonexistent-dj-worker"), cancel, |_| {})
            .await;
        assert_eq!(result.unwrap_err().to_string(), "DJ render cancelled");
    }
}
