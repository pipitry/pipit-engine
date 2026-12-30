use pipit_ecs::World;

fn main() {
    let mut world = World::new();
    let mut saved = None;
    let query = world.query2_mut::<u8, u16>().unwrap();
    query.for_each(|(_, x, _)| saved = Some(x));
}
