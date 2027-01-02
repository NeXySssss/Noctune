use crate::limits::WS_PING_INTERVAL;
use bytes::Bytes;
use futures_util::SinkExt;
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

pub const CRITICAL_QUEUE_CAP: usize = 32;
pub const BULK_QUEUE_CAP: usize = 4;
const WS_WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const WS_CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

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
    ws_pong_slot: Arc<Mutex<Option<Bytes>>>,
    ws_pong_notify: Arc<Notify>,
    bulk_tx: mpsc::Sender<TrackedBulkFrame>,
    close_tx: Arc<watch::Sender<bool>>,
    close_rx: watch::Receiver<bool>,
}

fn mark_closed(tx: &watch::Sender<bool>) {
    tx.send_if_modified(|closed| {
        if *closed {
            false
        } else {
            *closed = true;
            true
        }
    });
}

impl SocketWriterHandle {
    pub fn send_critical(&self, frame: Arc<Bytes>) -> bool {
        if self.is_closed() {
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
        if self.is_closed() {
            return;
        }
        {
            let mut slot = self.realtime_slot.lock();
            *slot = Some(frame);
        }
        self.realtime_notify.notify_one();
    }

    pub fn send_pong(&self, frame: Arc<Bytes>) {
        if self.is_closed() {
            return;
        }
        {
            let mut slot = self.pong_slot.lock();
            *slot = Some(frame);
        }
        self.pong_notify.notify_one();
    }

    pub fn send_ws_pong(&self, payload: Bytes) {
        if self.is_closed() {
            return;
        }
        {
            let mut slot = self.ws_pong_slot.lock();
            *slot = Some(payload);
        }
        self.ws_pong_notify.notify_one();
    }

    pub fn send_bulk(&self, frame: TrackedBulkFrame) -> bool {
        if self.is_closed() {
            return false;
        }
        self.bulk_tx.try_send(frame).is_ok()
    }

    pub fn kick(&self) {
        mark_closed(&self.close_tx);
    }

    pub fn is_closed(&self) -> bool {
        *self.close_rx.borrow()
    }

    pub async fn closed(&self) {
        let mut rx = self.close_rx.clone();
        let _ = rx.wait_for(|closed| *closed).await;
    }
}

pub fn create_socket_queue() -> (SocketWriterHandle, SocketWriterRx) {
    let (critical_tx, critical_rx) = mpsc::channel(CRITICAL_QUEUE_CAP);
    let (bulk_tx, bulk_rx) = mpsc::channel(BULK_QUEUE_CAP);
    let realtime_slot = Arc::new(Mutex::new(None));
    let realtime_notify = Arc::new(Notify::new());
    let pong_slot = Arc::new(Mutex::new(None));
    let pong_notify = Arc::new(Notify::new());
    let ws_pong_slot = Arc::new(Mutex::new(None));
    let ws_pong_notify = Arc::new(Notify::new());
    let (close_tx, close_rx) = watch::channel(false);
    let close_tx = Arc::new(close_tx);

    let handle = SocketWriterHandle {
        critical_tx,
        realtime_slot: Arc::clone(&realtime_slot),
        realtime_notify: Arc::clone(&realtime_notify),
        pong_slot: Arc::clone(&pong_slot),
        pong_notify: Arc::clone(&pong_notify),
        ws_pong_slot: Arc::clone(&ws_pong_slot),
        ws_pong_notify: Arc::clone(&ws_pong_notify),
        bulk_tx,
        close_tx: Arc::clone(&close_tx),
        close_rx: close_rx.clone(),
    };

    let rx = SocketWriterRx {
        critical_rx,
        realtime_slot,
        realtime_notify,
        pong_slot,
        pong_notify,
        ws_pong_slot,
        ws_pong_notify,
        bulk_rx,
        close_tx,
        close_rx,
    };

    (handle, rx)
}

pub struct SocketWriterRx {
    critical_rx: mpsc::Receiver<Arc<Bytes>>,
    realtime_slot: Arc<Mutex<Option<Arc<Bytes>>>>,
    realtime_notify: Arc<Notify>,
    pong_slot: Arc<Mutex<Option<Arc<Bytes>>>>,
    pong_notify: Arc<Notify>,
    ws_pong_slot: Arc<Mutex<Option<Bytes>>>,
    ws_pong_notify: Arc<Notify>,
    bulk_rx: mpsc::Receiver<TrackedBulkFrame>,
    close_tx: Arc<watch::Sender<bool>>,
    close_rx: watch::Receiver<bool>,
}

pub async fn run_socket_writer<S>(mut sink: S, mut rx: SocketWriterRx)
where
    S: SinkExt<Message> + Unpin,
{
    let mut ping_interval = tokio::time::interval(WS_PING_INTERVAL);
    ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Skip the immediate first tick so we don't ping right at t=0.
    ping_interval.tick().await;

    // Clone a separate receiver so `select!` can await `rx.close_rx.wait_for(...)`
    // without conflicting with `&mut close_rx` passed to send helpers.
    let mut send_close_rx = rx.close_rx.clone();

    loop {
        if *rx.close_rx.borrow() {
            let _ = tokio::time::timeout(WS_CLOSE_TIMEOUT, sink.send(Message::Close(None))).await;
            break;
        }

        tokio::select! {
            biased;
            _ = async { let _ = rx.close_rx.wait_for(|closed| *closed).await; } => {
                let _ = tokio::time::timeout(WS_CLOSE_TIMEOUT, sink.send(Message::Close(None))).await;
                break;
            }
            _ = rx.ws_pong_notify.notified() => {
                let maybe_payload = rx.ws_pong_slot.lock().take();
                if let Some(payload) = maybe_payload
                    && !send_message_cancellable(&mut sink, Message::Pong(payload), &mut send_close_rx).await
                {
                    break;
                }
            }
            maybe_crit = rx.critical_rx.recv() => {
                let Some(frame) = maybe_crit else {
                    break;
                };
                if send_text_frame(&mut sink, &frame, &mut send_close_rx).await.is_err() {
                    break;
                }
            }
            _ = rx.pong_notify.notified() => {
                let maybe_pong = rx.pong_slot.lock().take();
                if let Some(frame) = maybe_pong
                    && send_text_frame(&mut sink, &frame, &mut send_close_rx).await.is_err()
                {
                    break;
                }
            }
            _ = rx.realtime_notify.notified() => {
                let maybe_rt = rx.realtime_slot.lock().take();
                if let Some(frame) = maybe_rt
                    && send_text_frame(&mut sink, &frame, &mut send_close_rx).await.is_err()
                {
                    break;
                }
            }
            maybe_bulk = rx.bulk_rx.recv() => {
                let Some(frame) = maybe_bulk else {
                    break;
                };
                if send_text_frame(&mut sink, frame.payload(), &mut send_close_rx).await.is_err() {
                    break;
                }
            }
            _ = ping_interval.tick() => {
                if !send_message_cancellable(&mut sink, Message::Ping(Bytes::new()), &mut send_close_rx).await {
                    break;
                }
            }
        }
    }

    mark_closed(&rx.close_tx);
}

async fn send_text_frame<S>(
    sink: &mut S,
    bytes: &Bytes,
    close_rx: &mut watch::Receiver<bool>,
) -> Result<(), ()>
where
    S: SinkExt<Message> + Unpin,
{
    let text = std::str::from_utf8(bytes).map_err(|_| ())?;
    if send_message_cancellable(sink, Message::Text(text.into()), close_rx).await {
        Ok(())
    } else {
        Err(())
    }
}

async fn send_message_cancellable<S>(
    sink: &mut S,
    msg: Message,
    close_rx: &mut watch::Receiver<bool>,
) -> bool
where
    S: SinkExt<Message> + Unpin,
{
    if *close_rx.borrow() {
        return false;
    }
    tokio::select! {
        biased;
        _ = close_rx.wait_for(|closed| *closed) => false,
        res = tokio::time::timeout(WS_WRITE_TIMEOUT, sink.send(msg)) => {
            matches!(res, Ok(Ok(())))
        }
    }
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

    #[test]
    fn ws_pong_overwrites_stale_payload() {
        let (handle, rx) = create_socket_queue();
        handle.send_ws_pong(Bytes::from_static(b"p1"));
        handle.send_ws_pong(Bytes::from_static(b"p2"));
        let taken = rx.ws_pong_slot.lock().take().unwrap();
        assert_eq!(&taken[..], b"p2");
    }

    #[tokio::test]
    async fn closed_observes_kick_before_await_without_lost_wakeup() {
        let (handle, _rx) = create_socket_queue();
        handle.kick();
        tokio::time::timeout(Duration::from_millis(200), handle.closed())
            .await
            .expect("closed() must return immediately after kick()");
    }
}
