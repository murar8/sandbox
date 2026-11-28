use tokio::io::{AsyncBufReadExt as _, AsyncRead, BufReader};

/// Forwards virtiofsd stderr lines (`[<ts> <LEVEL> <target>] <message>`) to tracing.
pub async fn forward<R>(stderr: R)
where
    R: AsyncRead + Unpin,
{
    let mut stderr = BufReader::new(stderr);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match stderr.read_until(b'\n', &mut buf).await {
            Ok(0) => return,
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, "failed to read stderr");
                return;
            }
        }
        let line = String::from_utf8_lossy(&buf);
        let line = line.trim_end();
        let (level, message) = line
            .strip_prefix('[')
            .and_then(|rest| rest.split_once("] "))
            .and_then(|(header, message)| Some((header.split_whitespace().nth(1)?, message)))
            .unwrap_or(("INFO", line));
        match level {
            "ERROR" => tracing::error!("{message}"),
            "WARN" => tracing::warn!("{message}"),
            "DEBUG" => tracing::debug!("{message}"),
            "TRACE" => tracing::trace!("{message}"),
            _ => tracing::info!("{message}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use tokio::io::AsyncReadExt as _;
    use tokio_test::io::Builder;
    use tracing::{Level, field::display, subscriber::set_default};
    use tracing_mock::{event::ExpectedEvent, expect, subscriber};

    use super::forward;

    fn event(level: Level, message: &str) -> ExpectedEvent {
        expect::event()
            .at_level(level)
            .with_fields(expect::msg(message))
    }

    #[tokio::test]
    async fn forwards_lines() {
        let (subscriber, handle) = subscriber::mock()
            .event(event(Level::ERROR, "e"))
            .event(event(Level::WARN, "w"))
            .event(event(Level::DEBUG, "d"))
            .event(event(Level::TRACE, "t"))
            .event(event(Level::INFO, "i"))
            .event(event(Level::INFO, "[t ERROR x"))
            .event(event(Level::INFO, "[t] short"))
            .event(event(Level::INFO, "plain"))
            .event(event(Level::INFO, "\u{fffd}"))
            .only()
            .run_with_handle();
        let _guard = set_default(subscriber);
        let input = b"[t ERROR x] e\n\
            [t WARN x] w\n\
            [t DEBUG x] d\n\
            [t TRACE x] t\n\
            [t INFO x] i\n\
            [t ERROR x\n\
            [t] short\n\
            plain  \n\
            \xff";
        let mut reader = Builder::new().read(input).build();
        forward(&mut reader).await;
        handle.assert_finished();
    }

    #[tokio::test]
    async fn warns_on_read_error() {
        let error = expect::field("error").with_value(&display("e"));
        let fields = expect::msg("failed to read stderr").and(error);
        let event = expect::event().at_level(Level::WARN).with_fields(fields);
        let (subscriber, handle) = subscriber::mock().event(event).only().run_with_handle();
        let _guard = set_default(subscriber);
        let mut reader = Builder::new()
            .read_error(io::Error::other("e"))
            .read(b"x")
            .build();
        forward(&mut reader).await;
        handle.assert_finished();
        let mut rest = String::new();
        reader.read_to_string(&mut rest).await.unwrap();
        assert_eq!(rest, "x");
    }
}
