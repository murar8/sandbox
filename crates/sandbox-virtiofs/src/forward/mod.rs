use tokio::io::{AsyncBufReadExt as _, AsyncRead, BufReader};

#[cfg(test)]
mod tests;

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
