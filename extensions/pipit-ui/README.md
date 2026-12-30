# pipit-ui

把保留式 [DOM](docs/dom.md) / [Kit](docs/kit.md) 页面或世界文字转换为可借用的 160 字节实例、连续批次、画布插入点和 R8 上传。默认纯 Rust，宿主提供 `Rasterizer`；`ttf` 开启[原生文字栅格化](docs/text.md)，使用 SDL3 和 SDL3_ttf **3.2.2**。`sdl` 单独开启 GPU 提交，不隐式启用 `ttf`、窗口或音频。不创建窗口、设备或字体资源包。

只依赖 `pipit-ui`，从包根导入 `UiTemplate`、`sheet!`、`css!`、`ui!`；`css` 和 `macros` 分别重导出共享 CSS 解析器和过程宏。外部模板路径相对调用方清单目录。默认 DOM 路径为 `::pipit_ui::dom`；重命名依赖时可在 `#[ui(...)]` 中传 `dom = "alias::dom"`，`sheet!` 和字符串 `css!` 接受 `dom = alias::dom`。`hot-reload` 不启用 `ttf`。

## 两个时钟

1. 将已挂载的 `Document`、光栅器和 `[图集宽, 图集高]` 传给 `UiRuntime::new`。用 `set_image` 注册源名、宿主纹理 ID 和源图尺寸。用 `document_mut()` 修改树，不要自行推进 `Document::update`。
2. **每次输入轮询**都调用 `advance(now_ms, surface, &events)`，包括不渲染的轮次。输入坐标为逻辑像素。整份 `Viewport` 在命中前同步；滚轮、触摸、焦点及伪类造成的布局变化在下一事件前生效。方向键按空间导航，Tab 按树顺序。用 `pop_action::<T>()` 消费动作；另用 `drain_activated()` 或 `document_mut().clear_frame_events()` 消费或清除激活记录。跳帧不会自动清空它们。
3. 根据 `FrameState` 和宿主节流决定何时调用 `prepare_frame()`，动画与延迟回收应遵守 `next_wake_ms`。已发生的重绘请求保留至发射成功。静态帧 `dirty == false`，不遍历绘制命令、不重建，仍可重绘上一次的批次。
4. **先上传，后绘制**。`uploads()` 是空切片或一个累积脏包围框；按 `rect()` 定位，逐行消费 `rows()`。成功取帧即消费脏区，传输失败或纹理丢失可用 `atlas().pixels()` 恢复全图。发射出错（例如 `Full`）不消费已写入的脏区，修正内容后可重试。勿在渲染节流前取走上传。

固定宽度计数器可用 `set_fixed_text(node, Some(digits))` 覆盖已有非空 `TextRun`，不修改文档字符串、布局或命中树；`None` 取消，`Some("")` 隐藏。需自适应布局时用 `Document::set_text`。`UiEmitter::emit` 可单独绘制已解析的 `DisplayList`，适用于预先缓存的伪类变体；它每次都发射，不能代替交互页面输入归约。节点 ID 仅在同一文档内有效；变体需在布局或样式变化后重新生成。

## 原生多 Surface 宿主

每个窗口使用独立的 `UiStack<R>`。将 `UiSurface::new(CameraTargetId(n), runtime)` 传入 `insert`，保留返回的 `SurfaceId`；删除后旧键失效。每个 Surface 独占 DOM、字体和字图集。`register_image(src, image, rect)` 的 `surface::Rect` 为源像素 `[x,y,w,h]`，`None` 代表整图，CSS 显式子矩形优先。`register_font` 使用本字体簿的 `FaceId` 配置字族、字重和回退；异步加载由宿主管理，未绑定时用默认链，加载成功或替换字体时可 `replace_fonts`。`hot-reload` 启用后每 250 ms 检查活动文档，错误保留在 `last_hot_reload_error`，修复前继续使用旧样式。

`get_mut(id)` 返回 `SurfaceMut`，可直接读取属性，用 `set_z_layer`、`set_surface_order`、`set_accepts_keyboard` 等方法原地修改。要保留文档借用，先绑定 `let mut layer = stack.get_mut(id).expect("mounted");`，再取 `layer.document_mut()`。迁移整层只能先 `remove` 再 `insert`。替换或交换文档后，下一次输入或准备帧会重新绑定、取消旧捕获并重绘；普通 DOM 编辑不打断手势。

1. `set_viewport(窗口内物理原点, 目标像素尺寸, DPI, UI缩放)` 默认 `1rem = 16`、安全区为零。自定义时每次改用 `set_viewport_with_metrics(..., rem_px, safe_area)`，单位为逻辑像素。原点或实际投影比例变化会取消手势；无效视口还会暂停该层，直到提供有效值。相机停用用 `set_enabled(false)`，只暂停输入用 `set_accepts_input(false)`。两者均立即取消手势，恢复时不补发按压。
2. `stack.advance(now_ms, &events)` 接收按到达顺序排列的 `surface::SurfaceInput`。坐标为窗口物理像素，先把归一化触摸和窗口逻辑坐标转成物理坐标。保留焦点边沿和设备号，不要重复投递快照；SDL 合成鼠标 `u32::MAX` 会被过滤。首指即使未命中或所在层被删除，窗口也要收到匹配的 `End` / `Cancel` 或失焦才接纳新主触摸。模态作用域变化会取消旧捕获，不清已提交动作。指针和滚轮按 `(z_layer, surface_order, SurfaceId)` 从上往下命中，键盘选择最上方可接收键盘的层，模态根阻断穿透。`advance` 返回合并的重绘标志和最近唤醒时间。
3. 用 `get_mut(id)` 消费动作、修改 DOM。渲染时调用 `let prepared = stack.prepare_frame()?;`。所有层完成布局和字图集准备后，先用 `prepared.slots()` 同步场景，再传播可见性。`get`、`get_for_camera` 只选最上方有效可见槽，缺失即隐藏；`get_for_surface` 和 `all` 包含隐藏槽。逻辑和物理槽位坐标均相对相机，不加窗口原点。
4. `prepared.draw` 接收泛型闭包，依次给出从下到上的 `SurfaceFrame`，闭包返回 `Result`。把 `&draw.frame` 直接交给 SDL `Submitter`，在画布回调内用 `draw.geometry(physical)` 对应当前槽位，不靠名字区分同名节点。先提交的层用 `Clear` 初始化目标，复用同一目标时后续层用 `Load`。不同相机目标按 `draw.origin` 在窗口合成。准备失败或未调用 `draw` 不消耗字图集上传；提交失败的恢复规则见下文。
5. 输入处理方读取激活记录后，帧末调用 `stack.clear_frame_events()`，跳过绘制时也一样。它不会丢弃尚未消费的类型化动作。

## 渲染契约

`UiInstance` 为 `repr(C, align(16))`、`Pod`，`Frame::bytes()` 是连续本机端序内存。下表偏移以字节计。

| 偏移 | 数据 | 解释 |
| --- | --- | --- |
| 0 / 16 | `rect` / `clip_rect` | 逻辑 `[x,y,w,h]`，分别为变换前局部矩形和变换后视口裁剪矩形 |
| 32 / 48 | `linear` / `translation` | `[a,b,c,d]` 和 `[tx,ty]`，输出 `(ax+cy+tx, bx+dy+ty)` |
| 56 / 60 | `kind` / `flags` | 两个 `u32`，见 `Kind` 和下述约定；其他字段均为 `f32` 向量 |
| 64 / 80 | `color` / `uv` | 非预乘 sRGBA（已乘祖先透明度）；归一化 `[u0,v0,u1,v1]` |
| 96 / 112 | `radius` / `widths` | 左上起顺时针四个半径；上右下左边宽 |
| 128 / 144 | `effect` / `secondary` | 类型参数和渐变终点 sRGBA |

- `Panel` 为圆角填充；`Border` 的 `flags` 为 0 表示全边，1–4 分别表示上右下左。轮廓已外扩为边框。`Shadow` 的 `effect` 为 `[dx,dy,blur,spread]`，`flags=1` 表示内阴影，外阴影需在着色时扩展原始矩形。
- `Gradient` 从 `color` 到 `secondary`，`effect.zw` 是色标区间，左闭右开，最后一个区间包含 1。`flags=0` 按整矩形轴向投影归一化，`effect.xy` 是轴向。`DisplayCommand::RadialGradient` 使用 `RadialGradient::closest_side(stops)`，`flags=1`，`effect.xy` 是相对矩形中心的逻辑像素偏移（`anchor * [宽/2,-高/2] + offset`），`widths.xy` 是最近边半径和插值模式（0 sRGB，1 Linear）。
- `Glyph` 用 R8 覆盖率调制颜色，`effect.x` 为文字阴影模糊半径。线性采样需夹到字形的半像素内边界。
- `Image.flags` 的低四位按左、右、上、下标记需抗锯齿的外边（普通图片为 15）。九宫格内部共享边仅由光栅化裁决，避免重复降低透明度。更新此协议时需要重新离线编译着色器。
- 批次按绘制顺序，不跨纹理、物理裁剪或可见画布合并。`Batch.instances` 为半开区间；`scissor` 为物理 `[x,y,w,h]`。传入 `Viewport` 时自动按 `scale_factor` 推导物理尺寸，传入 `Surface` 可指定非等比目标。用 `Surface::scale()` 将逻辑坐标转到物理目标。
- `canvas_slots` 原样借用 `CanvasSlotInfo`（含不可见槽）。`physical_slots()` 提供未裁切目标、祖先裁剪及与视口相交的物理 scissor。按 `slot_breaks` 顺序在 `before_batch` 前按节点插入，索引等于批次数时在末尾插入；空 scissor 跳过。旋转溢出采用与 DOM 相同的轴对齐包围框。

文字使用 `FontBook<R>`，量字、绘制和世界文字共用按词断行、基线和字距算法。只收集视口及裁剪内有透明度的字格，空白仅占排版宽度。整帧先锁定可见集，再补缺。详见[配置和缓存](docs/text.md)。

## SDL GPU 提交

使用 `pipit-shaderc` 离线编译 [ui.slang](shaders/ui.slang) 的 `uiVertex`、`uiFragment`，以及 [patch.slang](shaders/patch.slang) 的 `patchVertex`、`patchFragment`。运行时不启动编译器。宿主通过 `pipit-pshd` 加载可信包；[下游示例](tests/metal/host.rs) 给出完整 `Layout`、`Program` 和设备构造方式。顶点读取步长 160 的存储缓冲和 16 字节视口块 `[width:f32,height:f32,first:u32,imageMode:u32]`，片元槽 0 为图像、1 为 R8。默认提交器传 `imageMode = 0`，输入图和目标均用 **RGBA8 UNORM**，在编码空间做 straight alpha 混合。

若自定义宿主还要显示离屏目标，可在包含 `ui.slang` 前定义 `PIPIT_UI_SAMPLE_IMAGE(tex, uv, mode)`，按图片批次传入 `imageMode`。采样函数应返回**非预乘 sRGBA**；着色器随后应用染色与覆盖率，混合阶段再乘 Alpha。顶点和片元入口须一起编译。

- 用两个 `Program`、与发射器相同的图集尺寸和最大实例数创建 `sdl::Submitter`。预留设备单帧传输容量至少 `160 * 实例容量 + 图集像素数 + 512` 字节，另计宿主插槽操作。实例溢出报错，不截断。更换容量前可用 `release` 归还旧资源。
- `submit(device, &frame, target, load, image, canvas)` 按原顺序提交，回调 `image(id)` 返回已上传的纹理。`canvas(cmd, slot)` 在同一事务内插入宿主命令，目标已初始化，宿主用 `Load` 并设置 `slot.scissor`；后续 UI 自动恢复视口及裁剪。返回提交回执和本次载荷计数（不代表 GPU 已完成）。
- 首帧、切换发射器或跳过上传后用 `atlas_pixels` 重建。连续帧只将脏矩形紧排到存储缓冲（末尾补齐 4 字节），用限定 scissor 的 `Load` 通道写回可采样 R8 附件；具名纹理 API 只支持整图直接写入。`Frame.dirty` 只是重绘提示，不能改变增量的适用版本。仅提交成功才推进版本。静态 `UiRuntime` 帧直接重绘，不重复传实例或图集。
- 提交失败且 `device.stats().recovery_required` 时，宿主须先 `device.recover()`、恢复自己的资源，并对失效目标使用 `Clear`。提交器重试时先单独写满行缓冲，再将全容量实例与整张 R8 图集随绘制一起提交，无需扩大单帧传输预算。两步都成功后才恢复增量上传。

macOS Apple Silicon 真机验收（主线程下游宿主，Release，普通及 Metal 调试层，需 `slangc`、`spirv-val`、`spirv-cross`、`dxc`、`dxv` 在 PATH 中）：

```sh
unset CARGO_TARGET_DIR
export SDL_AUDIO_DRIVER=dummy PIPIT_REQUIRE_SYSTEM_FONT=1
export SDL3_INCLUDE_DIR=/opt/homebrew/opt/sdl3/include SDL3_LIB_DIR=/opt/homebrew/opt/sdl3/lib
cargo test --locked -p pipit-ui --features sdl --test metal -- --ignored --nocapture
```

测试在当前工作树 `target/ui-metal` 生成包和独立宿主清单，不向工作区引入新包。每张图对照独立 CPU 参考检查全部 96×64 像素。双层用独立的 `Submitter`、同字不同覆盖率的字图集和裁剪画布；第二层丢失提交栅栏后，`recover()` 并从底层 `Clear` 开始重绘全栈，验证恢复上传和后继静态帧。另测 300 帧静止和 300 帧强制驱逐的 HUD，计当前线程 Rust 堆分配及实际上传次数。除下述拉丁和中文字体外，数字默认使用 Courier New，可用 `PIPIT_TEXT_DIGITS_FONT` 覆盖。

## 独立验证

在仓库根目录执行 `SDL_AUDIO_DRIVER=dummy just pipit-ui-native`。它设置 `PIPIT_REQUIRE_SYSTEM_FONT=1`，跑 `ttf`、`ttf,hot-reload` 全套测试、含 10 段拒编的文档测试，以及三个独立的 Release 分配测试程序（`dom_hud`、`text_allocations`、`ui`）。其中 `ui allocations::multi_surface` 对 8 个带文字和画布的 HUD 分别测 `PointerLeave` 后空闲、保留悬停、重复同坐标移动各 300 帧，测量前后核对各层按钮的悬停和颜色。原生库可通过 `SDL3_DIR` 和 `SDL3_TTF_DIR` 指定前缀。

可设置 `PIPIT_TEXT_FONT`（拉丁）和 `PIPIT_TEXT_CJK_FONT`（中英混排）指定字体文件。未指定时，`text_native` 和 `text_allocations` 自动查找系统字体；找不到时普通测试打印 `SKIP` 并跳过对应分支，严格模式下则失败。显式指定的文件无效始终失败。`examples/scene`（含复用它的 `ui` 原生测试）始终要求拉丁字体，不受严格模式开关影响。

```sh
(
  set -eu
  unset CARGO_TARGET_DIR
  export SDL_AUDIO_DRIVER=dummy
  export FORGE_JOBS=2 FORGE_THREADS=2 CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=1 RAYON_NUM_THREADS=2
  f="$HOME/.cargo/bin/cargo"
  "$f" fmt --check
  verify() {
    "$f" check --locked -p pipit-ui "$@" --all-targets
    "$f" clippy --locked -p pipit-ui "$@" --all-targets -- -D warnings
    "$f" test --locked -p pipit-ui "$@" -- --nocapture
    "$f" test --locked -p pipit-ui "$@" --doc
    "$f" test --locked -p pipit-ui "$@" --release --test ui allocations:: -- --nocapture
  }
  verify --no-default-features
  verify --features hot-reload
  verify --features ttf
  verify --features ttf,hot-reload
  "$f" run --locked -p pipit-ui --features ttf --example hud
)
```

分配探针只计预热后当前线程的 Rust 分配器，含正控。分别测静态整轮、固定文本更新、预解析 `:hover` 变体切换与动态数字，以及真实指针和 DOM 文本修改后的发射；上游 DOM 更新单独计数，几何变化触发布局时不保证零分配。R8 字节只计有效行载荷，既不计原生库内部内存，也不代表显存传输开销或像素验收。

许可：MITNC-1.0。系统字体及原生库遵循各自许可。
