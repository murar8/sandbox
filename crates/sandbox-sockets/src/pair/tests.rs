use std::io::{Read as _, Write as _};

use super::listener_pair;

#[test]
fn creates_connected_pair() {
    let (listener, mut stream) = listener_pair().unwrap();
    let (mut accepted, _) = listener.accept().unwrap();
    stream.write_all(b"ping").unwrap();
    drop(stream);
    let mut received = String::new();
    accepted.read_to_string(&mut received).unwrap();
    assert_eq!(received, "ping");
}

#[test]
fn leaves_nothing_on_filesystem() {
    let (listener, _stream) = listener_pair().unwrap();
    let addr = listener.local_addr().unwrap();
    let dir = addr.as_pathname().unwrap().parent().unwrap();
    assert!(!dir.exists(), "{} still exists", dir.display());
}
