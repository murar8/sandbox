#![warn(dead_code_pub_in_binary)]

mod args;

use std::{io, os::unix::process::ExitStatusExt as _, process::ExitCode};

use anyhow::Context as _;
use clap::Parser as _;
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
    let args = args::Args::parse();
    let mut instance =
        agent_vm_vmm::Instance::spawn(&args.into()).context("failed to spawn instance")?;
    let status = instance
        .wait()
        .await
        .context("failed to wait for instance")?;
    let code = status
        .code()
        .or_else(|| status.signal().map(|s| s.wrapping_add(128)))
        .context("instance has no exit code or signal")?;
    let code = u8::try_from(code).context("exit code out of range")?;
    Ok(code.into())
}
