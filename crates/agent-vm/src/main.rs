#![warn(dead_code_pub_in_binary)]

mod args;
mod sandbox;
mod share;

use std::{io, os::unix::process::ExitStatusExt as _, process::ExitCode};

use anyhow::Context as _;
use tracing_subscriber::fmt;

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(code) => code,
        Err(err) => {
            tracing::error!(error = &*err);
            ExitCode::FAILURE
        }
    }
}

async fn run() -> anyhow::Result<ExitCode> {
    fmt().with_writer(io::stderr).init();
    let args = args::Args::parse_validated();
    let status = sandbox::Sandbox::spawn(args)?.wait().await?;
    let code = status
        .code()
        .or_else(|| status.signal().map(|s| s.wrapping_add(128)))
        .context("instance has no exit code or signal")?;
    let code = u8::try_from(code).context("exit code out of range")?;
    Ok(code.into())
}
