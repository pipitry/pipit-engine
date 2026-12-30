# pipit-pshd

一个 `.pshd` 表示一个逻辑入口的一个阶段，可包含多种目标格式。默认只读、仅依赖标准库；
离线工具单独启用 `encode`。`Shader::from_bytes` 借用入口和代码，分配有上限的槽表与目录。
它检查封装与载荷头，不代替编译器验证或资源来源认证。格式变更从源重新编译，不兼容读取旧版。

## SDL3 GPU 接线

管线作者独立声明预期布局。不要把文件自报的 `layout()` 当成宿主契约。以下为 `tint.slang`
的片元阶段示例；`supported` 是将 `SDL_GetGPUShaderFormats` 结果映射为偏好列表后的值，
**不是**把 SDL 位掩码直接转换为 `Format`。

```rust
use pipit_pshd::{Binding, Format, Kind, Layout, Payload, Shader, Stage};

fn tint<'a>(bytes: &'a [u8], supported: &[Format]) -> Result<Payload<'a>, &'static str> {
    let expected = Layout::new(Stage::Fragment, [0; 3], vec![
        Binding { kind: Kind::Sampler, slot: 0, bytes: 0 },
        Binding { kind: Kind::Uniform, slot: 0, bytes: 16 },
    ])?;
    Shader::from_bytes(bytes)?.select("shade", &expected, supported)
}
```

1. 创建设备时只声明交付包共同支持的格式。对每个阶段调用 `select`；无交集、入口、阶段、
   工作组或资源 ABI 不符时停止建管线，不在线编译。SPIR-V 保留源入口；MSL、DXIL 导出
   `pipit_main`。传递 **`Payload.entry`** 的 NUL 结尾副本、`code` 及其字节数，保持内存
   存活至创建调用返回。MSL 字节已含一个末尾 NUL。SPIR-V 若需要对齐而外层切片未对齐，
   由后端复制到对齐的字存储。
2. 顶点和片元分别用 `SDL_CreateGPUShader`。`Layout::count` 的 `Sampler`、`ReadTexture`、
   `ReadBuffer`、`Uniform` 对应 `num_samplers`、`num_storage_textures`、
   `num_storage_buffers`、`num_uniform_buffers`。一个 `Sampler` 代表纹理和采样器一对。
   管线顶点输入、阶段间接口、混合及附件格式仍由宿主另行匹配。
3. 计算用 `SDL_CreateGPUComputePipeline`。读、写两类纹理和缓冲分别填 `num_readonly_*`
   和 `num_readwrite_*`；`workgroup()` 填 `threadcount_x/y/z`，不是派发组数。提交时
   按 `Binding.slot` 分种类绑定；写资源在计算通道开始时提供。检查设备上限、纹理用途、
   缓冲容量和派发范围。每个计算入口单独打包。

`Layout::locations()` 与 `bindings()` 一一对应。按 SDL3 的 `SDL_gpu.h`，SPIR-V set
与 DXIL space 相同：顶点读/常量为 0/1、片元为 2/3、计算读/写/常量为 0/1/2。
读集合为采样对、只读纹理、只读缓冲依次连续；写集合先纹理后缓冲。DXIL 读用 t、配对用
同号 s、写用 u、常量用 b。Metal 各自从零编号：纹理按采样、读、写排列，采样器与采样
纹理同号，缓冲按常量、读、写排列。不能直接把 Vulkan binding 当成 Metal 索引。

## PIPSHD01 线格式

整包至多 64 MiB，整数均为小端 `u32`，偏移相对文件起点。顺序如下：

| 区域 | 内容 |
| --- | --- |
| 固定头（36 字节） | 8 字节 ASCII `PIPSHD01`；stage（1 顶点、2 片元、3 计算）；工作组三维；入口字节数；槽数；载荷数 |
| 逻辑入口 | 1–255 字节 ASCII 标识符，不含 NUL，补零至 4 字节边界 |
| 槽表 | 每项 `kind, slot, bytes`，按种类再按槽号升序；每类从 0 连续编号 |
| 载荷目录 | 每项 `format, offset, length`，1–3 项，严格按格式升序（1 SPIR-V、2 MSL、3 DXIL） |
| 载荷区 | 依目录紧随，逐项补零至 4 字节边界；长度不含填充。不得重叠、留洞或附加数据 |
| 校验 | 前述所有字节的 FNV-1a 32 位值，仅防意外损坏 |

`kind` 依次为 1 采样对、2 只读纹理、3 只读缓冲、4 可写纹理、5 可写缓冲、6 常量缓冲。
采样对至多 16、常量至多 4，其余每种至多 8。`bytes` 对纹理为零，对常量为块大小，
对存储缓冲为元素步长。常量块大小必须是 16 字节的正倍数，存储步长必须是 4 字节的正倍数。
离线反射另查字段类型与紧密排列；旧版读取器会拒绝非 16 字节倍数的步长。
图形阶段的工作组三维全零且不可写；计算阶段使用字面量，各维非零，乘积不超过 1024。
这些是容器约束，不保证目标设备能运行。见 [离线编译与检查](../../tools/pipit-shaderc/README.md)。
