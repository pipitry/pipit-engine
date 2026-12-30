# pipit-headless

调用者传入绝对时间、世界和已注册的 `ecs::Schedule`。生产代码只依赖 `pipit-core` 和 `pipit-ecs`；不读时钟、不创建线程或设备、不等待、不提交图形命令。新增系统可在构造前注册到任意已声明阶段，共享数据和插件状态留在调用者的世界类型里。[完整示例](examples/headless.rs)用两个阶段更新并采样同一张实体表。

```rust
use pipit_headless::{EngineRunner, WakeEvent, WakePolicy, clock, ecs::Schedule};
use std::time::Duration;

let mut schedule = Schedule::<_, u64, ()>::new(["step"]).unwrap();
schedule.add_system("step", "count", |n| { *n += 1; Ok(()) }).unwrap();
let mut runner = EngineRunner::new(Duration::ZERO, 0, schedule);
let frame = runner.advance(clock::elapsed(3), WakePolicy::Reactive, WakeEvent::Idle,
    |_| unreachable!()).unwrap();
assert_eq!((frame.ticks(), *runner.world()), (3, 3));
assert_eq!(frame.feedback(), None);
assert_eq!(frame.next_wake(), Some(clock::elapsed(4)));
```

## 时间与失败

- `advance` 每步运行一次完整调度。沿用 `clock` 的初始舍入、整数累积和消费。每次活动间隔最多计入 `clock::elapsed(clock::MAX_STEPS)`（800 ms，48 步），保留已有不足一步的余量，丢弃超时部分；用同一时间再次调用不会继续补帧。回退返回 `TimeReversed`，不改变时间基准、世界或唤醒状态。
- 进入、处于、离开冻结模式的间隔都不计时，保留小数余量；切换两个活动模式不会停表。系统首错返回本批已完成步数和原始 `SystemError`，不继续执行、不回滚写入、不处理本次事件、不调用绘制回调。此后返回 `Halted`。通过 `world_mut()` 修复后显式 `recover()`；未完成的批次和余量作废，下次有效调用只重新定时，之后从第一阶段开始。必要时重发事件。恢复调度不会解除已有表面退避。

## 唤醒与反馈

| `WakePolicy` | 模拟 | 无新事件时的绘制需求 |
| --- | --- | --- |
| `Continuous` | 60 Hz | 冷启动或本批有步进时请求一次 |
| `Reactive` | 60 Hz | 不自动请求，纯模拟可用 |
| `StaticSleep` | 冻结 | 干净时没有请求，也没有定时唤醒 |
| `OccludedThrottle` | 冻结 | 冷启动探测，之后每秒至多一次常规探测 |

`next_wake()` 是模拟和绘制两者较早的**绝对**期限，宿主可提前派发事件；没有可表示的期限时返回 `None`，等待外部事件。所有时间戳以同一 `Duration` 原点计。普通 `Dirty` 会合并并保持到可画时，受最短请求间隔限制（通常为 1/60 秒向下取整，遮挡时为 1 秒）。失焦 `Input` 与 `Idle` 等价；有焦点的输入可以立即请求。多事件先滤掉失焦输入，再按真实 `SurfaceRestored`、有效输入、脏帧、空闲的顺序选择。

调用同步 `FnOnce(&W)` 才是请求，`feedback() == None` 表示没有请求。回调应如实报告 `NotSubmitted`、`SubmittedInvisible` 或 `Presented`，仅最后一种清除需求。前两种从本次时间起退避整 1 秒，到期自动重试；输入、脏帧、模式切换都不能打断或延长退避。只有宿主确认表面确实恢复后才发送 `SurfaceRestored`。退避不冻结活动模拟；回调运行在所有成功步进之后，不允许迟到或重复回执。

## 编译期边界

不能把提交意图当作反馈：

```compile_fail,E0308
use pipit_headless::{EngineRunner, WakeEvent, WakePolicy, ecs::Schedule};
use std::time::Duration;
let schedule = Schedule::<_, (), ()>::new([0]).unwrap();
let mut runner = EngineRunner::new(Duration::ZERO, (), schedule);
runner.advance(Duration::ZERO, WakePolicy::Continuous, WakeEvent::Idle, |_| true).unwrap();
```

不能改写引擎的唤醒期限：

```compile_fail,E0616
fn forge_deadline(mut frame: pipit_headless::Frame) {
    frame.next_wake = None;
}
```

## 验证

`tests/ui` 用 `trybuild` 核对锁定工具链的拒编诊断；另有上述 `compile_fail` 文档测试。

在提供工作区依赖与 lint 的工作区中运行：

```sh
cargo run --locked -j 2 -p pipit-headless --example headless
cargo test --locked -j 2 -p pipit-headless
cargo test --locked -j 2 -p pipit-headless --test model -- --nocapture
cargo test --locked -j 2 --release -p pipit-headless --test steady_state -- --nocapture
cargo kani -p pipit-headless --lib --output-format terse --jobs 2
```

- `model` 以 50 ms 为单位，用独立的整数步数和请求时间模型逐步对照 13 种操作的全部五步序列。纳秒级边界、时间回退和系统中止另有测试。
- `allocation-counter` 仅用于测试线程的分配探针。预热后的测量包括测试系统和模拟的宿主反馈，不包括表预留、系统注册、外部插件或真实设备。分配次数不是耗时或功耗指标。
- Kani 0.68.0 独立核对 4 个纯规则证明的 15 个可达见证：`runner::bounded_batch` 3、`runner::earliest_tick_deadline` 2、`wake::ordinary_demand_is_paced` 5、`wake::retry_precedes_input` 5。它们不证明任意用户系统或真实设备的行为。

Licensed under [MITNC-1.0](LICENSE).
