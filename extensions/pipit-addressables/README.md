# pipit-addressables

Pipit 本地寻址资源插件。XML 配置逻辑地址、资源分组、图集、图片转码与目标平台，每个非空 group 生成一个独立 pak。

## 编译能力

默认只有核心。解码与打包按需组合：

| 能力 | 接口与依赖 |
| --- | --- |
| 核心 | `catalog::AssetCatalog`、`pack::AssetPack`、`config::Platform`、`NativeAddressables`、`NativeImage`、`native_geometry`、`store`、`decoder`、`readiness`；同步读取和纯数据契约，无 Bevy 或图像编解码器 |
| `native-runtime` | `NativeAddressables::image` 按需解码 PNG/JPEG，无 Bevy、Basis 编码器或构建缓存 |
| `pack` | 纯 Rust 配置与打包接口（含 PNG/JPEG、RGBA8、合图集、缓存），不链接 Basis |
| `build` | `build`、`atlas`、`images`、`config::BuildConfig`、`pack::build_pack`；离线图片转码、Basis Universal（UASTC）编码、图集合成与增量缓存，无 Bevy |

```toml
# 原生运行时
pipit-addressables = { path = "extensions/pipit-addressables", default-features = false, features = ["native-runtime"] }

# 离线打包工具改用 features = ["build"]
```

`native_geometry::{UVec2, URect, Vec2, Rect}` 是固定的原生类型，`NativeImage::rect` 始终使用原生 `URect`。目录的 `geometry` 是兼容路径：通常重导出原生类型，启用 `runtime` 时重导出 `bevy_math`，此时可通过 `From` 双向转换。原生接口不要依赖此兼容别名。

## 仓库与就绪

- `store::AssetStore<T>` 按类型、仓库与代次校验弱 ID；`handle(id)` 保活到最后一份克隆丢弃，再由宿主显式 `remove`。成功的可变借用也递增版本。各读者持有独立 `cursor()`；在全部读取 `events` 后调用 `clear_events`，避免无限保留历史。
- `decoder::DecoderRegistry<T>` 按格式键 `decode_into` 或按包内路径后缀 `load`；每个目录版本使用独立仓库，按逻辑地址缓存成功结果。`dependencies(id)` 是声明的次级地址，由宿主继续解析；`store::DependencyGraph` 可用地址或跨类型的 `id.key()` 记录直接边，拒绝环，未登记状态视为未加载。
- `readiness::ReadinessTracker::prepare` 替换必需地址与相机集合、递增代次。携带发起时的代次按 `Read`、`Decoded`、`Uploaded` 逐步 `advance`；全部上传后，只有实际提交的活动相机才能 `submit` 回执。休眠相机不阻塞，重新激活需要新回执；失败须重新准备。

## 原生运行时

`AssetCatalog`、`pack::AssetPack` 和 `NativeAddressables` 均支持 `open_with_source(source, key)`。宿主实现 `AssetReadSource::open(&self, path: &Path) -> io::Result<impl Read + Seek>`，每次返回从零开始的独立只读游标，缺失资源返回 `NotFound`。读源和键的借用生命周期彼此独立，游标可借用任一方或双方；跨线程共享时只要求读源本身 `Send + Sync`。读源静态分派，不要求 `Clone`，无需全局注册、文件提取或设备依赖。

```rust
use pipit_addressables::{AssetReadSource, NativeAddressables};

fn load<S: AssetReadSource>(source: S) -> std::io::Result<NativeAddressables<S>> {
    NativeAddressables::open_with_source(source, "asset-packs/catalog.xml")
}
```

宿主需要统一句柄类型时，可在注入边界使用 `DynSource::new(source)`。只有读源需 `Send + Sync + 'static`；每次成功 `open` 装箱一个可借用的独立游标，动态分派限于打开和游标 I/O，不进入索引解析、解压和像素解码。仍须遵守下面的相对键、只读版本和禁止同步重入契约。

同时接收具体源与 `DynSource` 的包读取代码使用 `S: PackSource`。`PackSource::open_cursor` 只在消费游标的范围内共同借用源和键。所有 `AssetReadSource` 自动满足此约束，仍静态分派、无需装箱；`DynSource` 仅实现 `PackSource`。需要转发独立借用的装饰器继续使用 `S: AssetReadSource`，在装饰完成后再擦除类型。

```rust
use pipit_addressables::{AssetReadSource, DynSource, NativeAddressables};

fn load(source: impl AssetReadSource + Send + Sync + 'static)
    -> std::io::Result<NativeAddressables<DynSource>>
{
    NativeAddressables::open_with_source(DynSource::new(source), "asset-packs/catalog.xml")
}
```

注入入口只接受以 `/` 分隔的规范 UTF-8 相对键。目录中的 `pak="ui.pak"` 解析为同一源的 `asset-packs/ui.pak`，不尝试访问宿主文件系统。首次请求组时只读 28 字节头和索引；每次未缓存的载荷读取重新打开包，核对 `SeekFrom::End(0)` 长度后按 64 位偏移精确读取相应条目。启用 `runtime` 时还可通过 `catalog.into_reader()` 将注入的目录转为 `AssetReader`；原有 `AddressablesPlugin::open` 的桌面异步文件路径不变。

`DefaultSource` 仅用于 `open(path)` 默认路径兼容。桌面上它要求解析后的绝对路径，和 `open_with_source` 的相对键契约不同。显式注入本地文件时使用 `NativeAddressables::open_with_source(FsSource::new("release")?, "asset-packs/catalog.xml")`。

`FsSource::new` 保存规范化的绝对路径，不依赖后续工作目录，也不持有目录句柄。读源及其克隆的整个生命周期内，宿主必须保持发布内容只读，发布根及其所有祖先路径绑定不变；即使在两次读取之间也不能用重命名、链接或挂载替换。桌面默认路径同样要求绑定稳定。`FsSource` 每次打开逐段拒绝根以下的符号链接，不能防止检查与打开之间的并发替换。换版应在独立目录打开新读源和目录实例，旧版本保留到旧读源释放。

自定义源的 `open`、读、定位与游标析构不能同步重入正在初始化的缓存链。初始化锁按像素页 → 文件字节 → 组索引嵌套；不同别名或克隆可指向同一文件，不同文件也可能共用组索引。不要在回调中等待会重新取得这些锁的线程；先返回，再加载依赖资源。

APK 和虚拟读源无需解析本地路径。`into_reader()` 在追加 `.meta` 前校验原始键，只有目录查询可用空串表示根目录；仅原插件兼容本地反斜杠分隔符。

原生页无需特性。`native_block::Header::take(&mut bytes)` 验证并移除 PTEX v1 的 20 字节尾置头，原 Vec 直接用于单层上传。依次为魔数 PTEX、版本 1、格式、层数、直通 Alpha 标记 1（各一字节，魔数除外）、宽、高及覆盖前述全部字节的 CRC32（小端 u32）。`Header::parse` 校验从大到小紧排的完整 mip 链；最大边 16384，整个条目不超过 512 MiB。每层按逻辑尺寸独立向上取整到 4×4 块，每块 16 字节；RGBA8 为每像素 4 字节。`SupportedFormats::check` 按实际采样视图检查，不能把 sRGB 能力当作 UNORM 能力。桌面 CPU 工具可用 `native_block::cpu::rgba` 读取 BC7 或 RGBA8，不支持 ASTC 软件解码。

原 `basis-transcode` 已移除，旧 UASTC 交换文件仅能通过 `build` 下的 `basis::BasisDecoder` 离线迁移。

```rust,no_run
use pipit_addressables::NativeAddressables;

fn main() -> std::io::Result<()> {
    let assets = NativeAddressables::open("asset-packs/catalog.xml")?;
    // 只解析目录，不打开组包。普通图片的 sprite 为 None。
    let sprite = assets.catalog().sprite("ui/hud/coin")?;
    let bytes = assets.read("ui/hud/coin")?; // 图集地址取得整页 PNG 文件
    let coin = assets.image("ui/hud/coin")?;
    let rgba: &[u8] = coin.page.as_raw(); // 整页，行跨度为 4 * coin.page.width()
    let region = coin.rect; // 左上角为原点，[min, max)，不含 padding
    Ok(())
}
```

- 已有 `AssetCatalog` 可传给 `NativeAddressables::from_catalog`。`catalog().resolve(address)` 查真实路径，`catalog().atlas(group)` 查全组布局。`read_file(path)` 只查登记的包内路径，适用于没有地址的侧文件，不回退到散文件。
- `read` 返回 `Arc<[u8]>`，`image` 返回共享 `Arc<RgbaPage>` 与各自的像素区域。原先使用编解码器 `RgbaImage` 的调用方可通过 `as_raw()` 读整页，或用 `get_pixel` 安全取得 `Option<&[u8; 4]>`。普通图覆盖整页。按内容识别 PNG/JPEG，输出非预乘 RGBA8，不做 Basis 转码。单边上限 16384，解码缓冲和 RGBA8 各限 512 MiB；实际页尺寸必须与目录相符。
- 克隆共享只读目录、每组通过校验的索引、按真实路径缓存的文件和像素页。同一路径的并发首次读取只解压一次；不同文件独立加载。调用线程负责 I/O 和解码，可将克隆传给工作线程。强缓存不会自动淘汰；`clear_cache()` 释放所有克隆的内容缓存引用，不使外部句柄失效。只需一次性读取时，用核心 `AssetCatalog::read(path)` 不缓存内容。
- 失败通过 `io::Result` 返回，失败的索引或载荷可在原包补回后重试。未知地址或缺失文件为 `NotFound`，格式、CRC 或图像错误为 `InvalidData`，截断也可能返回 `UnexpectedEof`。目录和已载入的索引代表一次发布；更换版本须重新 `open`。CRC32 只检查损坏，不认证来源，使用受信且只读的发布目录。

## 配置与打包

`addressables.xml` 示例：

```xml
<?xml version="1.0" encoding="UTF-8"?>
<addressables version="1">
  <!-- 全平台图片长边默认限制为 1024；背景图以 JPEG 保留至 4096。 -->
  <image max-size="1024" color="auto" effort="best"/>
  <group name="world-map" compression="lz4">
    <image max-size="4096" format="jpeg" jpeg-quality="95"/>
    <asset address="maps/main" path="maps/main.png" platforms="*"/>
  </group>
  <group name="hero-character" compression="lz4">
    <image format="native"/>
    <asset address="characters/hero" path="characters/hero.desc" platforms="*"/>
    <asset path="characters/hero.atlas.txt" platforms="*"/>
    <asset address="characters/hero/texture" path="characters/hero.png" platforms="*"/>
  </group>
  <group name="hud" compression="lz4">
    <!-- 给边缘扩展留出 4 像素后，最大子图仍能放入 1024 页。 -->
    <image max-size="1020"/>
    <!-- UI 小图合成 2 的幂图集页。 -->
    <atlas max-size="1024" padding="2"/>
    <asset address="ui/hud/coin" path="ui/hud/coin.png" platforms="*"/>
  </group>
</addressables>
```

独立通用打包示例：

```sh
cargo run --locked --release -p pipit-addressables --no-default-features --features build --example pack -- "assets" "addressables.xml" "asset-packs" --platform macos
```

构建产物为 `asset-packs/catalog.xml` 和每组的 `<group>-<内容哈希>.pak`。

- `path` 相对于输入资源目录；仅列入配置的资源会打包，侧文件依赖须显式列出。
- `address` 可省略，适用于加载器读取的原始侧文件；多个不同地址可指向同一文件，文件只存一份。
- 同一目标平台上地址必须唯一，一个文件只能属于一个 group；共享依赖单独归入一个组。
- `compression` 支持 `stored`、`lz4`、`zstd`；`level` 仅用于 Zstd（1–19，默认 9）。
- `image` 配置 PNG 缩放、PNG/JPEG/PTEX 输出；同一作用域内全平台默认与每个平台最多各一条。
- `atlas` 在 group 内开启合图集；参与合图的 PNG 必须带地址。
- 每个资源的现有 `.meta` 自动跟随资源进入同一组和目标平台（图集子图除外）。
- group 名称仅允许 ASCII 字母、数字、`-`、`_`。路径使用 UTF-8 和 `/`，拒绝绝对路径、`..`、反斜杠、`:`、`#` 及符号链接。输出目录必须位于输入目录之外。

需重建的组先在临时目录完成压缩，再发布包，最后原子替换有变化的目录 XML。发布成功后清理上一版目录引用且已过期的生成包，输出目录中的其他文件保留。

## 增量生成

`build_catalog` 默认按 group 增量生成。指纹包含当前平台选中的文件内容、自动跟随的 `.meta`、路径和地址、压缩参数、合图参数及合并后的图片规则，不依赖 mtime。命中后还会核对现有 pak 的完整 BLAKE3 哈希，跳过合图、图片重编码和压缩。

缓存以当前工具可执行文件的内容哈希失效（代码或编码器变更自动失效），默认存放在 `target/addressables-cache/<输出绝对路径哈希>/groups.cache`，可通过 `cache_directory(output)` 查询。使用 `--rebuild` 或 `BuildOptions { rebuild: true, ..Default::default() }` 强制全量重建。

## 目标平台

每个 `asset` 的 `platforms` 可设为 `*`（默认、所有平台）或逗号分隔的具体平台：`windows`、`macos`、`linux`、`android`、`ios`、`web`（小写）。

- 桌面与 iOS：直接读取文件系统。
- Android：原生 APK 使用 `open_with_source` 注入宿主的只读 assets 适配器，包在 APK 中使用 Stored，支持直接定位。无需 `runtime`、Android 或 SDL 绑定。原 `open(path)` 入口默认仍读取已落盘文件；Android 上启用 `runtime` 时该兼容入口沿用 `bevy_android::ANDROID_APP`。

## 图片重编码、原生块压缩与合图集

- `max-size`：长边上限，等比缩放；含透明通道先预乘 alpha 再滤波，输出恢复 straight alpha 并为相邻透明像素填色。
- `filter`：`nearest`、`triangle`、`catmull-rom`、`gaussian`、`lanczos3`（默认 `lanczos3`）。
- `effort`：PNG 无损重编码强度 `fast`、`normal`、`best`。
- `color`：`keep`（默认）或 `auto`（逐像素确认后裁剪未用通道；16 位图不降精度）。
- `format`：`png`（默认）、`jpeg`（仅不透明图，`.jpg`，`jpeg-quality` 1–100 默认 95）或 `native`（桌面 BC7、iOS/Android ASTC 4×4、Web RGBA8）。可显式选 `bc7`、`astc4x4`、`rgba8`；这些 `.ptex` 输出默认 sRGB 和直通 alpha；已是线性 RGB 的源图用 `srgb="false"` 生成对应 UNORM 页，不改变传递函数。`build` 在宿主上经 UASTC 生成块；`basis` 仅用于离线交换。合图集页仍为 PNG。
- `<atlas max-size="2048" padding="2"/>`：MaxRects（Best Short Side Fit）无旋转排版，2 的幂页尺寸（64–16384）并按实际占用收缩尾页，边缘扩展 `padding`（0–16）防止双线性采样串色。运行时通过 `Addressables::atlas(group)` 读取页与子图区域。

## 无损压缩与 Pipit pak V1 格式

包内每个文件独立压缩，可按字节范围随机读取；压缩无收益时自动使用 `stored`。Pipit pak V1 使用 28 字节头部（8 字节魔数、索引偏移 u64、索引长度 u64、索引 CRC32 u32，小端序）加连续文件数据与 JSON 索引。XML 与索引上限 16 MiB，单文件上限 512 MiB。

只读写 `PIPPAK01`，魔数参与增量缓存键。构建器输出 `.pak`，目录也可引用同格式的 `.pack`。包必须位于目录文件旁，不能是符号链接。目录与索引中的路径、地址映射必须一致，索引和解压后的每个文件分别校验 CRC32。升级时请从源文件重新打包，并一起发布目录和内容哈希命名的 `.pak` 文件。

## 验证

`pack` 和 `benchmark` 示例及 `addressables` 测试要求 `build`。`catalog` 测试覆盖无特性核心，`native-runtime` 增加原生句柄与像素测试。

```sh
cargo tree --locked -p pipit-addressables --no-default-features
cargo tree --locked -p pipit-addressables --features build
cargo tree --locked -p pipit-addressables --features native-runtime
cargo test --locked -p pipit-addressables --no-default-features
cargo test --locked -p pipit-addressables --features native-runtime
cargo test --locked -p pipit-addressables --features build
cargo test --locked -p pipit-addressables --features native-runtime,pack
cargo test --locked -p pipit-addressables --all-features
cargo clippy --locked -p pipit-addressables --all-features --all-targets -- -D warnings
```

## License

Licensed under [MITNC-1.0](LICENSE).
