# pipit-shaderc

离线把一个 Slang 入口编译为一个 [PIPSHD01 包](../../crates/pipit-pshd/README.md)。
只处理受信任的源与包；不是编译器沙箱。工具不在运行时、构建脚本或渲染热路径调用。

## 使用

在根工作区执行。仅离线工具启用 `encode`。

```sh
cargo build -j2 -p pipit-shaderc
cargo test -j2 -p pipit-pshd -p pipit-shaderc -- --include-ignored --test-threads=2
out=$(mktemp -d)
compiler="${CARGO_TARGET_DIR:-target}/debug/pipit-shaderc"
src=tools/pipit-shaderc/fixtures
"$compiler" compile vertex position "$src/triangle.slang" "$out/triangle.pshd" --msl
"$compiler" compile fragment shade "$src/tint.slang" "$out/tint.pshd" --msl
"$compiler" compile compute copyValues "$src/copy.slang" "$out/copy.pshd" --msl
"$compiler" compile compute gatherValues "$src/indexed_compute.slang" "$out/indexed.pshd" --msl
for file in "$out"/*.pshd; do "$compiler" check "$file" || exit 1; done
```

`--include-ignored` 显式运行真实工具链用例（缺工具即失败）。普通单测不要求安装着色器工具。
夹具覆盖从顶点号生成全屏三角形、纹理乘常量颜色、每线程拷贝一个 `float4`，以及
按 `uint` 索引读取 `float4` + `uint4` 记录（派发 `[1, N, 1]` 组，宿主检查索引和容量）。
三角形从顶点 0 开始画三个顶点，使用 `SV_VulkanVertexID`，避免 HLSL 为基顶点合成额外常量缓冲。
拷贝夹具无越界分支，输入输出须各容纳 `8 × X 组数` 个元素，Y、Z 组数均为 1。

| 选项 | 所需命令与检查 |
| --- | --- |
| 默认 | `slangc` 生成 SPIR-V 1.3 并保留入口；`spirv-val --target-env vulkan1.1` 验证；`spirv-cross --reflect` 核对实际入口、工作组和资源布局 |
| `--msl` | 仅对翻译副本按 SDL3 重映射 Binding，用 `spirv-cross --msl --msl-version 20100 --msl-decoration-binding` 生成源码，检查入口与资源索引。**不表示已通过 Metal 编译** |
| `--validate-metal` | 包含 MSL 时额外执行 `xcrun -sdk macosx metal -c`，编译结果只用于验证，不写入包 |
| `--dxil` | `spirv-cross --hlsl --shader-model 60` 后核对寄存器，调用 `dxc` 编译并由 `dxv` 验证；只封装 DXIL，不以 HLSL 或空数据替代 |

具备对应工具链时可分别执行：

```sh
"$compiler" check "$out/tint.pshd" --validate-metal
"$compiler" compile fragment shade "$src/tint.slang" "$out/tint-all.pshd" --msl --dxil
"$compiler" check "$out/tint-all.pshd"
```

所有目标来自同一份已验证 SPIR-V。`check` 从包内 SPIR-V 重新验证、反射、生成其他目标并
逐字节比对整包，因此要求保留 SPIR-V，并使用相同版本的工具链。仅运行时读取不依赖工具。
同一输入与工具链不写入时间戳、源路径或随机标识。生成时在输出目录下的私有子目录内工作，
通过所有所选检查并同步文件后才重命名替换；不自动省略失败的目标。输出目录须事先存在。

## 作者约束

使用 `[[vk::binding(binding, set)]]` 显式标注实际使用的资源。槽号和 set 见格式文档。
v1 接受 `Sampler2D` 组合采样器、只读 `Texture2D<float4>`、计算写 `RWTexture2D<float4>`、
`ConstantBuffer` 和只读/可写 `StructuredBuffer`。存储元素可用 `float`、`int`、`uint` 或
其四分量向量。扁平结构只允许连续等宽字段，不允许数组、间隙或尾填充；常量块大小还须为
16 字节的正倍数。拒绝独立采样器、描述符数组、推送常量、
特化常量、隐式辅助槽和未知资源；不检查颜色空间、顶点流、阶段间链接或真实设备支持。
变更源、槽 ABI 或编译器时应整组重编，再由后端做建管线、读回和目标设备验收。
