use pipit_ecs::{Entity, Table};

fn main() {
    let mut points = Table::new();
    let handle = points.spawn((1_u32, 2_i32));
    let _: Entity<(i32, u32)> = handle;
}
