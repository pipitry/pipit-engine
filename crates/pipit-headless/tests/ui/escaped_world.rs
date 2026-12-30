use pipit_headless::{EngineRunner, ecs::Schedule};
use std::time::Duration;

fn main() {
    let view = {
        let plan = Schedule::<_, _, ()>::new([0]).unwrap();
        let runner = EngineRunner::new(Duration::ZERO, 1_u64, plan);
        runner.world()
    };
    assert_eq!(*view, 1);
}
