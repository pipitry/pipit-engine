use pipit_engine::prelude::ecs::Table;

fn main() {
    let mut world = Table::<(i32, i32)>::with_capacity(1);
    let id = world.spawn((3, 4));
    let (x, y) = world.get(id).unwrap();
    println!("position=({x},{y})");
}
