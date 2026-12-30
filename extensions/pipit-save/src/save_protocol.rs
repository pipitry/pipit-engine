//! 存储层提供按新到旧的两代校验结果，只有普通文档损坏才允许读取下一代。

pub const MAX_INTEGER_KEY: i64 = (1_i64 << 53) - 1;

pub fn integer_key(value: i64) -> Option<f64> {
    (-MAX_INTEGER_KEY..=MAX_INTEGER_KEY)
        .contains(&value)
        .then_some(value as f64)
}

pub fn supported(version: u32, current: u32) -> bool {
    version <= current
}

pub enum Generation<T, E> {
    Missing,
    Future(E),
    Tombstone(Result<(), E>),
    Document(Result<T, E>),
}

pub fn load_two<T, E>(
    mut read: impl FnMut() -> Result<Generation<T, E>, E>,
) -> Result<Option<(T, bool)>, E> {
    let mut failure = None;
    for _ in 0..2 {
        match read()? {
            Generation::Missing => break,
            Generation::Future(error) | Generation::Tombstone(Err(error)) => return Err(error),
            Generation::Tombstone(Ok(())) => break,
            Generation::Document(Ok(value)) => return Ok(Some((value, failure.is_some()))),
            Generation::Document(Err(error)) => {
                failure.get_or_insert(error);
            }
        }
    }
    failure.map_or(Ok(None), Err)
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(3)]
fn fallback_respects_deletions_and_versions() {
    // 0 缺失，1 墓碑，2 损坏墓碑，3 损坏数据，其余为可用数据。
    let (a, b, va, vb, current): (u8, u8, u32, u32, u32) = kani::any();
    let mut reads = 0;
    let result = load_two(|| {
        let (tag, version) = if reads == 0 { (a, va) } else { (b, vb) };
        reads += 1;
        Ok(if tag == 0 {
            Generation::Missing
        } else if !supported(version, current) {
            Generation::Future(1)
        } else if tag == 1 {
            Generation::Tombstone(Ok(()))
        } else if tag == 2 {
            Generation::Tombstone(Err(2))
        } else if tag == 3 {
            Generation::Document(Err(3))
        } else {
            Generation::Document(Ok(tag))
        })
    });
    assert_eq!(reads, if a == 3 && va <= current { 2 } else { 1 });
    let (tag, v) = if reads == 1 { (a, va) } else { (b, vb) };
    if tag != 0 && v > current {
        assert_eq!(result, Err(1));
    } else if tag == 2 {
        assert_eq!(result, Err(2));
    } else if tag >= 4 {
        assert_eq!(result, Ok(Some((tag, reads == 2))));
    } else if reads == 2 {
        assert_eq!(result, Err(3));
    } else {
        assert_eq!(result, Ok(None));
    }
    kani::cover!(matches!(result, Ok(Some((_, true)))));
    kani::cover!(a == 1 && b >= 4 && result == Ok(None));
    kani::cover!(a == 2 && result == Err(2));
    kani::cover!(a >= 4 && b >= 4 && result == Err(1));
    kani::cover!(reads == 2 && result == Err(1));
    kani::cover!(reads == 2 && b == 1 && result == Err(3));
}

#[cfg(kani)]
#[kani::proof]
fn integer_keys_round_trip_exactly() {
    let value: i64 = kani::any();
    let encoded = integer_key(value);
    assert_eq!(encoded.is_some(), value.unsigned_abs() < (1_u64 << 53));
    if let Some(n) = encoded {
        assert_eq!(n as i64, value);
    }
    kani::cover!(encoded.is_some() && value == MAX_INTEGER_KEY);
    kani::cover!(encoded.is_some() && value == -MAX_INTEGER_KEY);
    kani::cover!(encoded.is_none() && value == i64::MIN);
    kani::cover!(encoded.is_none() && value == MAX_INTEGER_KEY + 1);
}

/// 树状快照的捕获预算。根和每个值各计一次，表键不计。
/// 深度限制只防深链，节点上限还要约束浅而宽的表在读档时的遍历成本。
pub const MAX_STATE_NODES: usize = 100_000;

/// Borrowed tree visitor shared by snapshot validators. No interpreter, JSON or ECS dependencies.
pub trait StateValue {
    fn check_node(&self, budget: &mut StateBudget, depth: usize) -> Result<(), &'static str>;
}
pub struct StateBudget {
    remaining: usize,
}
impl StateBudget {
    pub fn visit(&mut self, value: &impl StateValue, depth: usize) -> Result<(), &'static str> {
        if depth > 64 || self.remaining == 0 {
            return Err("ctx.state 超过深度或元素上限");
        }
        self.remaining -= 1;
        value.check_node(self, depth)
    }
}
pub fn validate_state(value: &impl StateValue) -> Result<(), &'static str> {
    StateBudget {
        remaining: MAX_STATE_NODES,
    }
    .visit(value, 0)
}

#[test]
fn state_budget_includes_the_root_at_exactly_one_hundred_thousand_nodes() {
    struct Tree(usize);
    impl StateValue for Tree {
        fn check_node(&self, budget: &mut StateBudget, depth: usize) -> Result<(), &'static str> {
            for _ in 0..self.0 {
                budget.visit(&Tree(0), depth + 1)?;
            }
            Ok(())
        }
    }
    assert_eq!(validate_state(&Tree(99_999)), Ok(()));
    assert!(validate_state(&Tree(100_000)).is_err());
}
