#![warn(dead_code_pub_in_binary)]

mod args;
mod exit_code;
mod sandbox;
mod share;

use std::{io, process::ExitCode};

use tracing_subscriber::fmt;

#[tokio::main]
async fn main() -> ExitCode {
    fmt().with_writer(io::stderr).init();
    let args = args::Args::parse_validated();
    match run(args).await {
        Ok(code) => code,
        Err(err) => {
            tracing::error!(error = &*err);
            ExitCode::FAILURE
        }
    }
}

async fn run(args: args::Args) -> anyhow::Result<ExitCode> {
    let sandbox = sandbox::Sandbox::spawn(args)?;
    let status = sandbox.wait().await?;
    Ok(exit_code::from_status(status)?)
}
