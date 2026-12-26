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

pub(crate) async fn read_idle_stdio_line<S, P>(
    stdin: &mut tokio::io::BufReader<S>,
    pipe: &mut tokio::io::BufReader<P>,
    limit: usize,
) -> Result<Option<Vec<u8>>>
where
    S: tokio::io::AsyncRead + Unpin,
    P: tokio::io::AsyncRead + Unpin,
{
    use tokio::io::AsyncBufReadExt;

    tokio::select! {
        biased;
        pipe_state = async {
            pipe.fill_buf().await.map(|bytes| bytes.is_empty())
        } => match pipe_state {
            Ok(true) => Err(
                "PandaCode closed the MCP connection while the adapter was idle.".into(),
            ),
            Ok(false) => Err(
                "PandaCode sent data without an outstanding MCP request.".into(),
            ),
            Err(error) => Err(error.to_string()),
        },
        input = read_line_bounded(stdin, limit) => input,
    }
}

pub(crate) async fn read_line_bounded<R>(
    reader: &mut tokio::io::BufReader<R>,
    limit: usize,
) -> Result<Option<Vec<u8>>>
where
    R: tokio::io::AsyncRead + Unpin,
{
    use tokio::io::AsyncBufReadExt;
    let mut line = Vec::new();
    loop {
        let available = reader.fill_buf().await.map_err(|error| error.to_string())?;
        if available.is_empty() {
            return if line.is_empty() {
                Ok(None)
            } else {
                Err("MCP request ended before its newline delimiter.".into())
            };
        }
        let count = available
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(available.len(), |position| position + 1);
        if line.len().saturating_add(count) > limit {
            return Err("MCP request exceeds the 64 KiB limit.".into());
        }
        let has_newline = available.get(count.saturating_sub(1)) == Some(&b'\n');
        line.extend_from_slice(&available[..count]);
        reader.consume(count);
        if has_newline {
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return Ok(Some(line));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::{pending, ready};
    use std::{
        io,
        pin::Pin,
        task::{Context, Poll},
    };
    use tokio::io::{duplex, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader, ReadBuf};
    use tokio::sync::watch;
    use tokio::time::{timeout, Duration};

    async fn read_idle_stdio_line_with_timeout<S, P>(
        stdin: &mut BufReader<S>,
        pipe: &mut BufReader<P>,
        limit: usize,
    ) -> Result<Option<Vec<u8>>>
    where
        S: AsyncRead + Unpin,
        P: AsyncRead + Unpin,
    {
        timeout(
            Duration::from_secs(1),
            read_idle_stdio_line(stdin, pipe, limit),
        )
        .await
        .expect("idle stdio read did not complete within one second")
    }

    struct FailingReader;

    impl AsyncRead for FailingReader {
        fn poll_read(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            Poll::Ready(Err(io::Error::other("fixture server read error")))
        }
    }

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

    #[tokio::test]
    async fn idle_stdio_reads_bounded_lf_and_crlf_lines_and_stdin_eof() {
        let (mut stdin_writer, stdin_reader) = duplex(64);
        let (_pipe_writer, pipe_reader) = duplex(64);
        let mut stdin = BufReader::new(stdin_reader);
        let mut pipe = BufReader::new(pipe_reader);
        stdin_writer.write_all(b"first\nsecond\r\n").await.unwrap();

        assert_eq!(
            read_idle_stdio_line_with_timeout(&mut stdin, &mut pipe, 8).await,
            Ok(Some(b"first".to_vec()))
        );
        assert_eq!(
            read_idle_stdio_line_with_timeout(&mut stdin, &mut pipe, 8).await,
            Ok(Some(b"second".to_vec()))
        );
        drop(stdin_writer);
        assert_eq!(
            read_idle_stdio_line_with_timeout(&mut stdin, &mut pipe, 8).await,
            Ok(None)
        );
    }

    #[tokio::test]
    async fn idle_stdio_preserves_the_bounded_line_error() {
        let (mut stdin_writer, stdin_reader) = duplex(64);
        let (_pipe_writer, pipe_reader) = duplex(64);
        let mut stdin = BufReader::new(stdin_reader);
        let mut pipe = BufReader::new(pipe_reader);
        stdin_writer.write_all(b"12345678\n").await.unwrap();

        assert_eq!(
            read_idle_stdio_line_with_timeout(&mut stdin, &mut pipe, 8).await,
            Err("MCP request exceeds the 64 KiB limit.".into())
        );
    }

    #[tokio::test]
    async fn idle_stdio_preserves_the_unterminated_line_error_at_stdin_eof() {
        let (mut stdin_writer, stdin_reader) = duplex(64);
        let (_pipe_writer, pipe_reader) = duplex(64);
        let mut stdin = BufReader::new(stdin_reader);
        let mut pipe = BufReader::new(pipe_reader);
        stdin_writer.write_all(b"partial").await.unwrap();
        drop(stdin_writer);

        assert_eq!(
            read_idle_stdio_line_with_timeout(&mut stdin, &mut pipe, 64).await,
            Err("MCP request ended before its newline delimiter.".into())
        );
    }

    #[tokio::test]
    async fn idle_stdio_fails_closed_when_server_reaches_eof() {
        let (_stdin_writer, stdin_reader) = duplex(64);
        let (pipe_writer, pipe_reader) = duplex(64);
        drop(pipe_writer);
        let mut stdin = BufReader::new(stdin_reader);
        let mut pipe = BufReader::new(pipe_reader);

        assert_eq!(
            read_idle_stdio_line_with_timeout(&mut stdin, &mut pipe, 64).await,
            Err("PandaCode closed the MCP connection while the adapter was idle.".into())
        );
    }

    #[tokio::test]
    async fn idle_stdio_fails_closed_on_server_read_error() {
        let (_stdin_writer, stdin_reader) = duplex(64);
        let mut stdin = BufReader::new(stdin_reader);
        let mut pipe = BufReader::new(FailingReader);

        assert_eq!(
            read_idle_stdio_line_with_timeout(&mut stdin, &mut pipe, 64).await,
            Err("fixture server read error".into())
        );
    }

    #[tokio::test]
    async fn idle_stdio_fails_closed_on_unsolicited_server_bytes() {
        let (_stdin_writer, stdin_reader) = duplex(64);
        let (mut pipe_writer, pipe_reader) = duplex(64);
        let mut stdin = BufReader::new(stdin_reader);
        let mut pipe = BufReader::new(pipe_reader);
        pipe_writer.write_all(b"unexpected\n").await.unwrap();

        assert_eq!(
            read_idle_stdio_line_with_timeout(&mut stdin, &mut pipe, 64).await,
            Err("PandaCode sent data without an outstanding MCP request.".into())
        );
    }

    #[tokio::test]
    async fn idle_stdio_pipe_readiness_wins_when_both_sides_are_ready() {
        let (mut stdin_writer, stdin_reader) = duplex(64);
        let (mut pipe_writer, pipe_reader) = duplex(64);
        let mut stdin = BufReader::new(stdin_reader);
        let mut pipe = BufReader::new(pipe_reader);
        stdin_writer.write_all(b"request\n").await.unwrap();
        pipe_writer.write_all(b"unsolicited\n").await.unwrap();

        assert_eq!(
            read_idle_stdio_line_with_timeout(&mut stdin, &mut pipe, 64).await,
            Err("PandaCode sent data without an outstanding MCP request.".into())
        );
    }
}
