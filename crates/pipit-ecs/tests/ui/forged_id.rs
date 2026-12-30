use pipit_ecs::EntityId;

fn main() {
    let _ = EntityId {
        slot: 0,
        generation: 0,
        owner: 0,
    };
}
