//! Userspace network stack serving a guest NIC.

#![warn(missing_docs, unnameable_types)]

mod device;
mod ip;
mod netstack;
pub mod tcp;

pub use netstack::{Config, Netstack};
