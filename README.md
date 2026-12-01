# sandbox

Rootless microVM sandbox for agents and other untrusted code, egress only via a credential-injecting proxy.

## Crates

- `sandbox`: CLI binary.
- `sandbox-vmm`: QEMU microVM launcher library.
- `sandbox-virtiofs`: virtiofsd sidecar library.
- `sandbox-net`: userspace netstack library.

## Conventions

Set dependency versions in the workspace and features in crates.

Tested modules: `foo/mod.rs` + `foo/tests.rs`.
