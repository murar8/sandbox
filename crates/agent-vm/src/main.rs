#![warn(dead_code_pub_in_binary)]

mod args;
mod exit_code;
mod share;
mod virtiofsd;

use std::{collections::HashMap, env, io, process::ExitCode};

use anyhow::Context as _;
use futures_util::{StreamExt as _, stream::FuturesUnordered};
use tracing_subscriber::fmt;

#[tokio::main]
async fn main() -> ExitCode {
    fmt().with_writer(io::stderr).init();
    let args = args::Args::try_parse_from(env::args_os()).unwrap_or_else(|e| e.exit());
    match run(args).await {
        Ok(code) => code,
        Err(err) => {
            tracing::error!(error = &*err);
            ExitCode::FAILURE
        }
    }
}

async fn run(args: args::Args) -> anyhow::Result<ExitCode> {
    let mut vmm_shares = vec![];
    let mut virtiofsds = HashMap::new();
    for share in args.shares {
        let virtiofsd = spawn_virtiofsd(&share)
            .with_context(|| format!("failed to spawn virtiofsd for share `{}`", share.tag))?;
        let socket = virtiofsd.socket();
        let tag = share.tag.clone();
        vmm_shares.push(agent_vm_vmm::Share { socket, tag });
        virtiofsds.insert(share.tag, virtiofsd);
    }
    let config = agent_vm_vmm::Config {
        cpus: args.cpus,
        initrd: args.initrd,
        kernel: args.kernel,
        kernel_args: args.kernel_args,
        memory_mib: args.memory_mib,
        qemu: args.qemu,
        shares: vmm_shares,
    };
    let mut instance =
        agent_vm_vmm::Instance::spawn(&config).context("failed to spawn instance")?;
    // Remaining processes are killed on drop.
    let mut virtiofsds = virtiofsds
        .into_iter()
        .map(async |(tag, v)| virtiofsd::check(tag, v.wait().await))
        .collect::<FuturesUnordered<_>>();
    let status = loop {
        tokio::select! {
            status = instance.wait() => break status.context("failed to wait for instance")?,
            Some(result) = virtiofsds.next() => result?,
        }
    };
    exit_code::from_status(status).context("process has no exit code or signal")
}

#[tracing::instrument(name = "virtiofsd", skip_all, fields(tag = %share.tag))]
fn spawn_virtiofsd(share: &share::Share) -> io::Result<agent_vm_virtiofs::Virtiofsd> {
    agent_vm_virtiofs::Virtiofsd::spawn(&agent_vm_virtiofs::Config {
        readonly: share.readonly,
        shared_dir: share.path.clone(),
    })
}
