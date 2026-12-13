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

## Validation

- The locked Cargo dependency fetch and the Bazel lock update and check passed.
- 27 Python package tests, 28 installer tests, and 34 offline cache analyzer tests passed.
- The isolated request diagnostics port passed 277 API and record tests. The integrated suite is tracked separately.
- The early Code Mode host built and accepted `--help` on Linux x86-64.
- Integrated compilation, final Rust gates, installation, and publication are pending.
