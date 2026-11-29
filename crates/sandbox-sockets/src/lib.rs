#![warn(unnameable_types)]

mod pair;

use std::{
    io,
    os::unix::net::{UnixListener, UnixStream},
};

/// Creates the sockets connecting the VM to its backends.
pub trait Sockets {
    /// Creates a listener with a stream already connected to it.
    ///
    /// # Errors
    ///
    /// Returns an error if the sockets cannot be created.
    fn listener_pair(&self) -> io::Result<(UnixListener, UnixStream)>;
}

/// Unix domain sockets that leave nothing on the filesystem.
#[derive(Debug)]
pub struct UnixSockets;

impl Sockets for UnixSockets {
    fn listener_pair(&self) -> io::Result<(UnixListener, UnixStream)> {
        pair::listener_pair()
    }
}
