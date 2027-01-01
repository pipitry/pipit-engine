# Pipit developer guides

Start with the [three-tick example](../README.md#quick-start). The host owns time,
input, resource lifetimes and presentation. These guides explain where to hand
work to Pipit and which decisions still belong to the host.

简体中文：[引擎概览与快速开始](../README.zh-CN.md) · [发布指南摘要](releasing.md#中文摘要)。下表按开发任务列出英文指南。

| Guide | When to use it | 中文索引 |
| --- | --- | --- |
| [Simulation](simulation.md) | Choose a crate, schedule systems and recover from a failed tick | 模拟、调度与回放 |
| [Native setup](native.md) | Choose SDL GPU or wgpu, build SDL bridges and handle window lifetimes | 原生环境与窗口 |
| [Rendering](rendering.md) | Share submitters, poll captures and compare Metal pixels | 渲染与读回 |
| [Shaders](shaders.md) | Compile Slang, select backends and check resource layouts | 着色器工具与格式 |
| [Audio](audio.md) | Schedule PCM output and recover from backpressure | 混音与队列 |
| [UI](ui.md) | Mount controls, route input and update a text atlas | 界面与文字 |
| [Assets](assets.md) | Pack files, inject a read source and determine scene readiness | 资源打包与加载 |
| [Particles](particles.md) | Simulate an effect and choose an upload path | 粒子模拟与绘制 |
| [State and scripts](state.md) | Restore documents, load mods and budget script execution | 存档与脚本 |
| [Releasing](releasing.md) | Prepare and authenticate a workspace release | 发布与凭据 |

## Working from a checkout

Install rustup and a C/C++ toolchain. Run [setup.sh](../scripts/setup.sh) or
[setup.ps1](../scripts/setup.ps1) once to fetch the locked dependencies and
check all targets with the [pinned Rust toolchain](../rust-toolchain.toml).
The scripts do not install system libraries. For an application next to a local
checkout, use a path dependency until the crate is on crates.io:

```toml
[dependencies]
pipit-engine = { path = "../pipit-engine/crates/pipit-engine" }
```

For the commands in these guides, run from the repository root. Keep build
output in the checkout and route audio to the dummy driver in every shell:

```sh
unset CARGO_TARGET_DIR
export SDL_AUDIO_DRIVER=dummy
cargo run --locked -p pipit-engine --example minimal
```

In PowerShell use `Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue`
and `$env:SDL_AUDIO_DRIVER = 'dummy'`. The default example only prints a position.
For rendering, start with `gpu` to use a device supplied by the host. Select
`wgpu` for offscreen rendering without SDL linking, `wgpu-native` for a hosted
window, or `native` for SDL graphics. See [shader setup](shaders.md) before
running [Metal parity](rendering.md#metal-parity).
See [CONTRIBUTING.md](../CONTRIBUTING.md) for feedback channels.
