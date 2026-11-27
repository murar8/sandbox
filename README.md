# agent-vm

Rootless microVM sandbox for agents and untrusted code, egress only via a credential-injecting proxy.

## Crates

- `agent-vm`: CLI binary.
- `agent-vm-vmm`: QEMU microVM launcher library.
- `agent-vm-virtiofs`: virtiofsd sidecar library.

## Conventions

Set dependency versions in the workspace and features in crates.
