use pipit_ecs::{Bundle, Entity, Table};

pub fn assert_rejected<B: Bundle>(table: &mut Table<B>, id: Entity<B>) {
    let before = table.len();
    assert!(!table.contains(id));
    assert!(table.get(id).is_none());
    assert!(table.get_mut(id).is_none());
    assert!(table.despawn(id).is_none());
    assert_eq!(table.len(), before);
}
