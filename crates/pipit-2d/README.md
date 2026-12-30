# pipit-2d

默认仅依赖 `bytemuck`，提供纯 Rust 相机、精灵批处理和离线 Slang 源码，不创建窗口、设备或调度器。`pipit_2d::native` 在所有特性组合下可用。

## 原生场景

```rust
use pipit_2d::native::*;

let size = [1280, 720];
let viewport = Viewport::full(size);
let area = Area { origin: [0., 0.], size: [640., 360.] };
let camera = Camera2d::new(size, viewport, area, [0., 0.], 1.,
                           LoadOp::Clear([0., 0., 0., 1.])).unwrap();
let mut scene = Scene2dBatcher::with_capacity(256);
let sprites = [Sprite2d {
    instance: QuadInstance { size: [32., 48.], radius: 4., ..Default::default() }
        .with_tint([1., 0.5, 0., 0.8]),
    ..Default::default()
}];
let frame = scene.prepare(&camera, &sprites).unwrap();
assert_eq!(frame.upload().unwrap().len(), 80);
```

- `area` 是逻辑屏幕矩形，`viewport` 和 `scissor` 是物理目标像素矩形。坐标左上为原点，右、下边界不含；世界坐标 Y 向上，位置对应视口中心，缩放为逻辑单位/世界单位。`screen_to_world` / `physical_to_world` 和反向方法按相机视口换算，裁剪不改变投影。目标每轴 1–16384。子视口会重新映射整个投影，只想裁剪时用 `scissor`。
- 一台相机对应一次颜色 pass，`Clear` 清整个附件，`Load` 要求附件已初始化。按 `(layer, z, 输入序号)` 升序绘制，只合并相邻且纹理槽、混合、视口、有效裁剪相同的实例。完全裁掉不发射；非法输入返回原始索引，不覆盖前一帧。`Opaque` 直接覆盖，透明内容和圆角通常用 `Premultiplied`。
- 每个持久实例缓冲配一个 `Scene2dBatcher`。输入未变仅线性比较，不排序、重建或请求上传。`upload()` 只返回需要写入的活动前缀；新缓冲首次写入须完整初始化（可按活动长度创建，或由宿主补齐）。上传跳过、失败或缓冲丢失须调 `invalidate_upload()`。`dirty` 仅指实例字节，不替宿主判断纹理更新、清屏、Uniform 推送或是否重绘。

### 层级、颜色与后端资源

- `native::hierarchy::SceneGraph` 以图内代次 ID 连接节点。先改局部变换、显隐和父子关系，再 `propagate()` 获取最新全局值；返回重算节点数，干净帧返回 0。`with_capacity` 预留传播栈。隐藏向下继承，显式 `Visible` 可覆盖隐藏祖先，逐相机剔除另用 `ViewVisibility`。递归销毁按先父后子、同级插入顺序返回旧 ID。
- `native::transform` 先缩放再逆时针旋转、平移，深度相加。父级非等比缩放与子级旋转可能引入剪切，`GlobalTransform2d` 保留完整矩阵，此时 `decompose()` 返回 `None`，不可逆时 `inverse_transform_point()` 返回 `None`。
- `native::color::Color` 用 IEC sRGB 曲线转换 RGB，在线性空间插值。向 `QuadInstance::with_tint` 传 `to_linear_array()`，直接写 `QuadInstance::color` 才传 `premultiplied()`，避免重复预乘。
- `native::resources` 提供纹理、材质和网格表。`TextureRegistry` 的像素按行紧密排列，`update_rect` 合并脏区；发起上传时 `begin_upload`，实际完成后以原票据 `finish_upload`。旧代次和已被编辑的版本不能清除脏区。`ReleaseAfterUpload` 释放 CPU 副本，再次编辑须先 `update` 全图。`CaptureQueue` 按入队顺序提交，读回可乱序完成；交给 `complete` 前须去除行填充，保留请求代次和尺寸。用 `remove` 取结果或取消，晚到的回读不会命中新请求。

## 离线着色器 ABI

`shaders/` 与 `native::shaders` 提供同一组源码。`common.slang` 定义连续 `float4`，Rust 对应 `#[repr(C, align(16))]`、`Pod + Zeroable`，尺寸、对齐和字段偏移编译期断言。整数按原始位写入，不能数值转为浮点。

| 结构 | 字节 | 从偏移 0 起每 16 字节一组 |
| --- | ---: | --- |
| `QuadInstance` | 80 | 位置/尺寸；锚点/弧度/圆角；UV 两端；线性预乘 RGBA；纹理槽/模式/保留×2 |
| `QuadUniform` | 80 | 正交矩阵四列；首实例索引/世界单位像素宽度/保留×2 |
| `PresentUniform` | 16 | 灰度权重/亮度/暗角/输出编码开关 |

`quad_vertex` 绑定只读实例流（set 0）和 `batch.uniform(&frame.camera)`（set 1），均为 binding 0。无顶点缓冲，三角列表，每批 `draw_primitives(6, batch.count, 0)`。`quad_fragment` 由宿主按 `texture_slot` 在 set 2 绑定一个组合采样器；模式互斥：0 非预乘 RGBA 纹理、1 预乘纹理、2 红通道遮罩、4 纯色（仍须绑定有效纹理）。`fullscreen` 画三个顶点；`present` 以相同尺寸读取 set 2 的纹理，set 3 接收调色参数，硬件 sRGB 目标不要重复编码。

在含 `pipit-shaderc` 的工作区，下面四个入口分别烘焙和回读。普通 Rust 测试无需 Slang 工具链。

```sh
out=$(mktemp -d)
src=crates/pipit-2d/shaders
compiler=target/debug/pipit-shaderc
"$compiler" compile vertex quad_vertex "$src/vertex.slang" "$out/vertex.pshd" --msl
"$compiler" compile fragment quad_fragment "$src/quad.slang" "$out/quad.pshd" --msl
"$compiler" compile vertex fullscreen "$src/present.slang" "$out/fullscreen.pshd" --msl
"$compiler" compile fragment present "$src/present.slang" "$out/present.pshd" --msl
for file in "$out"/*.pshd; do "$compiler" check "$file" || exit 1; done
```

## 原生 SDL3 提交

`sdl` 只打开 `pipit-sdl` 的 `gpu` 和 `window`，不选择兼容层。用 `GraphicsDevice::with` 在主线程创建会话。`native::sdl::Submitter::new` 接收两对宿主核对过 ABI 的 PSHD：`quad_vertex` / `quad_fragment` 与 `fullscreen` / `storeEncoded`。后者只有片元阶段的组合采样器 0。`register` 为其他程序登记非零键与紧排顶点属性。`kernel` 登记存储缓冲计算程序。

每次 `submit` 接收一个 `FrameCommand` 切片，返回一张 `RenderReceipt`：

1. 可选的 `UploadTexture`、`UploadBuffer` 和 `Compute`。采样器引用的注册表纹理自动上传并去重，显式上传适用于预热。`TextureFormat::byte_len` 检查整图大小；BC7/ASTC 每个不完整边块仍占 16 字节。`Submitter::texture` 按设备支持情况惰性调用宿主提供的 RGBA8 回退。非压缩纹理只补传脏矩形，压缩纹理支持 CPU 块补丁、整图上传。仅成功提交才确认上传并按策略释放 CPU 副本。
2. 可选的一对 `Begin(view)`、`Resolve`。中间可穿插一个 `Quads` 实例流及任意多个 `Mesh` 和 `Custom`，严格按顺序执行。每个相机保留自己的已提交实例副本，未提交的 CPU 准备不会污染缓存。`UniformArena` 以 16 字节对齐存放当帧 `Pod`，范围只在本次 `clear` 前有效。按 PSHD 顺序给出顶点/片元 `Binding`；`Projection(0)` 提供 64 字节列主序矩阵。只读存储绑定须覆盖整个缓冲，索引流须提供同长度的 CPU 镜像。自定义着色器负责按合成空间输出颜色。
3. 可选的 `Capture(id)`，按 `captures` 入队顺序提交前缀；最后可 `Present(camera_id)`，须传 `claim_window` 得到的窗口。SDL 的交换链只写，主图抓取呈现前的 RGBA8 源，`SDL_BlitGPUTexture` 按交换链目标格式转换通道（含 BGRA），不从 drawable 下载。`CaptureQueue::region` 的请求尺寸是全图尺寸，结果尺寸是裁剪尺寸；`buffer` 的偏移与长度均为字节。

`CameraKey::WINDOW` 在 UNORM 上混合编码值。`OFFSCREEN` 和 `perspective` 同样混合，再用 `storeEncoded` 抵消 sRGB 附件写入转换，保留可采样的 sRGB 字节；Metal 禁止把这两种格式直接互拷。`LINEAR` 直接在 sRGB 附件上做线性混合。着色器按目的相机的 `encodes_srgb()` 决定是否编码非预乘 RGB，Alpha 永不编码。

内建四边形自动识别 `ImageSource::Target`。自定义绘制可用 `Submitter::image_sample(source)` 查询当前代次的 `ImageSample`。共用 `quad_vertex` 时将 `dst.key.quad_mode(sample)` 写入 `QuadUniform::reserved[0]`（位 0 为目的编码，位 1–2 为来源），`reserved[1]` 表示是否输出非预乘色。片元用 `filtered_target(atlas, uv, i.outputMode.x >> 1)` 读取目标，得到线性预乘色。编码域预乘的源须逐纹素恢复编码值、反预乘、解码并线性预乘后再插值。`ImageSample::Texture` 由材质解释；可通过 `create_sampled` 独立指定源纹理的存储格式与采样解码。

`CameraKey::perspective` 用右手 -Z、弧度垂直视角、4× MSAA 和反向深度，深度清零、GreaterEqual，仅 `Opaque` 写入。四边形使用正交视图，透视视图用网格或自定义绘制。

目标按相机隔离，尺寸、格式、采样数、深度或合成空间改变需递增 `generation` 并先清屏。`Load` 保留颜色与深度，采样/读回只见单采样结果。`release_target` 后旧附件随栅栏回收；`msaa_attachments` 包括尚未回收的多采样颜色附件。重建或释放后迟到的请求为 `Stale`，`cancel` 为 `Cancelled`。

`submission()` 是设备局部序号（空闲为零），只能由签发回执的提交器轮询。`recover()` 仅恢复队列；不确定写入的目标须 `Clear` 重绘，宿主缓冲须整段重传。

`submitted` 包含仅上传和仅下载；`view_submitted` / `camera_id` 指实际提交的相机；`presented` 指已获取并提交交换链，不表示屏幕扫描结束。`poll_gpu(&mut receipt, false)` 只更新 GPU 完成状态与回收计数。**每张有捕获的回执都要保留并调用 `poll`**，非阻塞轮询至 `gpu_completed`，或传 `true` 等待。`poll` 才会映射有效请求、更新 `completed_captures`；从 `captures.remove(id)` 取结果。录制失败不提交，仍排队的请求可重试。`presentation_failed` 单独报告后续呈现错误，不丢失此前的场景回执。

Apple Silicon 实测（安装 SDL3、Slang、SPIRV-Tools 和 SPIRV-Cross 后，从工作区根目录运行）：

```sh
export SDL3_INCLUDE_DIR="$(brew --prefix sdl3)/include" SDL3_LIB_DIR="$(brew --prefix sdl3)/lib"
cargo build --locked -p pipit-shaderc
out=target/probe
mkdir -p "$out"
src=crates/pipit-2d
compile() {
    target/debug/pipit-shaderc compile "$1" "$2" "$src/$3.slang" "$out/$2.pshd" --msl
}
compile vertex quad_vertex shaders/vertex
compile fragment quad_fragment shaders/quad
compile vertex projectMesh examples/probe/material
compile fragment painted examples/probe/material
compile vertex shadeVertex examples/probe/storage
compile fragment shadePixel examples/probe/storage
compile compute sequence examples/probe/compute
compile vertex fullscreen shaders/present
compile fragment storeEncoded shaders/present
MTL_DEBUG_LAYER=1 cargo run --locked --release -p pipit-2d --features sdl --example scene_metal -- target/probe
```

探针使用真实窗口和 Metal 设备，检查像素、计算写入的字节范围、栅栏、取消、失效、上传及呈现。分配统计只涵盖 Rust 提交线程，不包括 SDL/驱动内部内存。

仅在故障测试的示例链接以下夹具，不改库或系统 SDL。预热四次提交后，模拟无栅栏提交、取消失败、宿主缓冲和纹理脏区写入失败：

```sh
cc -I"$SDL3_INCLUDE_DIR" -c crates/pipit-2d/examples/probe/faults.c -o target/probe/faults.o
cargo rustc --locked --release -p pipit-2d --features sdl --example scene_metal -- -C link-arg="$PWD/target/probe/faults.o"
for fault in submit cancel host patch; do
    SDL_AUDIO_DRIVER=dummy MTL_DEBUG_LAYER=1 PIPIT_PROBE_FAULT=$fault target/release/examples/scene_metal target/probe || exit 1
done
```

## 验证

```sh
cargo test --locked -p pipit-2d --no-default-features
cargo test --locked -p pipit-2d --features sdl --test metal -- --ignored
```

纯模型的批次顺序和分配测试不能替代设备读回。`native/sdl` 持有提交器；实例和两个 uniform 的大小分别为 80、80、16 字节。

## License

Licensed under [MITNC-1.0](LICENSE).
