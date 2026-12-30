# pipit_ui::text

文字模块默认无原生依赖、无 FFI。低层 `layout` 保留逐标量整数 advance 和复用输出 `Vec` 的接口。`TextAtlas` 仍适用于单一字体。DOM 和世界文字共用更高层的逻辑像素排版与多字体 R8 缓存。

## 字体和世界文字

`FontBook::new(primary)` 建立主字体（`FaceId::default()`），`add` 返回本书内的字体 ID。`chain("hud", 700, &[bold, regular, cjk], Some(digits))` 注册一条回退链。按字族选择最接近的字重，未匹配的字族走 `chain("", …)` 配置的默认链。ASCII 数字先查询数字字体；其余标量按链查 `has_glyph`。装配后通过 `UiRuntime::with_fonts` 或 `UiEmitter::with_fonts` 接管整本字体。默认的 `new` 接口只用一张字面。

同一字面的相邻字符使用 `kerning_em`，字符间另加逻辑 `letter_spacing`。各行取最大上伸部和下伸部，共用基线，在给定行高内垂直居中。支持 CR、LF、CRLF、英文按词、CJK 逐字、超长词按字符回退、`BreakAll` 和 `NoWrap`；`Justify` 暂按左对齐。`Normal` 忽略段首、段尾空白，但仍保留显式空行；`PreWrap` 保留空白。不做双向、连字或完整 Unicode 塑形。

`UiEmitter::layout_world(&mut layout, text, style, scale)` 向可复用的 `WorldTextLayout` 写入尺寸、字体键和字格，不分配图集位置。用 `WorldText` 传入布局引用、颜色和从局部到逻辑视口的变换，`emit_world` 不需要文档；`emit_with_world` 将世界文字放在显示列表之后，一起锁定可见字形。驱逐后按键重新解析 UV；切换发射器或缩放时先重新排版，否则返回 `StaleLayout`。

`TextStyle` 几何参数和世界文字变换必须为有限值，否则返回 `InvalidSize`。字格宽高不是有限正数时不发射字形或阴影，也不占用图集。

`Ttf::open` 保留固定栅格分辨率；`Ttf::scalable` 的参考字号只用于随 DPI 更新的排版度量。绘制时，逻辑字号乘以变换到物理目标后较长的矩阵列长（含 DPI），按最近的 1 / 2 / 4 px 分档（分界 64 / 128），最大 384 px。布局和光栅句柄共享一份字体字节；只有缺字时才按档切换光栅字号。用原生墨迹和左右、上下偏移定位，轴对齐时在物理空间对齐笔位、基线与尺寸；旋转不吸附。旧尺寸可复用直至 LRU 淘汰。`Rasterizer::set_scale` 成功时返回位图是否失效；输入时若缩放失败，该轮取消按压与触摸手势，不分发命中。即使后续输入轮缩放成功，首个未消费的错误仍由下一次 `prepare_frame` 报告。

## 一帧的契约

1. `GlyphAtlas::begin_frame()` 后，先对**整帧**调用 `pin(ch, visible, alpha)`。多字体用 `pin_key`、`ensure_key`、`get_key`，键是 `(FaceId, char, px)`，`px = 0` 表示固定字面或尚未应用世界变换的逻辑键；多尺寸字面用 `get_key` 查询实际绘制键。调用方负责裁剪；不可见或全透明的字不锁定、不触发光栅化。之前缓存的字可被回收。
2. `finish_pinning()` 后才能 `ensure_glyph(ch, || ...)`。仅可见且未命中的字调用闭包；输入为紧密排列的 R8。零尺寸或全零覆盖不占槽。`end_frame()` 后按 `get` 的矩形取样，勿跨驱逐复用旧坐标。
3. `take_dirty_uploads()` 返回自上次取走以来所有写入的最小包围矩形，静态帧为 `None`。`rect()` 是目标区域，`rows()` 逐行借用有效字节，不包含跨行间隙。消费后若上传失败，调用方需重传或从 `pixels()` 重建。非零字号的矩形和上传都包含一圈 1 px 透明边框，固定字面仍无边框。两者的线性采样都须限制在矩形内部。

图集上限为每边 16384、总计 64 MiB。按行货架复用空隙；不足时先计算能容纳新字的最短未锁定 LRU 前缀，再淘汰，不搬移幸存字。若仍放不下，返回 `Error::Full`，不破坏锁定项，之前成功的写入仍可导出。

## `ttf`

启用 `--features ttf` 时仅增加可选构建依赖 `cc`。需要 SDL3 和 SDL3_ttf **3.2.2**（检查头文件和运行库）。无需 `pkg-config`，原生构建自动查找 Homebrew、`/usr/local`、`/usr` 和编译器默认路径；`SDL3_DIR`、`SDL3_TTF_DIR` 可指定各自含 `include/` 与 `lib/` 的前缀。

`TtfHost::new()` 配对初始化和退出；在线程退出时调用 `SDL_CleanupTLS` 清理该线程的 SDL 状态，而非在单个宿主销毁时清理。`host.open_font(bytes, points)` 接收 `Vec<u8>`，`Font` 借用宿主并持有内存流的底层字节。`Font::measure` 使用原生 UTF-8 换行测量，宽度 0 仅按换行符折行。`TextAtlas::new(font, w, h)` 接管字体；每帧一次 `prepare(&[Run { text, visible, alpha }, …])`，跳过空白，按单字形提取 ARGB 的 alpha，不把整段测量结果当作逐字定位。宿主、字体、文字图集均留在创建线程。

## 独立复现

在仓库根执行，构建输出保留在当前工作树：

```sh
(
  set -eu
  unset CARGO_TARGET_DIR
  export SDL_AUDIO_DRIVER=dummy
  export FORGE_JOBS=2 FORGE_THREADS=2 CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=1
  f="$HOME/.cargo/bin/cargo"
  "$f" fmt --check
  verify() {
    "$f" check --locked -p pipit-ui "$@"
    "$f" clippy --locked -p pipit-ui "$@" --all-targets -- -D warnings
    "$f" test --locked -p pipit-ui "$@" -- --nocapture
    "$f" test --locked -p pipit-ui "$@" --doc
    "$f" test --locked -p pipit-ui "$@" --release --test text_allocations -- --nocapture
  }
  verify --no-default-features
  verify --features ttf
)
```

纯模型覆盖两槽穷举、变尺寸压力、局部上传回放、千行往返和强制覆写。原生测试读取本机字体，不打包字体；可用 `PIPIT_TEXT_FONT`、`PIPIT_TEXT_CJK_FONT` 指定拉丁和中英文字体，未找到默认字体时输出 `SKIP`。拒编测试约束帧阶段、上传借用和宿主生命周期。分配探针只计当前线程 Rust 分配器的预热后命中路径，含正控。字节数只计 CPU 导出的 R8 载荷，不含图形后端对齐或传输开销。

许可：MITNC-1.0。原生库和字体遵循各自许可。
