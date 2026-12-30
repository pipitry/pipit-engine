# pipit-sdl

默认只构建纯 Rust：`Kernel`、图形契约与 ABI 校验、`audio` 混音和推流控制、`window` 事件归约、`platform` 路径校验与平台错误。
不编译 C、不链接 SDL。三个正交特性 `gpu`、`audio`、`window` 分别启用图形与离屏计算、
播放流、单窗口与事件泵及原生平台接口；`full` 同时开启三者。原生接口对照 SDL 3.4.22。

视频和音频所有者均在 SDL 主线程创建和释放，不能跨线程。离屏与窗口共享视频计数，
播放流单独计音频。每个子系统仅首个本地所有者调用 `SDL_InitSubSystem`，最后一个
在销毁子资源后成对 `SDL_QuitSubSystem`，不消费宿主已有引用。库不调用 `SDL_Quit`；
宿主只能在所有会话结束后全局退出。

Apple 平台还要求 Darwin 进程主线程。Android 的 `SDLActivity` 先在 Java UI 线程调用
`SDL_SetMainReady`，实际入口在 `SDLThread`。仅当没有任何事件子系统和本地所有者时，
允许后者首次初始化视频或音频；此后以 SDL 的视频/事件线程为准，直到最后一个引用退出。
Android 窗口在 Surface 切换期间若无法得到有效显示比例，临时报告 `1.0`，
不伪造像素尺寸。宿主应跳过零尺寸帧并继续泵送事件。

## 文件与 Android 平台

`platform::validate_relative_path` 在路径规范化前检查 UTF-8 相对键。只用 `/` 分段，
不接受绝对路径、空段、`.`、`..`、反斜杠、冒号、空字符或末尾有点或空格的段。
所有平台均拒绝 DOS 设备名（`CON`、`CONIN$`、`CONOUT$`、`PRN`、`AUX`、`NUL`、
`COM1`–`COM9`、`LPT1`–`LPT9`），包括大小写、扩展名、扩展名前空格和上标 `¹²³` 变体，
如 `dir/NUL .bin` 和 `com¹.tar.gz`。
这是词法检查，不隔离符号链接；宿主须信任目录内容。

启用 `window` 后，`platform::open_asset` 只接收上述相对键，`platform::open_read`
还允许受信的本地绝对文件名。两者都用 `SDL_IOFromFile` 的 `rb` 模式，不需要创建窗口。
桌面相对当前目录打开；Android **先查应用内部存储，再回退到 APK assets**，同名文件会遮住包内数据。
APK 中适合随机读的文件应按 Stored 打包。Android 查询和打开操作须在 SDLActivity 完成 JNI 初始化后进行。

`platform::IoReader` 实现 `Read + Seek + Send`，不是 `Sync`。每次打开一个独立游标，
可以移动到工作线程；不要同时操作同一条流。打开时取得 `len()`，文件在读取期间须保持不变。
只接受 `0..=i64::MAX` 的目标位置；溢出或负位置返回 `InvalidInput` 且不移动游标。
`SDL_IO_STATUS_NOT_READY` 映射为 `WouldBlock`。部分读遇错先返回已有字节，下一次非空读
报告原错误；空缓冲读取和定位都不清除它，即使定位到末尾以外也先报错再返回 EOF。销毁时关闭流。

```rust
# #[cfg(feature = "window")]
fn read_tail(path: &std::path::Path) -> std::io::Result<[u8; 4]> {
    use std::io::{Read, Seek, SeekFrom};
    let mut stream = pipit_sdl::platform::open_asset(path)?;
    stream.seek(SeekFrom::End(-4))?;
    let mut tail = [0; 4];
    stream.read_exact(&mut tail)?;
    Ok(tail)
}
```

`platform::android_internal_storage_path()` 返回应用私有文件目录的 `PathBuf` 副本；
非 Android 或未启用 `window` 返回 `PlatformError::Unsupported`。启用 `window` 的应用在
**最终 `cdylib`** 根模块调用一次 `pipit_sdl::android_main!(run);`，其中 `run: fn() -> i32`。
让 [SDLActivity](https://github.com/libsdl-org/SDL/blob/release-3.4.22/docs/README-android.md)
加载该库，按默认名称查找 `SDL_main`，由 SDL 经 `SDL_RunApp` 调用。无需再定义 C 入口或调用
`SDL_SetMainReady`。库本身不提供入口；该宏在桌面不生成符号。
Android 上 `platform::android_startup_stage` 标记 SDLThread 当前阶段，只应传非敏感静态标签。
入口捕获的 Rust panic 和显式 `platform::report_android_error` 共用 `Pipit` 错误日志，
并尝试在私有文件目录覆盖 `last-error.log`。文件只记录类别、阶段和预定义的故障摘要。
`frame_and_present` 在首次成功呈现提交前记录一次交换链获取错误，暂时没有 drawable 不算失败。

Android GPU 使用 Vulkan 1.1（SPIR-V 1.3），不要求各向异性采样、用户裁剪距离、
深度钳制或非零首实例的间接绘制。光栅管线使用深度裁剪，着色器不能依赖这些可选能力。

## 音频

`Mixer<N>` 直接借用 48 kHz 双声道 `f32` PCM，不解码、不申请新槽位。偏移、游标和
队列水位均按**输入帧**计。暂停和零线性增益保留游标；恢复只影响尚未提交的部分。
混音后按通道限幅，忽略非有限输入，最后一块只提交有效前缀。播完或 `retire` 即释放
槽位，旧 `VoiceId` 不会指向新声音。宿主保留样本直到借用结束。

```rust
use pipit_sdl::audio::{BLOCK, Mixer, Volume};
let pcm = [[0.25, -0.25]; 4];
let mut mixer = Mixer::<2>::default();
let id = mixer.play(&pcm, 1, Volume::UNITY, true).unwrap();
mixer.set_paused(id, false).unwrap();
let mut block = [[0.; 2]; BLOCK];
assert_eq!(mixer.mix(&mut block), 3);
assert_eq!(mixer.live(), 0);
```

`Pump::new(queue)` 注入独占 `Queue`；启用 `audio` 后可直接用 `Pump::open()?` 创建
默认播放设备流。宿主调用 `tick(&mut mixer)`，每次最多一块。返回正数时可继续预填，
返回 0 后让出执行权。只要 `mixer.playing()` 或非 Idle 就继续定时驱动；不要只看槽数。
自定义生产者实现 `BlockSource` 后调用 `tick_source`，共享同一套背压与恢复逻辑；
`preview` 只预览，只有收到 `advance` 才能推进声部游标。

| 状态 | 约束与转移 |
| --- | --- |
| `Discard` | 新建、重开或操作出错，禁止信任旧水位。先暂停、清队列，再按需求启动；无需求可直接停在空闲态。`discard()` 可立即丢弃积压，`reopen()` 替换设备。 |
| `Stream` | 水位 ≤512 才能写最多 256 帧，上界 768。写入成功再恢复设备、提交游标；背压不消耗片段。无需求时 flush 一次转 `Drain`。 |
| `Drain` | 仍运行，输入队列归零后暂停转 `Idle`；背压时保持 `Drain`，成功写入新样本才回 `Stream`。不等待扬声器实际出声。 |
| `Idle` | 空队列且暂停，无需求时不触碰设备。遇到完全无声或相消的 PCM 块，每次最多跳过一块，不补静音、不忙等；不提供样本级静音计时。 |

失败会返回错误并进入 `Discard`，重试先清除不确定的数据。已成功提交的帧不会倒带。
永不消费的设备需要宿主重开或丢弃。销毁 `SDL_AudioStream` 同时关闭逻辑设备；
直接丢弃所有者不等待尾音，需保留尾音时应先驱动到 `Idle`。

## 窗口与输入

`WindowState::reduce` 拒绝 `device == TOUCH_MOUSE_ID` 的移动、按键、滚轮，不唤醒；
保留普通鼠标、笔和触点。按物理设备区分按键、鼠标按钮及触点，失焦、隐藏、最小化、
进入后台或关闭时清除按下态和组合输入。坐标分为窗口逻辑单位、像素尺寸与归一化触点。
文本提交、滚轮和相对移动从事件读取一次。`wake(animated)` 给出绘制、等待、遮挡节流、
后台暂停或关闭信号，不创建调度线程。绘制完成调用 `presented()`。

```rust
use pipit_sdl::window::{Event, Metrics, Wake, WindowState};
let size = Metrics { logical: [320, 200], pixels: [640, 400], scale: 2. };
let mut state = WindowState::new(size, true, false);
state.presented();
assert_eq!(state.wake(false), Wake::Wait);
state.reduce(&Event::Background(true));
assert_eq!(state.wake(true), Wake::Pause);
```

`window` 特性提供 `Window::new(title, [width, height], hidden)`、`metrics()`、
`set_ime`、非阻塞 `poll`。泵独占进程 SDL 事件队列，跳过不支持和其他窗口事件，
不可与别的 SDL 事件循环混用。建窗前用系统头比对事件标签、联合体和字段偏移。
轮询时在下一次调用前复制文本；`surface()` 仅预留独占借用接口，不导出裸指针，
组合 `gpu,window` 时通过 `GraphicsDevice::claim_window` 接入交换链。后台归约不替代移动系统要求的事件回调。

`Window::set_logical_size(&mut self, size: [i32; 2]) -> Result<(), Error>` 在主线程调用
`SDL_SetWindowSize`，单位是窗口内容区的逻辑宽高，不是物理像素。与建窗一样，两轴必须为
`1..=i32::MAX`；较宽整数请先用 `i32::try_from` 转换。非正值在调用 SDL 前拒绝，
SDL 返回 `false` 时立即复制 `SDL_GetError()` 到 `Error::Driver`。

成功只表示请求已发出，不会同步等待或伪造事件。窗口系统可能延后、限制或拒绝变更，
全屏或最大化时请求无效。用 `metrics()` 读取当前 `logical`、`pixels` 和 `scale`，
继续用 `poll()` 接收实际变化的 `Event::Resized` 和 `Event::PixelSize`；更新视口时
以实测像素为准，不要假定本帧一定生效。调整隐藏窗口不会显示它。无头环境仍需可用的
SDL 视频驱动；`SDL_VIDEO_DRIVER=dummy` 可验证窗口和事件，不能证明真实屏幕或 GPU 呈现。

## 2D 图形与交换链

`graphics::Program` 借用两个受信任的 `pipit_pshd::Shader`，每阶段分别传入逻辑入口和
**独立**的 `Layout`，不从包反推。`select` 同时检查阶段、入口、ABI 和格式交集。
以下是 `triangle.slang` 与 `tint.slang` 的契约：

```rust
use pipit_pshd::{Binding, Format, Kind, Layout, Shader, Stage};
use pipit_sdl::graphics::{Program, StageSpec, Rect, TextureKind};
fn validate(v: &Shader<'_>, f: &Shader<'_>) -> Result<(), Box<dyn std::error::Error>> {
    let vertex = Layout::new(Stage::Vertex, [0;3], vec![])?;
    let fragment = Layout::new(Stage::Fragment, [0;3], vec![
        Binding { kind: Kind::Sampler, slot: 0, bytes: 0 },
        Binding { kind: Kind::Uniform, slot: 0, bytes: 16 },
    ])?;
    Program {
        vertex: StageSpec { shader: v, entry: "position", layout: &vertex },
        fragment: StageSpec { shader: f, entry: "shade", layout: &fragment },
    }.select(&[Format::Msl])?;
    Ok(())
}
let patch = Rect { x: 2, y: 1, width: 3, height: 2 };
assert_eq!(patch.bytes([8,6], TextureKind::R8), Ok(6));
assert!(patch.validate([4,6]).is_err());
```

### 设备与绘制（`gpu`）

- 在 `GraphicsDevice::with(&program, transfer_bytes, |gpu| …)` 的回调内维护整个帧循环。
  设备只声明首个程序的公共格式，再与驱动求交。后续 `pipeline` 必须支持选定格式。
  每次会话生成独立的不变生命周期标记，不能混用两台设备、带出资源或跨线程。
  资源不可复制；上传、目标写入和计算输出均通过独占借用。
- `pipeline(&program, attributes, blend)` 使用三角形列表，单个 RGBA8 输出。
  按位置紧排一个顶点流（`Float2/3/4`、`Unorm8x4`、`Uint32`，至多 16 项），或空布局走顶点号。
  `Draw` 的两组 `Input` 各按 `Layout::bindings()` 排序；`Sampled` 传纹理与采样器对，
  `ReadTexture` 只接受 `Storage` 纹理，二者用途互斥。`ReadBuffer` 检查元素步长，
  `Uniform` 按连续 `float4` 精确匹配块长，单块不超过 16 KiB。着色器索引范围、
  阶段间接口、顶点格式语义仍由作者保证。依赖内建 ID 时从零绘制。
- `frame` 可交错上传和多个 `pass(&mut color, load, |p| …)`；每个 Pass 结束保存颜色。
  `Color` 首次用 `LoadOp::Clear(rgba)` 或整图上传初始化，之后 `blend_ready()` 允许
  `LoadOp::Load` 保留旧色，`sample_ready()` 允许其他 Pass 采样。通过借用和资源身份
  双重拒绝同一 Pass 读写反馈。`R8`、`Rgba8` 为纯采样，`Storage` 供无采样器读取。
  `viewport` 和 `scissor` 可在绘制之间多次设置，按左上原点像素计，拒绝空框、溢出、
  越界；纹理每边 1–16384，实际还受设备限制。Clear 清整张附件，不受裁剪影响。
- `draw_primitives(count, instances, first, &draw)` 与 `draw_indexed(count, instances,
  first, &indices, &draw)` 的 `first` 为顶点或索引序号。`Index16/32` 按本机字节序完整
  更新，按全缓冲最大索引保守检查顶点容量；顶点和存储缓冲先完整写入，再按 4/16 字节
  对齐更新子区间。`Blend::Straight` 与 `Premultiplied` 都做源覆盖，后者要求输入 RGB
  已乘 Alpha；`Opaque` 直接覆盖。`Add` / `Subtract` 对目标加上 / 减去 `(R, G, B, A²)`，
  `Multiply` 对 RGBA 逐通道相乘。`graphics::pshd` 提供构造独立 ABI 所需的类型。

### 提交、回滚与呈现

空 `frame` 返回 `Receipt::Idle`，不取命令、不等待、不上传；非空帧取得栅栏后才返回
`OffscreenSubmitted`，不等于呈现。图形队列最多两个在途命令，满时等最早的栅栏。
上传按紧排列写入，先整图后脏矩形，不隐式轮换。`GraphicsDevice::with_transfer_limits(&program,
baseline, max_bytes, run)` 接受 `1 ≤ baseline ≤ max_bytes ≤ 1 GiB`（字节）。`with` 和
`with_compute` 保持固定容量，两档均为 `transfer_bytes`。每帧按 512 字节对齐各切片起点，
总长含对齐不得超过 `max_bytes`。`TransferPool` 按需提供至多两套基线缓冲；超过基线的写入
不拆分，按需另开临时段，后续写入可用段内余量。旧段和新段随同一命令提交，栅栏退役后
只归还基线，释放临时段。`read_pixels` 单独提交并等待整图读回，目标切片须等长。
基线套件仅在首次同步读回时创建并保留下载缓冲；超额读回只建临时下载缓冲。
`stats()` 的 `allocated_sets` 和 `reused_sets` 仅计基线（含回滚前取用）；`transient_sets` 和
`released_transient_sets` 分别累计临时段的分配和释放。上传与下载操作只计获得栅栏的提交。

回调返回错误、操作错误被忽略或展开栈时，先关闭 Pass，再取消命令一次，逆序还原写前
状态，释放切片。取消失败或提交没有栅栏时，不能假定原内容未变：已编码的上传、
计算写入和已开始的绘制 Pass 的写目标失效（校验被拒或 Begin 失败的操作不登记）、
暂存套件隔离，`recover()` 确认设备空闲后才归还基线并释放临时段，重试须重新完整初始化。
等待失败保留在途栅栏；销毁前尽力等空闲，资源由 SDL 延迟释放，永不二次取消。

`gpu,window`（含 `full`）：在 `gpu.claim_window(&mut window, |gpu, claim| …)` 内用
`claim.set_logical_size([width, height])` 转发同一请求，不释放声明、不获取交换链纹理。
用 `claim.poll()`、`claim.window().metrics()` 和 `claim.set_ime()` 处理事件、尺寸与输入法。
退出回调自动解除声明。
`gpu.present_frame(claim, source)` 从已初始化的 `Color` 缩放到交换链实际尺寸；
与离屏提交分开计数，隐藏窗口不要提前录制无用的离屏帧。

| `PresentOutcome` | 触发条件与宿主动作 |
| --- | --- |
| `Idle` | `None`，无脏帧，不查询窗口、不取命令 |
| `SwapchainUnavailable` | 有脏帧但隐藏、最小化或非阻塞获取返回空纹理。保留脏标志，交宿主事件唤醒或 1 秒退避重试 |
| `Presented` | 取得交换链纹理后执行 blit，提交取得栅栏；此时才可调用 `WindowState::presented()`，不证明物理扫描完成 |

驱动报错走 `Err`。获取非空交换链纹理后不可取消，因此所有可失败的校验都在此之前完成。

## 离屏计算宿主契约

- 使用受信任的[离线工具](../../tools/pipit-shaderc/README.md)产物。调用
  `Kernel::parse(bytes, logical_entry, &expected)`，由宿主独立提供 `pipit_pshd::Layout`。
  仅支持 Compute、`[X, 1, 1]`（X 为 1–128）、一个只读和一个可写存储缓冲，
  各自槽 0、步长 16。每个调用读取和完整写出对应位置的一个 `float4`。
  包头验证不证明程序语义、越界安全或来源真实，不要传入不可信代码。
- `Offscreen::new(&kernel, frames, capacity)` 在 SDL 主线程创建；仅向设备声明包内格式，
  再按 `SDL_GetGPUShaderFormats` 的实际位掩码筛选 SPIR-V、MSL、DXIL，用
  `Shader::select` 匹配入口及布局，传递 `Payload.entry`。不在运行时调用外部编译工具。
  SDL 自身负责创建原生管线，包括 Metal 后端编译 MSL。
- `frames` 为 1–8；`capacity` 为每帧 1–65536 个元素，必须容纳整数个工作组且不超过
  65535 组。`submit(&[[f32; 4]])` 按实际长度派发，拒绝超容量和尾部不足一组的输入。
  空输入返回 `Receipt::Idle`，不分配、不取命令、不提交。`OffscreenSubmitted` 只表示
  拿到了提交栅栏；宿主可计一次 `submitted`，不能据此标记相机绘制、完成或呈现。
- 满环返回 `Error::Full`，不隐式等待或覆盖未读结果。`try_read` 查询最早的帧，
  未完成或队列为空时返回 `Ok(None)`；`wait_read` 等待最早的帧，空队列立即返回。
  成功返回独立的 `Vec<Element>`，只包含本次派发的长度。

### 资源与失败处理

`FrameRing` 每次独占一套缓冲。`TransferPool` 按需创建，每套两个传输缓冲和两个
存储缓冲，各为 `capacity × 16` 字节，最多 `frames` 套。所有拷贝和映射都禁用
隐式轮换。`stats()` 统计完整套数、从空闲池取用的次数（包括后续回滚）、获得栅栏的
提交数、未读帧数和是否需要恢复。计数不含驱动内部开销。

| 状态 | 处置 |
| --- | --- |
| 申请、上传或取命令失败 | 部分创建的句柄逐个释放；完整但未用的套件归池 |
| 放弃录制或编码失败 | 仅对仍持有的命令取消一次，成功才归池 |
| 取消失败或提交没有返回栅栏 | 命令已消费，禁止再取消；隔离套件，拒绝新工作。`recover()` 确认设备空闲后丢弃不确定的结果并归池，失败则保持隔离 |
| 栅栏未完成、等待或读回映射失败 | 保留原栅栏和套件，可重试。恢复其他帧不会清空未读队列 |
| 栅栏确认且成功读回 | 解除映射，释放栅栏一次，整套缓冲可跨帧复用 |
| 销毁会话 | 尚有在途或隔离资源时先请求等待设备空闲。即使设备丢失也不再映射或复用；交由 SDL 的延迟释放接口处理缓冲和管线，最后销毁设备 |

`src/native/bridge.c` 通过系统头构造描述符并在同一命令上依次关闭上传、计算和下载
通道；Rust 独占私有句柄。即使不创建窗口，SDL 离屏设备也要求视频子系统。

## 独立验证

可在根工作区或[独立导出](../pipit-engine/docs/extraction.md)内运行。默认测试无需 SDL 或着色器编译器。
原生特性需要 C 编译器、SDL3 头文件和动态库。
非系统路径设置 `SDL3_INCLUDE_DIR`（包含 `SDL3/` 的目录）和 `SDL3_LIB_DIR`。

```sh
cargo fmt --check
for mode in --no-default-features --features=gpu --features=audio --features=window --features=full; do
  cargo check -j2 -p pipit-sdl "$mode"
  cargo clippy -j2 -p pipit-sdl "$mode" --all-targets -- -D warnings
  cargo test -j2 -p pipit-sdl "$mode"
  cargo test -j2 -p pipit-sdl "$mode" --doc
done
cargo test -j2 -p pipit-sdl --release --test steady -- --nocapture
export SDL_AUDIO_DRIVER=dummy SDL_MAC_BACKGROUND_APP=1
cargo run -j2 -p pipit-sdl --release --features audio --example audio
cargo run -j2 -p pipit-sdl --features window --example window
```

纯模型遍历 `(状态, 输入帧数, 暂停位, 上次 flush 后尚未写入)` 可达闭包，包含消费、重置、静音、短块和整块，
并在查询、暂停、清除、写入、恢复、flush 注入故障。进展前提是故障停止且设备消费。
`steady` 注入即时消费端；`audio` 示例走真实 SDL dummy 设备，不验证扬声器。两者的
分配计数只覆盖生产线程 Rust 堆，不含 SDL、驱动或其他线程。`window` 示例在隐藏窗口
真实调整尺寸，核对逻辑和像素事件与 `metrics()`，再用 `SDL_PushEvent` 注入输入，
不代表物理输入、系统输入法候选框或屏幕呈现。

用[离线工具](../../tools/pipit-shaderc/README.md)在此工作区编译 `--msl` 夹具，
将 `PIPIT_SHADER_DIR` 设为包含 `copy.pshd`、`indexed.pshd`、`triangle.pshd` 和
`tint.pshd` 的绝对目录；`gpu` 的故障注入另需 `read.pshd` 和 `typed.pshd`（生成命令见下文）：

```sh
export PIPIT_COPY_PSHD="$PIPIT_SHADER_DIR/copy.pshd"
cargo test -j2 -p pipit-sdl --features gpu -- --include-ignored --test-threads=2
cargo run -j2 -p pipit-sdl --features gpu --example offscreen -- "$PIPIT_COPY_PSHD"
SDL_AUDIO_DRIVER=dummy cargo run -j2 -p pipit-sdl --features full --example offscreen -- "$PIPIT_COPY_PSHD"
```

`full` 示例同时创建隐藏窗口、离屏设备和两个播放流，交错销毁并核对 `SDL_WasInit`
及宿主已有引用。GPU 单测在同一提交链上注入故障，忽略项读取真实双格式包验证入口和 ABI；二者都不是设备证据。
必须在主线程实际运行示例。示例每轮先提交 8 和 16 个不同的元素，验证第三次提交受限，
再逐帧比对。三轮共 6 次提交、72 个 `float4`、分配 2 套、复用 4 次、最终未读 0。
驱动和选中格式以示例输出为准。该夹具不含 DXIL，不能用于仅支持 DXIL 的设备。

### 图形实机验收

纯 Rust 测试遍历三步故障序列及恢复重试，覆盖部分创建失败、丢弃、重复写回滚、
提交无栅栏、等待失败、反馈环路、矩形越界和三态呈现。拒编用例检查会话、Pass
生命周期和独占写。它们不使用设备。另在 macOS 主线程执行：

```sh
cargo build -j2 -p pipit-shaderc
out=$(mktemp -d)
compiler="${CARGO_TARGET_DIR:-target}/debug/pipit-shaderc"
src=tools/pipit-shaderc/fixtures
extra=crates/pipit-sdl/examples/support
bake() { "$compiler" compile "$1" "$2" "$3/$4.slang" "$out/$4.pshd" --msl; }
bake vertex position "$src" triangle
bake fragment shade "$src" tint
bake vertex transform "$extra" stream
bake fragment readInk "$extra" read
for file in "$out"/*.pshd; do "$compiler" check "$file" || exit 1; done
cargo run -j2 -p pipit-sdl --features gpu --example graphics -- "$out"
SDL_AUDIO_DRIVER=dummy SDL_MAC_BACKGROUND_APP=1 MTL_DEBUG_LAYER=1 cargo run -j2 -p pipit-sdl --release --features full --example graphics -- "$out"
```

`graphics` 比对 8×6 全部像素：多 Pass 交叠后蓝 38、红 4、绿 6；R8 三列两行
墨迹、其余 42 像素黑；另验非黑背景六种混合模式和双实例索引绘制。实例编号分别选取存储缓冲中的
左右变换，两个 4×6 半区各显示完整的 2×2 存储纹理；只绘制一个实例会在 `(4,0)` 读到清屏蓝。
还检查 4096 静态帧、取消后复用、预热后的绘制与脏区上传分配（仅生产线程 Rust 堆，
含正控）。`full` 加测两次声明期间调整隐藏窗口再恢复原尺寸，核对事件、零呈现提交、
声明释放与音频/视频交错销毁，不验证可见呈现。
仅实际输出 `driver=metal payload=Msl` 的逐像素成功运行才算 Metal 证据。

## 通用扩展提交契约（默认可用）

`ComputeKernel::parse` 在建管线时比对独立 PSHD 布局。每轴工作组线程上限为
`[256, 256, 64]`，总数不超过 256；`ComputeDispatch::groups` 则是派发组数。
`ComputeBinding` / `graphics::DrawBinding` 按各阶段 `Layout::bindings()` 排列，
缓冲范围以字节计且必须覆盖整元素。禁止重叠写与纹理反馈；常量必须恰好填满对应块。
`graphics::CustomDrawPass::validate` 选择公共格式并检查有序绘制切片；`IndexStream::new`
在更新索引时一次性缓存最大索引。提交校验不分配，无需虚调用。

## 通用设备执行（`gpu`）

`GraphicsDevice::with` 也支持下列资源表接口。纯计算可用 `with_compute(&kernel,
transfer_bytes, |gpu| …)` 引导同样的会话。新旧命令共享一个 `frame`、上传池、回滚日志
和提交栅栏。注册、释放和读回都在帧外；帧内按调用顺序录制，每次计算或绘制都结束
自己的 Pass。后续 Pass 直接使用前一 Pass 的输出，不插入读回或 CPU 同步。

- `gpu_buffer(kind, bytes)`、`gpu_texture(TextureDesc)`、`gpu_sampler(filter, address)`
  返回可复制 ID，不转移资源所有权。`GpuBufferId::range()` 给出整个缓冲，纹理和采样器
  用 `key()` 填入 `Resource`。表键是进程内跨设备、跨资源种类不重复的 32 位代次，耗尽
  即报错；`release_*` 后失效。会话结束自动释放剩余资源。每次解析检查实际类型和容量。
- `Frame::write_buffer` 首次完整上传，此后可按 4 字节更新顶点及存储缓冲，索引须整写。
  `write_texture` 整图紧排，BC7 与 ASTC 4×4 每块 16 字节，边缘补足整块。`Sampled`
  可选线性或 sRGB，`ClampToEdge` / `Repeat` 均可配 `Nearest` / `Linear`。`Storage`
  供计算读写和图形读取，不能搭配采样器。建纹理前查询 SDL 格式和采样数，不降级。
- `compute_pipeline(&kernel, writes)` 缓存管线、布局与写图像格式。PSHD 不携带图像格式，
  宿主须按受信着色器声明为每个 `WriteTexture` 槽提供且仅提供一个 `WriteTextureFormat { slot, format }`，
  只接受 `R8Unorm` / `Rgba8Unorm`，顺序不限；无写纹理传 `&[]`。派发前逐槽核对实际格式。
  `ReadTexture` 对应只读 `Texture2D`（SPIR-V `separate_images`，格式 `Unknown`），
  不是有类型的存储图像；仍检查存储用途、初始化和反馈冲突，不要求写格式声明。
  `Frame::dispatch(id, &dispatch)` 使用
  PSHD 指定的本地线程数和独立的 XYZ 组数。常量块最多 16 KiB。**计算和图形的存储绑定
  都只接受整缓冲**：偏移必须为零、长度必须等于实际容量。着色器索引和写入覆盖范围由
  作者保证，首次写入必须定义随后会被读取的所有元素。`read_buffer(range, dst)` 则是
  真实字节范围拷贝，允许非零偏移；和 `read_texture(id, dst)` 一样单独提交并等待栅栏。
- `custom_pipeline(&program, PipelineDesc)` 在注册时选载荷并建管线；`Frame::custom_pass`
  接收返回的 ID、`RenderTargets` 和引用同一 `Program` 对象的 `CustomDrawPass`。
  `vertex` 和 `instance` 分别为逐顶点和逐实例的紧排属性，先后占用连续位置，共至多
  16 个。空流用 `DrawStream::procedural(vertex_count, instance_count, scissor)`，不创建
  顶点缓冲。索引用 `IndexStream::from_buffer` 给出具名 U16/U32 字节范围，按实际上传的
  全缓冲最大索引保守检查（含范围外填充）；顶点、实例、索引起点都按字节计。
- 颜色格式为 R8、RGBA8 或 RGBA8 sRGB。四倍采样必须提供同尺寸、同格式的单采样
  `Color` 作为 resolve 目标；多采样颜色也保存，后续可 `Load`。`DepthTest::GreaterEqual`
  要求同采样数的 `Depth32Float`，通常清为 0；透明绘制可关闭 `depth_write`。
  只有单采样颜色可采样或读回。每 Pass 可选 viewport，每条绘制独立 scissor。

### 执行器实机验证

沿用上文图形示例的 `out`、`compiler`、`src`、`extra`、`bake` 和已生成的 triangle、tint：

```sh
bake compute copyValues "$src" copy
"$compiler" compile compute gatherValues "$src/indexed_compute.slang" "$out/indexed.pshd" --msl
bake vertex panels "$extra" panels
bake fragment solid "$extra" solid
bake vertex labeled "$extra" labeled
bake compute sampleGrid "$extra" sampleGrid
bake compute typed "$extra" typed
for file in "$out"/*.pshd; do "$compiler" check "$file" || exit 1; done
PIPIT_SHADER_DIR="$out" cargo test -j2 -p pipit-sdl --features gpu --lib native::graphics::tests -- --include-ignored
PIPIT_SHADER_DIR="$out" cargo test -j2 -p pipit-sdl --release --test extensions -- --ignored --nocapture
cargo run -j2 -p pipit-sdl --release --features gpu --example executors -- "$out"
```

`executors` 在 SDL 主线程核对索引聚集、计算串接、无顶点流双实例、4× 深度遮挡与半像素
覆盖、两种索引宽度与非零偏移、Repeat 和 sRGB 线性值、三维派发与纹理/双缓冲输出。
同时验证非法句柄、偏移、反馈及撤销、RGBA8 与 R8 两个有类型写槽的读回和互换拒绝，
并分别度量预热后 1000 帧计算绘制与 1000 帧双写纹理的提交线程 Rust 堆分配，
不包括 SDL、驱动和编译器。压缩格式逐个报告块往返或明确不支持，不代表所有设备可用。
