use std::{
    io,
    os::unix::net::{UnixListener, UnixStream},
};

#[cfg(test)]
mod tests;

/// Creates a listener with a stream connected to it, removing the socket file before returning.
pub fn listener_pair() -> io::Result<(UnixListener, UnixStream)> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("socket");
    let listener = UnixListener::bind(&path)?;
    let stream = UnixStream::connect(path)?;
    dir.close()?;
    Ok((listener, stream))
}
