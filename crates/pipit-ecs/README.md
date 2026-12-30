# pipit-ecs

纯 Rust、仅用标准库。固定组合可用 `Table<B>`，动态挂载可用 `World`。两者都能独立使用或作为 `Schedule` 的状态，宿主决定执行时机。

```rust
use pipit_ecs::{Schedule, Table};

struct Position(i32);
struct Velocity(i32);
type Bodies = Table<(Position, Velocity)>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase { Integrate, Check }

let mut bodies = Bodies::with_capacity(64);
let id = bodies.spawn((Position(2), Velocity(3)));
let mut tick = Schedule::<Phase, Bodies, &'static str>::new([
    Phase::Integrate, Phase::Check,
]).unwrap();
tick.add_system(Phase::Check, "bounds", |world| {
    let (_, (positions, _)) = world.view();
    if positions.iter().any(|p| p.0 > 100) { return Err("out of bounds"); }
    Ok(())
}).unwrap();
tick.add_system(Phase::Integrate, "advance", |world| {
    let (_, (positions, velocities)) = world.view_mut();
    for (p, v) in positions.iter_mut().zip(velocities) { p.0 += v.0; }
    Ok(())
}).unwrap();

tick.run(&mut bodies).unwrap();
let (position, _) = bodies.get(id).unwrap();
assert_eq!(position.0, 5);
let (position, _) = bodies.despawn(id).unwrap();
assert_eq!(position.0, 5);
assert!(!bodies.contains(id));
```

## 约定

- `Table<B>` 的 `B` 为 1–8 元组，每个位置单独一个连续列。同一行的组件一起增删；用不同表表示不同组合，不做动态挂载、自动迁移或跨表联查。`view` / `view_mut` 同时返回只读句柄列和等长组件切片；切片索引不是身份。删除时末行补位，遍历顺序由操作序列决定，不保持插入顺序。
- `Entity<B>` 只在签发它的表内有效。`get`、`get_mut`、`despawn` 对过期和同型外表句柄均返回 `None`。槽按后进先出复用，代次从 0 递增，删除末代时永久退役。每表最多 `u32::MAX` 个槽（含退役槽）。表标识由进程内计数器分配，耗尽则拒绝构造并 panic；不要把句柄、哈希或调试输出当作存档或可重放顺序键。
- `Schedule<P, W, E>` 要求非空、无重复的阶段序列。系统是 `fn(&mut W) -> Result<(), E>`，状态放进 `W`。必须在已声明的阶段内注册，阶段内名称唯一。执行按阶段声明顺序、阶段内注册顺序串行进行，允许空阶段；系统写入立即可见。首个错误携带阶段、系统名及原始错误返回，不回滚、不续跑。下一次 `run` 从头开始。输入顺序和系统自身的确定性由调用者负责。
- `with_capacity(n)` 或 `reserve(additional)` 为所有列和槽预留空间。只要插入前 `len() < capacity()`，增删、查找、切片遍历及已注册调度本身不分配堆内存。退役可能降低容量；组件构造、析构及系统自己的分配不计在此保证内。

## 动态世界

```rust
use pipit_ecs::{MessageCursor, ScopeId, World};

struct Distance(i32);
struct Speed(i32);
let mut world = World::new();
let mut queue = world.commands();
let id = queue.spawn_empty().unwrap();
queue.insert(id, Distance(4));
queue.insert(id, Speed(2));
assert!(!world.is_alive(id));
assert!(queue.apply(&mut world));

let since = world.change_tick();
world.advance_tick();
world.query2_mut::<Distance, Speed>().unwrap().for_each(|(_, mut d, s)| {
    d.0 += s.0;
    assert!(d.is_changed(since));
    assert!(!s.is_changed(since));
});
assert_eq!(world.get::<Distance>(id).unwrap().0, 6);

let scope = ScopeId(1);
world.register_scoped_messages::<i32>(scope);
let mut cursor = MessageCursor::new();
world.send_message(6);
world.update_all_messages();
assert!(cursor.read(world.messages::<i32>().unwrap()).copied().eq([6]));
world.clear_scope(scope);
assert_eq!(world.send_message(7), 1);
assert!(cursor.read(world.messages().unwrap()).copied().eq([7]));
```

- `EntityId` 只由 `Entities` 签发，不能从表句柄或数字构造。`to_bits()` 是单个世界内稳定的代次、槽位排序键，不含进程内归属标识。末代槽再次分配时报 `GenerationExhausted` 并永久退役；无空槽可用且达上限时报 `SlotsExhausted`。
- `for_each_alive` 按槽号升序访问所有存活实体，包括没有组件的实体。回调可通过 `Commands` 预留新实体；预留未激活时不参与遍历。`collect_alive_into` 用相同顺序覆盖调用方的向量，容量够用时不分配。
- `SparseSet<T>` 按槽定位并校验完整身份，删除时用末行补位。独立使用时调用方管理实体存活；世界只允许给已激活的本地实体挂载组件。`query` / `query2` / `query3` 按第一列稠密顺序遍历交集。多列可变借用通过 `get_disjoint_mut` 分离列；`get_mut` 借一行，`for_each` 逐行借出，不生成临时引用表。重复类型返回 `OverlapError`，缺列按空交集处理。
- `query2_opt_mut` / `query3_opt_mut` 只要求前一列 / 前两列存在，末列未注册或该行缺值时返回 `None`，不跳过该行。单行优先使用 `get2_opt_mut_tracked` / `get3_opt_mut_tracked`，与批量查询一样返回 `Mut`。仅在需要裸引用且不依赖变更检测时使用 `get2_opt_mut` / `get3_opt_mut`：裸引用的读写均不更新刻度。
- `World` 从 `Tick(1)` 开始，`since` 为开区间下界。要区分前后两次写入须显式 `advance_tick()`。替换保留首次添加刻度；删除后重挂是新添加。`Mut` 可变解引用才记变更，相等时 `set_if_neq` 不写。`resource_scope` 借出裸可变引用，归还按写入计；正常返回或展开栈时都恢复原资源，闭包留下的替代值优先。
- 移除记录持续到 `rotate_removed()`。`on_insert` 观察新值（含替换），`on_remove` 观察已摘下的值。销毁实体按组件列首次注册顺序，同列按钩子注册顺序调用。钩子不能重入世界，可捕获独立命令缓冲留待之后应用。
- `Commands` 仅绑定签发世界的分配器，不长期借用世界。预留属于世界，任一缓冲 `apply` 都先激活该世界全部预留，再按入队顺序执行；目标世界不符则返回 `false` 且保持队列。按具体闭包类型复用存储，同类型多次入队也保持全局顺序。
- 由宿主每帧调用一次 `update_all_messages()`，与追帧步数、变更时钟和命令提交相互独立。`current` / `iter_current` 只查看本帧。各读者用独立的 `MessageCursor<T>`，只消费实际迭代的消息；`is_empty` 不推进，`clear` 只跳过该读者的未读消息。`messages_mut_existing` 不创建流；`drain_preserving_cursors` 按发送顺序排空两帧，保留序号和容量。
- `reset_scope`（亦可用 `clear_scope`）按登记顺序清空已有消息，并对现有资源执行 `register_scoped_resource` 的移除或 `register_scoped_reset` 的默认值覆写。同一作用域同一资源最后一次登记生效，不改变执行顺序。覆写刷新变更刻度、保留添加刻度；未安装、已移除或借出中的资源不会触发默认构造。

## 编译期边界

不同组件组合的句柄不可互换：

```compile_fail,E0308
use pipit_ecs::Table;
let mut a = Table::<(u32, i32)>::new();
let b = Table::<(i32, u32)>::new();
let id = a.spawn((1, 2));
b.get(id);
```

活跃列借用不能跨结构变更：

```compile_fail,E0499
use pipit_ecs::Table;
let mut t = Table::<(u32,)>::new();
let id = t.spawn((1,));
let (_, (values,)) = t.view_mut();
t.despawn(id);
values[0] = 2;
```

不同世界的系统不能混入同一调度：

```compile_fail,E0308
use pipit_ecs::Schedule;
fn step(_: &mut u64) -> Result<(), ()> { Ok(()) }
let mut schedule = Schedule::<_, u32, ()>::new([0]).unwrap();
schedule.add_system(0, "step", step).unwrap();
```

## 验证

`tests/ui` 用 `trybuild` 核对锁定工具链的拒编诊断；另有上述 `compile_fail` 文档测试。

在包含本包并提供工作区 lint 配置的工作区中运行：

```sh
cargo test -j 2 -p pipit-ecs
cargo test -j 2 --release -p pipit-ecs --test steady_state -- --nocapture
```

`model` 用按行存储的参考模型穷举五种操作的全部七步序列（78,125 条），逐步检查稠密顺序、列值、句柄定位及失效。代次耗尽测试直接把内部计数推进到倒数第二代，再通过正常接口删除和复用。

`steady_state` 使用仅存在于测试二进制中的 `allocation-counter` 探针，统计当前线程的分配调用（含零初始化和扩容）。预留 256 行并注册系统后，分别测量初次填表和 4,096 轮调度，每轮更新所有行、交换删除首行、复用槽并查验新旧句柄。Forge release 实测 `control=2 fill=0 steady=0`；正控为单独的向量创建及扩容。测量包含上述两个测试系统，不含预留和注册，不代表其他回调也不分配。

动态世界探针预热四帧后连续执行 1,000 帧，覆盖 256 行读写、必需与可选列联查、存活实体遍历与收集、预留与销毁、含捕获的命令、资源借出与作用域重置、双读者、本帧查看、排空和轮转。零分配以已注册的类型和已预热的容量为界；新增类型、提高槽位或队列峰值、用户回调或默认构造自行分配不在保证内。

## License

Licensed under [MITNC-1.0](LICENSE).
