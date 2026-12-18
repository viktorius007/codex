# Codex 0.179.0 local update

The previous fork tip was `96df23b4794b38fc898457e75b9cede7390563f7` on 0.177.4. The new base is `rust-v0.179.0` at `def35dcf1e9d26e96d542cbe87d9db15d088cb6b`. The local build version is `0.179.0+local.17`. The previous tip has a local backup branch named `backup/local16-before-0.179.0`. [Upstream release](https://github.com/openai/codex/releases/tag/rust-v0.179.0)

## Decisions

- Upstream now sends the project instructions and environment with the user's input. That put the agent-specific role ahead of text shared by all agents, so fresh subagents lost the shared cached prefix. The role and mode are now held back and sent directly after the shared text. [Context order](../codex-rs/core/src/context/world_state/mod.rs)
- Stable plugin skill locations were ported onto upstream's new skills code. Only packages from a real plugin, without a synthetic display path, receive a stable location. [Skill catalog](../codex-rs/ext/skills/src/catalog.rs)
- Automatic result delivery was merged with upstream's new mail claim loop. Goal continuation uses upstream's runtime.
- Upstream now tracks the Linux launcher itself. Its check and the local process watch are both kept. The `/dev/fd` denial uses upstream's typed mounts.
- A sandbox planning error is now reported after the launcher is chosen, as upstream's tests require.
- The local V8 typed-array correction in the package builder retired. Upstream builds the V8 archive and binding together with Bazel, with the matching 64-byte limit.

## Build requirement

`just install-local-package` now needs Bazel, or both `RUSTY_V8_ARCHIVE` and `RUSTY_V8_SRC_BINDING_PATH`. This Linux host has no Bazel, so the build used the published V8 152.2.0 pair, checked against the published manifest:

| File | SHA-256 |
| --- | --- |
| `librusty_v8_ptrcomp_sandbox_release_x86_64-unknown-linux-gnu.a.gz` | `b3b490f2aa809eda7f6ac727f851fb00ce8355be72827577cfaac28c7137dbcd` |
| `src_binding_ptrcomp_sandbox_release_x86_64-unknown-linux-gnu.rs` | `3e4d5fecdbe0f98a6017e69d7ca82519a77fb032c5eb5e4cdbecdd3e2ec519d5` |

The published binding sets `v8__TYPED_ARRAY_MAX_SIZE_IN_HEAP` to 0. The build used a copy with that one line set to 64, which matches the archive.

## Validation

- Formatting, scoped lint for the changed crates, and the app-server and configuration schema writers passed. The Bazel lock check did not run because Bazel is absent.
- The complete workspace run at `612dff9482bf3707dede08d638549a2cab6fd8fa` recorded 27,821 passes, nine failures and 62 configured skips.
- Three failures were snapshots containing the old version string. They pass after the refresh in `eec570ff786cc28ddb5cf91e46d27e2db525eca2`, the only change to tested files after the complete run.
- `workspace_credentials_stay_masked_across_host_rotation` failed because other tests had filled the shared temporary folder beyond upstream's 512-entry limit. A second attempt failed when a neighbouring test's folder disappeared. It passed 20 of 20 runs in its own folder.
- The other five cases are blocked on this host. All five passed in a separate Linux guest with zero skips: four managed TCP cases and the unreadable-descriptor case.
- `background_exec_completion_starts_a_follow_up_turn_without_polling` passed.
- The packaging tests (21), installer tests (28) and offline cache analyzer tests (39) passed.

## Installation

Installed `0.179.0+local.17` on Linux x86-64 at 2026-12-18T22:54:03Z. The package was compiled from `eec570ff786cc28ddb5cf91e46d27e2db525eca2`. Every installed file matches the candidate checksums, and the installed app server returned the expected version on its first request. The bundled Bubblewrap helper has the same checksum as the one used in the guest.

The release is `/home/agent/.local/lib/codex-local/0.179.0+local.17-3151314ca4b3`. The rollback package is `/home/agent/.local/lib/codex-local/0.177.4+local.16-d55b61d1626b`; its checksums were verified before the switch. [Installation provenance](/home/agent/.local/lib/codex-local/0.179.0+local.17-3151314ca4b3/provenance.json) · [Validation evidence](/home/agent/.local/lib/codex-local/0.179.0+local.17-3151314ca4b3/validation.tar.gz)

The managed background daemon on this host is the official upstream 0.177.4 release. It was not running and was left unchanged.

## Patch comparison

The old series had 209 patches and the rebased series has 212. The comparison found 173 identical patches and 33 adapted patches. Three old commits have no direct match: the plugin-resource read and the protocol fixture refresh were absorbed into the ported code, and the V8 correction retired apart from its documentation. Five later commits adapt the series to 0.179.0 interfaces or refresh fixtures.
