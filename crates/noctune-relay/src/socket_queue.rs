use crate::limits::WS_PING_INTERVAL;
use bytes::Bytes;
use futures_util::SinkExt;
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc};
use tokio_tungstenite::tungstenite::Message;

pub const CRITICAL_QUEUE_CAP: usize = 32;
pub const BULK_QUEUE_CAP: usize = 4;

#[derive(Debug)]
struct TrackedBulkInner {
    payload: Arc<Bytes>,
    bytes_len: usize,
    room_budget_used: Arc<AtomicUsize>,
    _global_permit: OwnedSemaphorePermit,
}

impl Drop for TrackedBulkInner {
    fn drop(&mut self) {
        self.room_budget_used
            .fetch_sub(self.bytes_len, Ordering::AcqRel);
    }
}

#[derive(Debug, Clone)]
pub struct TrackedBulkFrame {
    inner: Arc<TrackedBulkInner>,
}

impl TrackedBulkFrame {
    pub fn try_allocate(
        payload: Arc<Bytes>,
        global_sem: &Arc<Semaphore>,
        room_budget_used: &Arc<AtomicUsize>,
        room_budget_limit: usize,
    ) -> Option<Self> {
        let len = payload.len();
        let permit_count = u32::try_from(len).ok()?;
        let global_permit = global_sem.clone().try_acquire_many_owned(permit_count).ok()?;

        let mut cur = room_budget_used.load(Ordering::Acquire);
        loop {
            let next = cur.checked_add(len)?;
            if next > room_budget_limit {
                drop(global_permit);
                return None;
            }
            match room_budget_used.compare_exchange_weak(
                cur,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }

        Some(Self {
            inner: Arc::new(TrackedBulkInner {
                payload,
                bytes_len: len,
                room_budget_used: Arc::clone(room_budget_used),
                _global_permit: global_permit,
            }),
        })
    }

    pub fn payload(&self) -> &Bytes {
        &self.inner.payload
    }

    pub fn len(&self) -> usize {
        self.inner.bytes_len
    }

    pub fn is_empty(&self) -> bool {
        self.inner.bytes_len == 0
    }
}

#[derive(Debug, Clone)]
pub struct SocketWriterHandle {
    critical_tx: mpsc::Sender<Arc<Bytes>>,
    realtime_slot: Arc<Mutex<Option<Arc<Bytes>>>>,
    realtime_notify: Arc<Notify>,
    pong_slot: Arc<Mutex<Option<Arc<Bytes>>>>,
    pong_notify: Arc<Notify>,
    bulk_tx: mpsc::Sender<TrackedBulkFrame>,
    closed: Arc<AtomicBool>,
    close_notify: Arc<Notify>,
}

impl SocketWriterHandle {
    pub fn send_critical(&self, frame: Arc<Bytes>) -> bool {
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        match self.critical_tx.try_send(frame) {
            Ok(()) => true,
            Err(_) => {
                self.kick();
                false
            }
        }
    }

    pub fn send_realtime(&self, frame: Arc<Bytes>) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        {
            let mut slot = self.realtime_slot.lock();
            *slot = Some(frame);
        }
        self.realtime_notify.notify_one();
    }

    pub fn send_pong(&self, frame: Arc<Bytes>) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        {
            let mut slot = self.pong_slot.lock();
            *slot = Some(frame);
        }
        self.pong_notify.notify_one();
    }

    pub fn send_bulk(&self, frame: TrackedBulkFrame) -> bool {
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        self.bulk_tx.try_send(frame).is_ok()
    }

    pub fn kick(&self) {
        if !self.closed.swap(true, Ordering::AcqRel) {
            self.close_notify.notify_waiters();
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    pub async fn closed(&self) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        self.close_notify.notified().await;
    }
}

pub fn create_socket_queue() -> (SocketWriterHandle, SocketWriterRx) {
    let (critical_tx, critical_rx) = mpsc::channel(CRITICAL_QUEUE_CAP);
    let (bulk_tx, bulk_rx) = mpsc::channel(BULK_QUEUE_CAP);
    let realtime_slot = Arc::new(Mutex::new(None));
    let realtime_notify = Arc::new(Notify::new());
    let pong_slot = Arc::new(Mutex::new(None));
    let pong_notify = Arc::new(Notify::new());
    let closed = Arc::new(AtomicBool::new(false));
    let close_notify = Arc::new(Notify::new());

    let handle = SocketWriterHandle {
        critical_tx,
        realtime_slot: Arc::clone(&realtime_slot),
        realtime_notify: Arc::clone(&realtime_notify),
        pong_slot: Arc::clone(&pong_slot),
        pong_notify: Arc::clone(&pong_notify),
        bulk_tx,
        closed: Arc::clone(&closed),
        close_notify: Arc::clone(&close_notify),
    };

    let rx = SocketWriterRx {
        critical_rx,
        realtime_slot,
        realtime_notify,
        pong_slot,
        pong_notify,
        bulk_rx,
        closed,
        close_notify,
    };

    (handle, rx)
}

pub struct SocketWriterRx {
    critical_rx: mpsc::Receiver<Arc<Bytes>>,
    realtime_slot: Arc<Mutex<Option<Arc<Bytes>>>>,
    realtime_notify: Arc<Notify>,
    pong_slot: Arc<Mutex<Option<Arc<Bytes>>>>,
    pong_notify: Arc<Notify>,
    bulk_rx: mpsc::Receiver<TrackedBulkFrame>,
    closed: Arc<AtomicBool>,
    close_notify: Arc<Notify>,
}

pub async fn run_socket_writer<S>(mut sink: S, mut rx: SocketWriterRx)
where
    S: SinkExt<Message> + Unpin,
{
    let mut ping_interval = tokio::time::interval(WS_PING_INTERVAL);
    ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Skip the immediate first tick so we don't ping right at t=0.
    ping_interval.tick().await;

    loop {
        if rx.closed.load(Ordering::Acquire) {
            let _ = sink.send(Message::Close(None)).await;
            break;
        }

        tokio::select! {
            biased;
            _ = rx.close_notify.notified() => {
                let _ = sink.send(Message::Close(None)).await;
                break;
            }
            maybe_crit = rx.critical_rx.recv() => {
                let Some(frame) = maybe_crit else {
                    break;
                };
                if send_text_frame(&mut sink, &frame).await.is_err() {
                    break;
                }
            }
            _ = rx.pong_notify.notified() => {
                let maybe_pong = rx.pong_slot.lock().take();
                if let Some(frame) = maybe_pong
                    && send_text_frame(&mut sink, &frame).await.is_err()
                {
                    break;
                }
            }
            _ = rx.realtime_notify.notified() => {
                let maybe_rt = rx.realtime_slot.lock().take();
                if let Some(frame) = maybe_rt
                    && send_text_frame(&mut sink, &frame).await.is_err()
                {
                    break;
                }
            }
            maybe_bulk = rx.bulk_rx.recv() => {
                let Some(frame) = maybe_bulk else {
                    break;
                };
                if send_text_frame(&mut sink, frame.payload()).await.is_err() {
                    break;
                }
            }
            _ = ping_interval.tick() => {
                if sink.send(Message::Ping(Bytes::new())).await.is_err() {
                    break;
                }
            }
        }
    }

    if !rx.closed.swap(true, Ordering::AcqRel) {
        rx.close_notify.notify_waiters();
    }
}

async fn send_text_frame<S>(sink: &mut S, bytes: &Bytes) -> Result<(), ()>
where
    S: SinkExt<Message> + Unpin,
{
    let text = std::str::from_utf8(bytes).map_err(|_| ())?;
    sink.send(Message::Text(text.into())).await.map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracked_bulk_frame_charges_once_across_fanout_and_releases_on_drop() {
        let global_sem = Arc::new(Semaphore::new(1024));
        let room_used = Arc::new(AtomicUsize::new(0));
        let payload = Arc::new(Bytes::from(vec![b'x'; 256]));

        let frame = TrackedBulkFrame::try_allocate(payload, &global_sem, &room_used, 512).unwrap();
        assert_eq!(room_used.load(Ordering::Acquire), 256);
        assert_eq!(global_sem.available_permits(), 1024 - 256);

        let clones: Vec<_> = (0..15).map(|_| frame.clone()).collect();
        // Fan-out clones must NOT multiply room or global memory accounting.
        assert_eq!(room_used.load(Ordering::Acquire), 256);
        assert_eq!(global_sem.available_permits(), 1024 - 256);

        drop(frame);
        assert_eq!(room_used.load(Ordering::Acquire), 256);
        drop(clones);
        assert_eq!(room_used.load(Ordering::Acquire), 0);
        assert_eq!(global_sem.available_permits(), 1024);
    }

    #[test]
    fn critical_overflow_kicks_slow_socket() {
        let (handle, _rx) = create_socket_queue();
        let msg = Arc::new(Bytes::from_static(b"{}"));
        for _ in 0..CRITICAL_QUEUE_CAP {
            assert!(handle.send_critical(Arc::clone(&msg)));
        }
        assert!(!handle.is_closed());
        assert!(!handle.send_critical(msg));
        assert!(handle.is_closed());
    }

    #[test]
    fn realtime_overwrites_stale_frame() {
        let (handle, rx) = create_socket_queue();
        handle.send_realtime(Arc::new(Bytes::from_static(b"old")));
        handle.send_realtime(Arc::new(Bytes::from_static(b"new")));
        let taken = rx.realtime_slot.lock().take().unwrap();
        assert_eq!(&taken[..], b"new");
    }
}
