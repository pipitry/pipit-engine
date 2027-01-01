# Pipit Engine

[English](https://github.com/pipitry/pipit-engine/blob/main/README.md) | 简体中文

[![crates.io](https://img.shields.io/crates/v/pipit-engine.svg)](https://crates.io/crates/pipit-engine)
[![docs.rs](https://docs.rs/pipit-engine/badge.svg)](https://docs.rs/pipit-engine)
[![CI](https://github.com/pipitry/pipit-engine/actions/workflows/ci.yml/badge.svg)](https://github.com/pipitry/pipit-engine/actions/workflows/ci.yml)
[![License: MITNC-1.0](https://img.shields.io/badge/license-MITNC--1.0-blue.svg)](LICENSE)

## Pipit 是什么？

Pipit 是一款轻量的 Rust 2D 游戏引擎。确定性模拟无需窗口即可运行；需要画面或声音时，宿主可选 SDL3 GPU 或 wgpu，并独立接入 SDL 窗口与音频。Pipit 使用 Kani 对部分核心不变量以及核心、扩展和门面之间的依赖规则进行形式化验证。

## 主要特性

- **由宿主控制时间。** 向 60 Hz 调度器传入时间戳，客户端、回放工具和无头测试可以共用同一套游戏逻辑。
- **用 Rust 准备帧数据。** 精灵批处理、UI 裁剪和 PCM 混音都能脱离设备运行。着色器离线编译，两个图形后端使用相同的提交接口。
- **声明式界面。** 组合模板、类 CSS 样式表、保留式控件与字形图集，构建游戏界面。
- **按需选用扩展。** 定点物理、粒子和存档可独立接入。你也可以为 QuickJS 打包 ES 模块，并指定 Mod 可调用的服务。

## 架构

箭头表示向上层提供接口。门面可以直接使用核心，核心不依赖扩展。命令行工具只用于离线构建，不进入游戏运行时。

```mermaid
flowchart LR
    C["核心 · 12 个包"] --> E["扩展 · 10 个包"]
    E --> F["门面 · pipit-engine"]
    C --> F
    C -->|pipit-pshd| T["CLI · pipit-shaderc"]
```

| 层级 | 包 | 职责 |
| --- | --- | --- |
| 门面 | [pipit-engine](https://crates.io/crates/pipit-engine) | 统一入口，按特性导出模块 |
| 核心 | [pipit-core](https://crates.io/crates/pipit-core) | 时钟、定点运算与渲染预算 |
| 核心 | [pipit-ecs](https://crates.io/crates/pipit-ecs) | 类型化组件表、世界与调度 |
| 核心 | [pipit-headless](https://crates.io/crates/pipit-headless) | 固定步长执行器与唤醒时限 |
| 核心 | [pipit-pshd](https://crates.io/crates/pipit-pshd) | 着色器包读取与校验 |
| 核心 | [pipit-wgpu](https://crates.io/crates/pipit-wgpu) | 基于 wgpu 的离屏绘制、计算与窗口呈现 |
| 核心 | [pipit-gpu](https://crates.io/crates/pipit-gpu) | 安全的跨后端图形与计算契约 |
| 核心 | [pipit-sdl](https://crates.io/crates/pipit-sdl) | SDL3 图形、计算、窗口与音频流 |
| 核心 | [pipit-window](https://crates.io/crates/pipit-window) | 输入快照、焦点与窗口策略 |
| 核心 | [pipit-2d](https://crates.io/crates/pipit-2d) | 相机、变换与精灵批处理 |
| 核心 | [pipit-flow](https://crates.io/crates/pipit-flow) | 类型化流程与有序事件分发 |
| 核心 | [pipit-playback](https://crates.io/crates/pipit-playback) | 动画事件与播放快照 |
| 核心 | [pipit-full](https://crates.io/crates/pipit-full) | 核心模拟与设备接口集成 |
| 扩展 | [pipit-ui](https://crates.io/crates/pipit-ui) | 保留式控件、布局与文本渲染 |
| 扩展 | [pipit-css](https://crates.io/crates/pipit-css) | 游戏样式表解析与级联 |
| 扩展 | [pipit-ui-macros](https://crates.io/crates/pipit-ui-macros) | 编译期 UI 模板 |
| 扩展 | [pipit-addressables](https://crates.io/crates/pipit-addressables) | 资源目录、图集与打包 |
| 扩展 | [pipit-audio](https://crates.io/crates/pipit-audio) | PCM 混音、总线与播放控制 |
| 扩展 | [pipit-particles](https://crates.io/crates/pipit-particles) | 带种子的粒子模拟与批处理 |
| 扩展 | [pipit-physics](https://crates.io/crates/pipit-physics) | 定点运动与扫掠 AABB 检测 |
| 扩展 | [pipit-save](https://crates.io/crates/pipit-save) | 版本化文档与可选 SQLite 存储 |
| 扩展 | [pipit-quickjs](https://crates.io/crates/pipit-quickjs) | ES 模块打包与可选 JavaScript 运行时 |
| 扩展 | [pipit-mod](https://crates.io/crates/pipit-mod) | Mod 加载顺序、注册表与服务权限 |
| 命令行 | [pipit-shaderc](https://crates.io/crates/pipit-shaderc) | 离线编译 Slang 并校验着色器包 |

## 快速开始

在游戏项目的 `Cargo.toml` 中添加门面包。0.1 发布前，请改用本地仓库中 `crates/pipit-engine` 的路径依赖。

```toml
[dependencies]
pipit-engine = "0.1"
```

把下面的代码放进 `src/main.rs`。模拟时间前进 50 毫秒，计数器更新三次，不触发绘制：

```rust
use pipit_engine::headless::{clock, ecs::Schedule, EngineRunner, WakeEvent, WakePolicy};
use std::time::Duration;

fn main() {
    let mut schedule = Schedule::<_, u32, ()>::new(["update"]).unwrap();
    schedule.add_system("update", "count", |score| {
        *score += 1;
        Ok(())
    }).unwrap();

    let mut game = EngineRunner::new(Duration::ZERO, 0, schedule);
    let frame = game.advance(
        clock::elapsed(3), WakePolicy::Reactive, WakeEvent::Idle, |_| unreachable!(),
    ).unwrap();
    assert_eq!((frame.ticks(), *game.world()), (3, 3));
}
```

运行 `cargo run` 即可。如果只需要时钟，可以单独依赖 `pipit-core = "0.1"`；只需要组件表和调度时，使用 `pipit-ecs = "0.1"`。需要完整的无头执行器时，选择 `pipit-headless`。

## 特性开关

`default = []`。两个组合特性都不会自动启用原生设备。启用 `mod` 后，请用 Rust 原始标识符 `pipit_engine::r#mod` 导入。

| 特性 | 作用 |
| --- | --- |
| `default` | `[]`：仅导出 `pipit_core`、`headless`、`pipit_2d` 和 `sdl` 数据模型，不引入扩展或链接 SDL。 |
| `full-core` | 启用 `flow`、`ecs`、`window`、`playback`、`pshd` 和 `full`。 |
| `full-extensions` | 启用 `ui`、`audio`、`physics`、`particles`、`save`、`addressables`、`quickjs` 和 `mod`。 |
| `gpu` | 导出 `pipit_gpu` 和通用 2D 提交器，并向已选的 `ui`、`particles`、`full` 转发 GPU 特性，不选择驱动。 |
| `wgpu` | 在 `gpu` 上增加 `pipit_wgpu`，离屏渲染与计算无需链接 SDL。 |
| `wgpu-native` | 在 `wgpu` 上增加 SDL 窗口和音频，向已选的 `window`、`audio`、`full` 转发，不启用 SDL GPU。 |
| `native` | 启用 `gpu`、`pipit-sdl/full` 和 `pipit-2d/sdl`；仅为已选的 `window`、`full`、`ui`、`audio`、`particles` 转发 SDL 支持。 |
| `flow` | 类型化流程与事件分发。 |
| `ecs` | 直接导出 `ecs`（默认也可用 `headless::ecs`）。 |
| `window` | 窗口状态与输入策略。 |
| `playback` | 动画事件与快照。 |
| `pshd` | 着色器包读取。 |
| `full` | 导出核心集成包 `pipit-full`，不含扩展。 |
| `ui` | 保留式 UI、样式表与模板宏。 |
| `audio` | PCM 混音与播放控制。 |
| `physics` | 定点运动与碰撞检测。 |
| `particles` | 粒子模拟与批处理。 |
| `save` | 存档协议，不含 SQLite 存储。 |
| `addressables` | 资源目录与包读取。 |
| `quickjs` | 模块包类型，不启动或引入 JavaScript 虚拟机。 |
| `mod` | Mod 契约，路径为 `pipit_engine::r#mod`。 |
| `ui-sdl` | `ui` 加 SDL GPU 提交。 |
| `audio-sdl` | `audio` 加 SDL 音频输出。 |
| `particles-sdl` | `particles` 加 SDL GPU 渲染。 |

如需执行 JavaScript、使用 SQLite 或接入 SDL3_ttf，请在直接依赖中分别启用 `pipit-quickjs/runtime`、`pipit-save/storage` 或 `pipit-ui/ttf`。

## 原生依赖与本地环境

默认构建与 `wgpu` 离屏模式无需链接 SDL。`native` 和 [wgpu-native 窗口示例](crates/pipit-engine/examples/wgpu_window.rs) 需要 SDL3 头文件与库。`native,wgpu` 可同时编译两个图形后端。仅 `pipit-ui/ttf` 还需要 SDL3_ttf。

从源码构建时，请安装 rustup 和 C/C++ 编译器，再运行 [`./scripts/setup.sh`](scripts/setup.sh) 或 [`./scripts/setup.ps1`](scripts/setup.ps1)。脚本使用仓库锁定的工具链。详见[原生环境配置](docs/native.md)和[开发指南索引](docs/README.md)。

## 外部 PR 与反馈

**当前阶段暂不接受外部 PR（欢迎通过 GitHub Issue 反馈问题与建议）。**

请在 [GitHub Issues](https://github.com/pipitry/pipit-engine/issues) 报告缺陷、提出使用疑问或建议。提交前请参阅[反馈指南](CONTRIBUTING.md)。

## 许可

Pipit 采用 [**MITNC-1.0 (MIT + NO CLAUDE License)**](LICENSE)。这是一份自定义的源码可用（Source-Available）许可，不是经 OSI 认证的开源许可证。
