# pipit-particles

Pipit 官方 2D 粒子插件。提供确定性粒子容器与无头发射仿真、ECS 生命周期插件以及可选的 `pipit-2d` 直接 GPU 渲染，不依赖任何游戏业务 crate。

## 编译能力

| Feature | 包含模块与接口 | 依赖边界 |
| --- | --- | --- |
| 默认或 `--no-default-features` | 容器、`Simulation`、`evaluate`、`ParticleClocks`、`ColorLut`、`ParticleBatchEmitter`、`ParticleGpuInstance` | 仅依赖 `serde`、`serde_json`、`image`（PNG）、`bytemuck`；含测试均无 Bevy、`pipit-2d`、`wgpu` 或 `winit` |
| `sdl` | `sdl::Shaders`、`sdl::Renderer` 与 `sdl::View` | 仅额外启用 `pipit-sdl/gpu`，不启用 Bevy、`pipit-2d` 或 `wgpu` |

直接依赖本包，纯模型和 `sdl` 分开验证。

## 快速开始

### 独立无头仿真

```rust
use image::{ImageEncoder, codecs::png::PngEncoder};
use pipit_particles::{
    BlendMode, EffectDescription, Emitter, Initializer, InstanceState, ParticleEffect, Simulation,
    SpawnShape,
};
use std::sync::Arc;

let mut png = Vec::new();
PngEncoder::new(&mut png)
    .write_image(&[255; 4], 1, 1, image::ExtendedColorType::Rgba8)
    .unwrap();

let effect = Arc::new(
    ParticleEffect::new(
        EffectDescription {
            version: 1,
            id: "spark".into(),
            bounds: [-64.0, -64.0, 128.0, 128.0],
            pixels_per_unit: 100.0,
            duration: 1.0,
            linear: false,
            emitters: vec![Emitter {
                name: "main".into(),
                texture: 0,
                local_coords: false,
                transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                draw_order: 0,
                quad_scale: [1.0; 2],
                capacity: 4,
                start_delay: 0.0,
                one_shot: true,
                cycle: 1.0,
                explosiveness: 1.0,
                blend: BlendMode::Normal,
                scale_curve: vec![1.0, 0.0],
                color_curve: vec![[1.0; 4]; 2],
                fade: [0.0, 1.0],
                stretch: [0.0, 0.0, 1.0],
                initializer: Initializer::Standard {
                    shape: SpawnShape::Point,
                    direction: [0.0, -1.0],
                    spread: 0.5,
                    speed: [40.0, 80.0],
                    lifetime: [0.5, 1.0],
                    gravity: [0.0, 120.0],
                    linear_accel: [0.0; 2],
                    angle: [0.0; 2],
                    angular_velocity: [0.0; 2],
                    scale: [1.0; 2],
                    texture_size: [8.0, 8.0],
                    color: [1.0; 4],
                },
            }],
        },
        vec![png],
    )
    .unwrap(),
);

let mut sim = Simulation::new(effect, 42, vec![], [0.0, 0.0]).unwrap();
sim.advance(0.25, [0.0, 0.0]).unwrap();
assert_eq!(sim.state, InstanceState::Playing);
assert_eq!(sim.snapshot().len(), 4);

use pipit_particles::{ParticleBatchEmitter, ParticleClockId, ParticleClocks};
let mut stream = ParticleBatchEmitter::new(sim, ParticleClockId::Game, 4).unwrap();
stream.set_texture_frame(0, 7, [0.0, 0.0, 0.5, 0.5]).unwrap();
let clocks = ParticleClocks { game_dt: 0.0, preview_dt: 0.1 };
let first = stream.emit_instances(&clocks, [0.0; 2]).unwrap();
assert_eq!(first.batches[0].texture_slot, 7);
assert_eq!(first.bytes().len(), 4 * 64);
assert!(first.dirty);
let paused = stream.emit_instances(&clocks, [0.0; 2]).unwrap();
assert_eq!(paused.evaluated, 0);
assert!(!paused.dirty);
```

## 纯 Rust 实例流

每个 `ParticleBatchEmitter` 持有一份 `Simulation`，按 `Game` 或 `Preview` 选择共享时钟的增量。
构造时检查总槽数 ≤ 调用者预算 ≤ 1,000,000，超限返回错误，不截断。按实际槽数和发射器数预留实例和批次，
按 `(draw_order, 原序号)` 排序；只合并相邻且图集槽、混合模式和仿射基一致的绘制。纹理槽默认等于资源内索引，UV 默认整图。

- `ParticleEffect::color_luts()` 首次使用时按发射器烘焙，跨实例共享。常量曲线只存一个精确颜色，
  变化曲线保留全部时间节点，按通道峰值量化为每点 4 字节（原 16），线性插值的量化误差至多为该通道峰值的 1/510（另计浮点舍入）。
  先采样，再乘初始色、应用淡入淡出，最后预乘。原始曲线仍用于序列化、快照和可选网格路径。
- `emit_instances` 不调用 `snapshot()`。首次生成后，时钟为零且输入不变时跳过模拟和实例求值；
  移动局部锚点或修改图集会使缓存失效。静止、恒色、恒尺寸的粒子即使时钟推进也可复用，出生或到期时重新检查。
- `ParticleFrame` 借用内部切片。`dirty` 只表示相对上次成功发射需要上传新的实例字节，**始终使用本帧批次**，
  即使只是缩短绘制范围或清空。上传失败、设备重建或首次绑定新缓冲时，宿主须自行重传。无分配保证仅覆盖构造后正常步进与发射，不包括错误、快照和后端调用。

### 离线 Slang 接口

`shaders/particle.slang` 供离线编译，不在构建脚本或运行时调用工具。实例是 `repr(C, align(16))` 的 64 字节记录，
可直接上传 `frame.bytes()`。四个连续 `float4` 满足 `pipit-shaderc` 的存储布局要求。

| 字节偏移 | Slang 字段 | Rust 内容 |
| --- | --- | --- |
| 0 / 8 | `position_scale` | 世界中心 XY / 旋转前宽高 |
| 16 | `uv` | 归一化 `[u0,v0,u1,v1]` |
| 32 | `rgba` | 作者空间预乘 RGBA，保留线性 HDR |
| 48 / 52 / 56 / 60 | `rotation_tags` | 顺时针弧度 / 混合编号 / 纹理槽 / 线性色标志；后三项为 `u32` 位模式 |

顶点入口 `particle_vertex` 读取 set 0 binding 0 的实例缓冲和 set 1 binding 0 的 48 字节常量
`batch.vertex_uniform([scale_x, scale_y, offset_x, offset_y])`。无顶点流，三角形列表，
每批从零绘制 6 个顶点、`batch.instances.len()` 个实例，首实例偏移已写入常量。片元入口 `particle_fragment`
在 set 2 binding 0 绑定该批次的 `Sampler2D`（非预乘 sRGB 字节，采样器不自动解码），输出线性预乘色。
`sdl` 按 `Normal / Add / Subtract / Multiply`（0–3）选择预乘源覆盖、加、反减、逐通道乘管线；不替换旧网格材质。

### 原生 GPU 弹道

`shaders/ballistic.slang` 的 `ballistic_vertex` / `ballistic_fragment` 由 `sdl::BallisticShaders::parse` 独立检查 ABI。
调用 `simulation.advance(clocks.delta(clock_id), anchor)` 后用 `simulation.ballistic_draw(index, world_to_clip, encoded)` 取得单发射器；
已有 `ParticleBatchEmitter` 可用 `ballistic_draws` 按绘制顺序提取整图粒子，不使用 CPU 求值的 `ParticleFrame`。
每槽 6 个顶点，实例数为发射器容量。未出生和已过期的槽在 GPU 上裁掉。

- 顶点 set 0 的两个只读缓冲：binding 0 为 `ParticleSeed`（96 字节），binding 1 为 `ballistic::CurveSample`（16 字节）。同一仿真实例和发射器仅在 `revision` 变化时更新出生记录；曲线随资源共享。首次使用、切换来源或设备恢复后完整上传。
- 顶点 set 1 binding 0 每帧推送 `ballistic::Params`（96 字节）：时钟、当前锚点、发射器属性和正交投影。局部粒子跟随当前锚点，世界粒子使用出生记录的锚点。
- 片元 set 2 binding 0 绑定与原生实例流相同的非预乘 `Rgba8Unorm` 纹理；`encoded` 指目标在 sRGB 编码域混合。乘法混合不预乘，其余模式在输出前预乘。
- `SDL_AUDIO_DRIVER=dummy cargo test --locked -p pipit-particles --features sdl --test metal -- --ignored --nocapture` 验证三载荷、Metal 两帧零存储上传及全图像素（需 DXC 和 dxv）。

### SDL 原生绘制

从可信 PSHD 字节构造 `sdl::Shaders::parse(vertex, fragment)`，以 `program()` 启动 `GraphicsDevice`。
用 `with_renderer` 包住帧循环，按图集槽号顺序传入 `ParticleTexture`，原样上传到线性 `Rgba8Unorm`，
并预留实例上限。每帧 `submit` 接收 `emit_instances` 的输出和单采样 RGBA8 Unorm 目标 `View`。
按提交顺序逐批绘制，仅首批执行指定的 Load/Clear；空帧返回 Idle，不清屏。
首次上传和失败重试需要完整初始化，传输池须能容纳容量 × 64 字节或单张图集（取较大者）。
后续按已提交的有效前缀比较，不将 `dirty=false` 当作传输成功；静止时仍可绘制但不上传实例。

在工作区根目录运行 Metal 实机测试（需要 SDL3、Slang 和 SPIR-V 工具）：

```sh
unset CARGO_TARGET_DIR
cargo build --locked -p pipit-shaderc
out=$(mktemp -d)
for stage in vertex fragment; do
  target/debug/pipit-shaderc compile "$stage" "particle_$stage" \
    extensions/pipit-particles/shaders/particle.slang "$out/particle_$stage.pshd" --msl
done
cargo run --locked --release -p pipit-particles --features sdl --example particle_metal -- "$out"
```

示例核对四种混合、图集与首实例偏移、HDR、拉伸、旋转、移动锚点、出生与消失、失败重试与静止帧。
2000 粒子 × 256 帧的计量包含模拟、发射与原生提交，只计预热后提交线程 Rust 堆，不计 SDL 或驱动内存。

## 容器与渲染契约

- `ParticleEffect::to_bytes` 与 `from_bytes` 只读写 `PIPPFX01`，包含 JSON 元数据与原始 8-bit PNG 字节。`ParticleEffectLoader` 只登记 `.pfx`。升级后须重新编译。
- 挂载 `ParticlePipelineWarmup` 后自动为 `Normal`、`Add`、`Subtract`、`Multiply` 四种混合模式生成零片元占位网格以提前编译渲染管线。

## 验证

```sh
cargo test --locked -p pipit-particles --no-default-features
cargo test --locked -p pipit-particles --features sdl
cargo tree --locked -p pipit-particles --no-default-features --edges normal,build,dev
cargo test --locked --release -p pipit-particles --no-default-features --test contracts steady_state -- --nocapture
# 仅离线反射验收需要 PATH 中的 slangc、spirv-val、spirv-cross：
cargo test --locked -p pipit-particles --no-default-features --test shader -- --include-ignored
```

## License

Licensed under [MITNC-1.0](LICENSE).
