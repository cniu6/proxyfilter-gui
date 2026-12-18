//! An engine status read is on the window's render path. Keep the IPC probe off it.
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::watch;

pub(super) async fn monitor(
    mut stop: watch::Receiver<bool>,
    ready: Arc<AtomicBool>,
    interval: Duration,
    probe: impl Fn() -> bool + Clone + Send + 'static,
) {
    let mut activated = false;
    loop {
        tokio::select! {
            _ = crate::transparent::runner::stopped(&mut stop) => return,
            _ = tokio::time::sleep(interval) => {}
        }
        activated |= ready.load(Ordering::Acquire);
        if !activated {
            continue;
        }
        // The extension can reassert its connection. Keep its bridge bound
        // during a failed status request so a subsequent probe can recover.
        let healthy = tokio::select! {
            _ = crate::transparent::runner::stopped(&mut stop) => return,
            result = tokio::task::spawn_blocking(probe.clone()) => result.unwrap_or(false),
        };
        ready.store(healthy, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn no_poll_before_activation_and_a_disconnect_is_visible() {
        let (tx, rx) = watch::channel(false);
        let live = Arc::new(AtomicBool::new(false));
        let polled = Arc::new(AtomicBool::new(false));
        let observed = polled.clone();
        let task = tokio::spawn(monitor(
            rx,
            live.clone(),
            Duration::from_millis(5),
            move || {
                observed.store(true, Ordering::Release);
                false
            },
        ));
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!polled.load(Ordering::Acquire));
        assert!(!task.is_finished());
        live.store(true, Ordering::Release);
        tokio::time::timeout(Duration::from_secs(3), async {
            while live.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert!(
            !task.is_finished(),
            "a transient failure must not close the bridge"
        );
        drop(tx);
        task.await.unwrap();
    }

    #[tokio::test]
    async fn status_returns_to_healthy_after_a_transient_failure() {
        let (tx, rx) = watch::channel(false);
        let live = Arc::new(AtomicBool::new(true));
        let connected = Arc::new(AtomicBool::new(false));
        let probe = connected.clone();
        let task = tokio::spawn(monitor(
            rx,
            live.clone(),
            Duration::from_millis(5),
            move || probe.load(Ordering::Acquire),
        ));
        tokio::time::timeout(Duration::from_secs(3), async {
            for expected in [false, true] {
                connected.store(expected, Ordering::Release);
                while live.load(Ordering::Acquire) != expected {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
        })
        .await
        .unwrap();
        tx.send(true).unwrap();
        task.await.unwrap();
    }

    #[tokio::test]
    async fn shutdown_wakes_a_sleeping_monitor() {
        let (tx, rx) = watch::channel(false);
        let live = Arc::new(AtomicBool::new(true));
        let task = tokio::spawn(monitor(rx, live, Duration::from_secs(60), || {
            panic!("unexpected IPC")
        }));
        tx.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
    }
}
