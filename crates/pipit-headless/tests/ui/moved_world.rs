use pipit_headless::{EngineRunner, ecs::Schedule};
use std::time::Duration;

fn main() {
    let world = String::new();
    let plan = Schedule::<_, _, ()>::new([0]).unwrap();
    let _runner = EngineRunner::new(Duration::ZERO, world, plan);
    drop(world);
}
