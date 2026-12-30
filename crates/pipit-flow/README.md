# pipit-flow

纯 Rust、仅依赖 `serde`。直接依赖本包，或启用 `pipit-engine` 的 `flow` 特性并使用 `pipit_engine::flow`。宿主提供仿真步数、事件和原生回调；不安装系统，不读取墙钟。

## 平面规则

`dispatch` 借用宿主自己的表。按声明顺序筛选事件，检查**当下**状态；命中后先扣一步预算，再调用条件与动作。返回 `Ok(true)` 才应用目标状态，`Ok(false)` 跳过，错误立即中止。每行至多执行一次，即使迁移到了之前的状态。`State` 初值为 0，存档为 `u32`。

```rust
use pipit_flow::{Budget, Route, State, dispatch};

let mut state = State::default();
let mut budget = Budget::new(8);
let rules = [("open", 0, 1), ("close", 1, 0)];
dispatch(&rules, &mut state, &mut budget,
    |&(event, from, to)| (event == "open").then_some(Route {
        from: Some(from), to: Some(to),
    }),
    |_, budget| { budget.spend()?; Ok::<_, &'static str>(true) },
).unwrap();
assert_eq!(state.current(), 1);
```

## 可挂起流程

用 `Node<动作, 事件, 条件>` 定义流程，`Host` 实现条件判断与动作。可直接构造或由宿主反序列化，例如 `Node<String, String, String>` 的 RON：

```ron
Sequence([
    WaitEvent("start"),
    Parallel([
        Repeat(times: 2, body: Sequence([Wait(5), Action("pulse")])),
        Branch(when: "ready", yes: Transition(1), no: Wait(1)),
    ]),
    Finish,
])
```

- `Flow::new(revision, root)` 接受最多 32 层、4096 个节点；组不能为空，等待步数和重复次数为正 `u32`。宿主限制输入大小、反序列化深度并校验业务值。定义变更时更新唯一修订号。
- `flow.start()` 创建独立实例。`runner.advance(ticks, event, &mut budget, &mut host)` 先在区间起点处理即时节点和可选事件，再推进到区间终点（含）。事件由第一个匹配的等待消费，不缓存。`ticks = 0` 不推进计时。每次访问节点扣一步预算，宿主可在动作内继续扣减同一预算。
- `Sequence` 串行，`Parallel` 按最近到期时间同步推进所有分支，同时到期按声明顺序，共享 `runner.state()`。所有分支完成才继续；`Finish` 立即终止整个流程。`Branch` 仅在进入时选择一次。`Transition` 更新与平面规则相同的状态寄存器。
- `runner.snapshot()` 可序列化为 `Snapshot`；`flow.restore(snapshot)` 核对修订、挂起路径和计数器。宿主同步保存世界及事件来源。错误不回滚已经执行的动作或表项；需要原子性时使用宿主事务。失败的流程实例不能续跑，须从提交前快照恢复。

## 验证

```sh
cargo test --locked -p pipit-flow
cargo check --locked -p pipit-engine --no-default-features --features flow
```

## License

Licensed under [MITNC-1.0](LICENSE).
