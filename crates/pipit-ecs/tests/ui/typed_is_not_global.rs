use pipit_ecs::{EntityId, Table};

fn main() {
    let row = Table::new().spawn((1_u32,));
    let _: EntityId = row;
}
