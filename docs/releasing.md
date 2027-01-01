# Releasing Pipit

Only authorized release automation publishes. [release-plz.toml](../release-plz.toml)
keeps the 24 public packages in the `pipit` version group, inheriting the same
workspace version. `pipit-xtask` is private. An archive check is local: it does
not create a crate, reserve a name or prove that a registry upload will succeed.

During `0.x`, releases default to a patch bump (`0.2.0` → `0.2.1`), even for
`feat:` commits. We disable `cargo-semver-checks` in release-plz, so only
explicitly marked breaking changes trigger a minor bump. Use `!:` in the
commit header (e.g. `feat!:`) or a `BREAKING CHANGE:` footer.

## Before enabling publication

Use a clean checkout, the [pinned toolchain](../rust-toolchain.toml), Python 3.11+,
`just`, `cargo-deny` and `actionlint`. Follow [local setup](README.md#working-from-a-checkout).

```sh
unset CARGO_TARGET_DIR
export SDL_AUDIO_DRIVER=dummy
just check
just audit
just gate closure
just test
just kani
just shader-matrix
cargo test --locked --workspace --doc
actionlint .github/workflows/ci.yml .github/workflows/release.yml
just package
python3 scripts/check-docs.py --archives
```

The [packaging check](../tools/pipit-xtask/packages.py) packages the public
workspace together so unpublished siblings resolve locally. It verifies the
normalized manifests and archive contents, then runs full Cargo verification
for the independent packages in layer 0. Inspect the license and README of each
archive against the source tree. Check name availability, ownership, the version
and the release commit before authorizing publication.

## What triggers a release?

[Release](../.github/workflows/release.yml) accepts successful **push** runs of
[CI](../.github/workflows/ci.yml) for the same commit on the upstream `main`.
CI runs only on Ubuntu Linux. It verifies shader rebuilds, exercises both wgpu
formats on Mesa Lavapipe, and compiles the SDL bridges against checked headers.
Header checks do not link SDL or exercise a desktop window. On Apple Silicon,
run `PIPIT_NATIVE_MATRIX=1 just test` with SDL3 and SDL3_ttf, the
[native checks](native.md) and `just gpu-parity` separately. The release
workflow does not wait for these local checks.
A pull request run cannot authorize publication. In GitHub Actions, **Run workflow**
on `main` offers two commands:

- `release-pr` (default) only prepares a release PR. It does not need registry
  access. Enable GitHub Actions PR creation in repository settings, or configure
  a suitably scoped `RELEASE_PR_TOKEN`. A PR created with `GITHUB_TOKEN` may not
  trigger another workflow automatically. The job still provides SHA-256-verified
  SDL3 and SDL3_ttf headers for the `sdl` and `ttf` APIs.
- `release` checks for successful push CI on the selected SHA before publishing.
  It does not create a PR. `release_always = false` still applies: release-plz
  expects the commit to be associated with a merged release PR. A manual run
  is not a way to force an ordinary commit to publish.

Automatic runs with credentials attempt the release first, then prepare a release
PR on success. With neither a token nor explicit OIDC opt-in, the publish job
logs a skip and exits successfully; no automatic PR is attempted. Manual
`release-pr` remains available. A configured but invalid credential is an error,
not a reason to silently change methods.

## First publication: API token and dependency order

1. An authorized owner with a verified crates.io email creates a short-lived
   [API token](https://crates.io/settings/tokens). Restrict crate names to the
   literal prefix pattern `pipit-*`. Choose `publish-new` for initial uploads
   and `publish-update` for updates. Do not grant ownership or yank permissions.
   A wildcard covers **future** matching names too. It neither reserves the
   prefix nor overrides another owner's rights.
2. Under **Settings → Secrets and variables → Actions → Secrets**, add the token
   as a repository secret named `CARGO_REGISTRY_TOKEN`. Never put the token in
   a variable, Git, an issue or a log. The workflow prefers a nonempty token
   over OIDC. Use a separate credential for GitHub PR creation.
3. Use the release PR to select the version. After authorization and successful
   CI, let release-plz publish in dependency order. The following layers describe
   dependencies, not five concurrent jobs. Check registry visibility before
   moving to dependent crates, including optional dependencies.

| Layer | Count | Packages |
| --- | ---: | --- |
| 0 | 9 | `pipit-addressables`, `pipit-core`, `pipit-css`, `pipit-ecs`, `pipit-flow`, `pipit-playback`, `pipit-pshd`, `pipit-quickjs`, `pipit-save` |
| 1 | 6 | `pipit-gpu`, `pipit-headless`, `pipit-mod`, `pipit-physics`, `pipit-shaderc`, `pipit-ui-macros` |
| 2 | 2 | `pipit-sdl`, `pipit-wgpu` |
| 3 | 6 | `pipit-2d`, `pipit-audio`, `pipit-full`, `pipit-particles`, `pipit-ui`, `pipit-window` |
| 4 | 1 | `pipit-engine` |

**Plan for throttling.** crates.io limits new crate creation separately from
version updates. Serialize first uploads. On HTTP 429 stop the run and honor
`Retry-After` or the registry's stated retry time. If neither is supplied, wait
with increasing delays and jitter rather than starting parallel retries. Check
the registry and index for every attempted name and version, especially after
a timeout. Resume the same authorized release from the first missing package
once the cooldown expires. Do not republish an accepted version or bump versions
just to work around the limit. Verify all 24 versions before switching credentials.

## Subsequent releases: Trusted Publishing (OIDC)

A new crate cannot use OIDC for its first upload. For **each existing crate**,
an owner must add a [trusted publisher](https://crates.io/docs/trusted-publishing)
in the crate settings:

| Field | Value |
| --- | --- |
| Provider | GitHub Actions |
| Owner / repository | `pipitry` / `pipit-engine` |
| Workflow filename | `release.yml`, not the display name or full path |
| Environment | Leave empty unless the publishing job declares the same environment |

After binding every crate, set the Actions repository **variable**
`CRATES_OIDC_ENABLED` to `true` and remove the registry **secret**. Revoke the
bootstrap token on crates.io. Only the release job requests `id-token: write`.
[release-plz](https://release-plz.dev/docs/github/quickstart) exchanges the
GitHub identity for a short-lived token; the OIDC step must omit the
`CARGO_REGISTRY_TOKEN` environment entry entirely. To disable automatic
publishing, remove the secret and clear the variable.

## 中文摘要

`0.x` 期间默认只升 patch（如 `0.2.0` → `0.2.1`），新增功能也不例外。
只有在提交标题用 `!:` 或在提交尾注用 `BREAKING CHANGE:` 标记破坏性变更时，才升 minor。

首次发布须使用限定为 `pipit-*` 的短期令牌，将其保存为 Actions 密钥 `CARGO_REGISTRY_TOKEN`。
按上表五层顺序发布 24 个包，等待上游版本在索引中可见。遇到 429 时遵守服务端退避时间，核对已成功的版本后再续发，不并行重试。
首次发布后，逐包绑定 `pipitry/pipit-engine` 的 `release.yml`，将仓库变量 `CRATES_OIDC_ENABLED` 设为 `true`，移除并撤销旧令牌。
云端 CI 仅在 Ubuntu Linux 上运行。macOS 的 [SDL3 原生检查](native.md)和双后端 Metal 像素对照在本地执行，不阻塞发布。
未配置凭据时自动发布会成功跳过；仍可在 `main` 手动选择 `release-pr`。手动 `release` 也要求对应提交通过推送 CI，并遵循发布 PR 规则。
