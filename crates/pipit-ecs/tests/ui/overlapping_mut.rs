use pipit_ecs::Table;

fn main() {
    let mut table = Table::new();
    let handle = table.spawn((0_u32,));
    let row = table.get_mut(handle).unwrap();
    let (_, (values,)) = table.view_mut();
    *row.0 = values[0];
}
