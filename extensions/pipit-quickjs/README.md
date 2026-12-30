# pipit-quickjs

独立 JavaScript 扩展，Rust 1.99+，基于 [quickjs-oxide 0.6](https://docs.rs/quickjs-oxide/0.6.0/quickjs_oxide/engine/api/core/)。不需要系统脚本引擎、图形设备或平台宿主。

| feature | 能力 |
| --- | --- |
| 默认（无依赖） | PJS1 记录、限制、错误、编码和 `from_bytes_with`（调用方提供 BLAKE3） |
| `checksum` | `Bundle::from_bytes` 内置 BLAKE3，不引入 VM |
| `build` | checksum + 编译、静态图、目录打包；不启用运行时接口 |
| `runtime` | checksum + 单线程独立 VM、宿主函数、虚拟模块、任务和二进制缓冲 |
| `serde` | runtime + `to_js` / `from_js`，使用创建时保留的 JSON 内建函数，遵循 JS 数值精度及 JSON 语义 |

工具与客户端分别选择 build 和 runtime。完整示例见 [embed.rs](examples/embed.rs)：

```sh
cargo run -p pipit-quickjs --example embed --features build,runtime
```

```rust
use pipit_quickjs::{JsError, JsRuntime, Scope, Value};
# fn main() -> Result<(), JsError> {
let mut vm = JsRuntime::new(Default::default())?;
let double = vm.function("double", |_: &mut Scope<'_>, x: f64| Ok(x * 2.0))?;
vm.register_host_module("pipit:core", vec![("double".into(), double)])?;
vm.mount_module("mod:main", "export {double as tick} from 'pipit:core';")?;
vm.call_export("mod:main", "tick", &[Value::Int(21)])?;
# Ok(()) }
```

## 打包协议

`build_bundle(dir, "main.mjs", &options)` 只读取静态闭包。先规范化换行并逐模块真实编译；通过固定探针模块收集编译器已解码的静态请求，在加载阶段强制停止，**不会运行输入模块**。支持重导出、循环、转义和多行导入；导出绑定是否匹配由运行时链接检查。动态 `import()` 不扩展静态图，仅可访问已挂载的模块。经典脚本可用 `compile_script_image` 单独输出供同版本底层 core 加载的镜像；0.6 没有公开的 ES 模块字节码序列化接口，PJS1 不包含该镜像。

PJS1 = 魔数 + 入口 + 元数据表 + 模块表（名称、LF 源码、静态请求集合）+ 前述全部字节的 32 字节 BLAKE3。字符串为长度加 UTF-8，表和集合为计数加按键升序排列的元素；整数均为 u32 小端。默认源文件累计 4 MiB，包和单实例挂载源码各限 16 MiB、64 模块、256 个元数据键、每模块 256 种请求。拒绝截断、重复、乱序和尾随数据。校验和检错不验签；分发方须另验来源。目录打包使用稳定的输入快照，勿与不可信写入者共享可变目录。

只接受 `./` 相对导入及明确授权的 `pipit:*` / `mod:*`；名称使用 ASCII 字母、数字、点、横线、下划线及目录分隔符 /，不支持父级、绝对路径、URL 或目录外符号链接。外部名称需列入 `BuildOptions::external_modules`，并在 `load_bundle` 前注册。加载重新比对静态请求，拒绝重名；所有挂载在同一 VM 内共享权限。

## 运行边界

- 每个信任域新建一个 `JsRuntime`（即 `JsRealm`），不要跨实例传对象。未安装系统助手；不提供文件、网络、进程、睡眠或环境变量接口。`PipitHost` 控制时钟、随机种子和预算。`take_logs` 取走最近 N 条结构化日志，每条至多 32 个参数、4096 UTF-8 字节。
- `eval_module` 返回实时命名空间。顶层 await 返回 `Pending` 时，按帧有限次 `drain_jobs(max_jobs)` 后重试。任务 FIFO，不隐式排空。`register_fn` 直接注册全局函数；模块函数使用 `function`。可信回调可捕获状态，必须自行限制参数、内存和时间，不阻塞、不 panic。使用 unwind 时回调 panic 转为 Host 错误并停用该实例；不捕获 abort 或进程级 OOM。
- `array_buffer` 复制输入，`static_buffer` 借用静态字节直到首次写入；`with_bytes` 在普通 ArrayBuffer 上就地读（共享缓冲会复制），闭包不得重入。`float32_array` / `read_f32` 使用小端批量转换，保留子视图边界，不承诺零拷贝。
- 预算限制 VM 保留堆、寄存器栈及原生重入深度。中断由引擎安全点触发（约每千次回边或调用一次，不是精确指令计数），不可由脚本捕获。墙钟超时默认关闭；启用后也在调用返回时检查，不回滚副作用。栈和堆不足可被 JS 捕获，未捕获时映射为结构化错误。宿主源码、编译器临时内存、原生函数和进程 RSS 不受 VM 堆上限保证；不可中断的原生操作没有抢占式时限。对恶意输入需要进程级绝对限额时应在受限进程中运行。
