# Codex 0.177.4 local update

The previous fork tip was `a6f3c365caf33e78a667b64e9d946f59b9983e66` on 0.170.0. The new base is `rust-v0.177.4` at `50c90d2e9294930c2a5ee77eb106498f1e2a096e`. The local build version is `0.177.4+local.16`. The previous fork tip has a local backup branch named `backup/local15-before-0.177.4`. [Upstream release](https://github.com/openai/codex/releases/tag/rust-v0.177.4)

## Decisions

- Preserve one automatic completion wake for a native V2 parent. Keep V3's explicit worker reporting and wake policy. A second success path could wake a parent after it already handled the explicit report. [Upstream V3 change](https://github.com/openai/codex/commit/b9cbe0d977)
- Keep standard live web search. Upstream removed model-selected Search MCP routing, so the old discovery fixes in `adca5a2b0c` and `e402048090` retired with that route. Preserve the separate tool-discovery response pairing fix. [Upstream search change](https://github.com/openai/codex/commit/4360c5f813)
- Use upstream's immediate terminal SSE error handling and retain the local regression for a terminal error followed by a transport failure. [Upstream SSE change](https://github.com/openai/codex/commit/513577302a)
- Install on this Linux machine using the installer’s user-local destinations. The existing 0.170.0+local.15 package passed rollback launch, architecture, and checksum checks. The Mac installation procedure remains documented in the root instructions.

## Build and tool setup

Linux dependencies were extracted into a private scratch sysroot. The system lacks several development packages and this account has no sudo rights. The published V8 archive and bindings were verified against the checksum manifest pinned by the release. The package builder now performs that selection and verification itself. Direct Cargo commands use the same verified assets.

Ubuntu's uutils coreutils 0.10.0 returned an unknown-program error when the installer retention test copied its multicall `sleep` executable under the name `codex-code-mode-host`. The test expects that copied helper to remain running while a newer release is installed. The Linux fixture now compiles a small process at the exact helper path and the full set of 28 installer tests passed on replay. [Installer fixture](../scripts/install/test_install_sh.py)

Rusty V8 152.2.0 shipped a Linux x86-64 binding with an inline typed-array limit of zero bytes. The checked native archive uses 64 bytes. The package builder verifies both published checksums and generates the corrected binding for that exact artifact pair. The published files remain available for comparison. The package build exercised the automatic resolver.

## Validation

- The locked Cargo fetch, Bazel lock check, stable and experimental app-server schema generation, formatting, and scoped lint checks passed.
- The package and installer suites each passed 28 tests. The offline cache analyzer passed 34 tests.
- The final focused replay passed 74 tests, and the sandbox mount planner and helper capability probes passed two more.
- The full workspace run at `138d475e569a7761619176136052109a918f4279` recorded 27,052 passes and 62 configured skips. A local Git hook started during one fixture's setup and triggered its filesystem monitor. The fixture now disables hooks on its setup commands. All 32 worktree tests passed on replay with the workspace's dependency configuration. The fixture was the sole source change after the full suite.
- All five Linux cases blocked on the build host passed in a separate Linux guest with zero skips. The guest could create the required namespaces and open the TUN device. Four TCP variants passed, including launcher and relay failure. The shell snapshot test verified that the descriptor directory was unreadable and the environment still restored. The bundled helper shipped in this package has the same checksum as the one used in the guest.
- A short private temporary directory and `umask 022` allowed tests to use short socket paths and standard permissions. The workspace test staging copied the built `bwrap` into `$CARGO_TARGET_DIR/dev-small/codex-resources/bwrap`, matching the installed resource layout.

The workspace run led to fixes for V2 results lost during managed shutdown, unread worker mail consumed by failed reloads, and command-exit events held by an unrelated approval. It also exposed a Linux launcher cleanup race and a conflict between the descriptor deny mount and Bubblewrap's generated symlink. The launcher now watches both relevant processes while preserving group cleanup. The bundled helper keeps the standard private devices and leaves room for the unreadable, read-only descriptor mount.

## Installation

Installed `0.177.4+local.16` on Linux x86-64 at 2026-12-14T00:53:22Z. The package was compiled from `1833d4812d1200edf69a26f83c5f26767ec2a40d`. The installed CLI, Code Mode host, exec server, Bubblewrap, and ripgrep launched and matched the candidate checksums. The installed CLI's app server returned the expected version on its first protocol request.

The versioned release is `/home/agent/.local/lib/codex-local/0.177.4+local.16-d55b61d1626b`. The verified rollback package is `/home/agent/.local/lib/codex-local/0.170.0+local.15-c825778ecd6e`. [Installation provenance](/home/agent/.local/lib/codex-local/0.177.4+local.16-d55b61d1626b/provenance.json) · [Validation evidence](/home/agent/.local/lib/codex-local/0.177.4+local.16-d55b61d1626b/validation.tar.gz)

The patch comparison found 101 identical commit patches and 43 adapted patches. Earlier-only entries were reviewed against the replacement implementations, current fixtures, version changes, and the decisions above. The old fork tip remains available as `backup/local15-before-0.177.4`.
