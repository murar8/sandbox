# sandbox

Rootless microVM sandbox for agents and other untrusted code, egress only via a credential-injecting proxy.

## Crates

- `sandbox`: CLI binary.
- `sandbox-sockets`: sockets connecting the VM to its backends.
- `sandbox-vmm`: QEMU microVM launcher library.
- `sandbox-virtiofs`: virtiofsd sidecar library.

## Conventions

Set dependency versions in the workspace and features in crates.

Tested modules: `foo/mod.rs` + `foo/tests.rs`.
