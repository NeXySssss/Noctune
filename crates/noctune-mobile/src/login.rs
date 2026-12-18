//! Device authorization. Only the public confirmation URL and short user code
//! cross the UI boundary. Dropping this object cancels pending HTTP work.
use crate::runtime;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use noctune_core::DeviceLoginPoll;

pub(crate) enum Update {
    Confirm { url: String, code: String },
    Failed(&'static str),
}

pub(crate) struct Login {
    events: mpsc::UnboundedReceiver<Update>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Login {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Login {
    pub fn next(&mut self) -> Option<Update> {
        self.events.try_recv().ok()
    }

    pub fn begin() -> Self {
        let (tx, events) = mpsc::unbounded_channel();
        let task = runtime::tokio_rt().spawn(async move {
            let fail = |msg| {
                let _ = tx.send(Update::Failed(msg));
                runtime::notify_ui();
            };
            let Some(core) = runtime::get_core() else {
                return fail("Плеер ещё запускается. Повторите вход.");
            };
            let Ok(device) = core.start_device_login().await else {
                return fail("Не удалось связаться с Яндексом. Проверьте сеть и повторите.");
            };
            let url = device.verification_url_complete();
            if ![
                "https://ya.ru/",
                "https://yandex.ru/",
                "https://oauth.yandex.ru/",
                "https://passport.yandex.ru/",
                "https://oauth.yandex.com/",
                "https://yandex.com/",
            ]
            .iter()
            .any(|base| url.starts_with(base))
            {
                return fail("Яндекс вернул неподдерживаемый адрес подтверждения.");
            }
            if tx
                .send(Update::Confirm {
                    url,
                    code: device.user_code,
                })
                .is_err()
            {
                return;
            }
            runtime::notify_ui();
            let started = Instant::now();
            let timeout = Duration::from_secs(device.expires_in_secs.min(1800));
            let mut interval = device.interval_secs.max(2);
            let mut failures = 0;
            while started.elapsed() < timeout {
                tokio::time::sleep(Duration::from_secs(interval.min(60))).await;
                if started.elapsed() >= timeout {
                    break;
                }
                match core.poll_device_login(&device.device_code).await {
                    DeviceLoginPoll::Pending => failures = 0,
                    DeviceLoginPoll::SlowDown => interval = interval.saturating_add(5),
                    DeviceLoginPoll::Authorized(_) => return,
                    DeviceLoginPoll::Expired => break,
                    DeviceLoginPoll::Denied => {
                        return fail("Вход отменён. Можно попробовать снова.");
                    }
                    DeviceLoginPoll::Error(_) if failures < 2 => failures += 1,
                    DeviceLoginPoll::Error(_) => {
                        return fail("Вход не завершён. Проверьте сеть и доступ к Музыке.");
                    }
                }
            }
            fail("Время подтверждения истекло. Начните вход заново.");
        });
        Self { events, task }
    }
}
