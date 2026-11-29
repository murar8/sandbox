#![warn(dead_code_pub_in_binary)]

mod args;
mod disk;
mod exit_code;
mod options;
mod run;
mod share;

use std::{env, error::Error, io, process::ExitCode};

use tracing_subscriber::fmt;

#[tokio::main]
async fn main() -> ExitCode {
    fmt().with_writer(io::stderr).init();
    let args = args::Args::try_parse_from(env::args_os()).unwrap_or_else(|e| e.exit());
    let run = run::run(
        args,
        &sandbox_vmm::Qemu,
        &sandbox_virtiofs::Virtiofsd,
        &sandbox_sockets::UnixSockets,
    );
    match run.await {
        Ok(code) => code,
        Err(err) => {
            let err: &dyn Error = &err;
            tracing::error!(error = err);
            ExitCode::FAILURE
        }
    }
}
