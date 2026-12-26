//! Cancel generation-bound transport I/O after the admission gate drains.

type Result<T> = std::result::Result<T, String>;

pub(crate) async fn connection_io<T, F>(
    stop: &mut tokio::sync::watch::Receiver<bool>,
    operation: F,
) -> Result<Option<T>>
where
    F: std::future::Future<Output = Result<T>>,
{
    // A connection task may be scheduled after disable has already signaled
    // its cloned receiver, so check the current value before selecting.
    if *stop.borrow() {
        return Ok(None);
    }
    tokio::select! {
        biased;
        _ = stop.changed() => Ok(None),
        result = operation => result.map(Some),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::{pending, ready};
    use tokio::io::{duplex, AsyncReadExt};
    use tokio::sync::watch;
    use tokio::time::{timeout, Duration};
    #[tokio::test]
    async fn late_receiver_already_stopped_is_not_admitted() {
        let (send, receiver) = watch::channel(false);
        send.send(true).unwrap();
        let mut cloned = receiver.clone();
        assert_eq!(connection_io(&mut cloned, ready(Ok(81))).await, Ok(None));
    }
    #[tokio::test]
    async fn healthy_io_and_error_pass_through() {
        let (_send, mut rx) = watch::channel(false);
        assert_eq!(connection_io(&mut rx, ready(Ok(81))).await, Ok(Some(81)));
        assert_eq!(
            connection_io(&mut rx, ready(Err::<u8, _>("fixture".into()))).await,
            Err("fixture".into())
        );
    }
    #[tokio::test]
    async fn sender_closed_is_fail_closed() {
        let (sender, mut rx) = watch::channel(false);
        drop(sender);
        assert_eq!(
            connection_io(&mut rx, pending::<Result<u8>>()).await,
            Ok(None)
        );
    }
    #[tokio::test]
    async fn disable_drops_idle_connection_held_by_pending_reader() {
        let (mut server, mut client) = duplex(32);
        let (send, mut receiver) = watch::channel(false);
        let (started, started_rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            started.send(()).unwrap();
            let mut byte = [0_u8; 1];
            connection_io(&mut receiver, async {
                server.read(&mut byte).await.map_err(|e| e.to_string())
            })
            .await
        });
        started_rx.await.unwrap();
        send.send(true).unwrap();
        assert_eq!(
            timeout(Duration::from_secs(1), task)
                .await
                .unwrap()
                .unwrap(),
            Ok(None)
        );
        let mut byte = [0_u8; 1];
        assert_eq!(
            timeout(Duration::from_secs(1), client.read(&mut byte))
                .await
                .unwrap()
                .unwrap(),
            0
        );
    }
}
