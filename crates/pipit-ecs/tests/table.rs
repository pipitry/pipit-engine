use pipit_ecs::Table;

mod support;

#[test]
fn middle_removal_moves_all_columns_and_repairs_the_reverse_map() {
    struct Label(String);
    let mut table = Table::new();
    let [a, b, c, d] = [1u8, 2, 3, 4].map(|i| table.spawn((i, Label(i.to_string()), i % 2 == 0)));
    let (number, label, even) = table.despawn(b).unwrap();
    assert_eq!((number, label.0.as_str(), even), (2, "2", true));

    let (ids, (numbers, labels, flags)) = table.view();
    assert_eq!(ids, [a, d, c]);
    assert_eq!(numbers, [1, 4, 3]);
    assert_eq!(labels[1].0, "4");
    assert_eq!(flags, [false, true, false]);
    table.get_mut(d).unwrap().1.0.push('!');
    assert_eq!(table.despawn(d).unwrap().1.0, "4!");
    assert_eq!(table.get(c).unwrap().1.0, "3");
    assert_eq!(table.despawn(c).unwrap().0, 3);
    assert_eq!(table.despawn(a).unwrap().0, 1);
    assert!(table.is_empty());
}

#[test]
fn foreign_and_dropped_tables_have_distinct_identity_even_at_the_same_slot() {
    let mut first = Table::new();
    let other = first.spawn((10,));
    let mut second = Table::new();
    let local = second.spawn((20,));
    assert_eq!(other.slot(), local.slot());
    assert_eq!(other.generation(), local.generation());
    assert_ne!(other, local);
    support::assert_rejected(&mut second, other);
    assert_eq!(second.get(local), Some((&20,)));

    drop(first);
    let mut replacement = Table::new();
    let fresh = replacement.spawn((30,));
    let mut moved = replacement;
    support::assert_rejected(&mut moved, other);
    assert_eq!(moved.get(fresh), Some((&30,)));
}

#[test]
fn wide_schema_keeps_zero_sized_repeated_and_borrowed_columns_distinct() {
    let text = String::from("borrowed");
    let mut table = Table::default();
    let id = table.spawn(((), 1, 2, 3, 4, 5, 6, text.as_str()));
    let (_, (markers, a, b, c, d, e, f, labels)) = table.view_mut();
    assert_eq!(markers.len(), labels.len());
    for column in [a, b, c, d, e, f] {
        column[0] *= 2;
    }
    assert_eq!(
        table.despawn(id),
        Some(((), 2, 4, 6, 8, 10, 12, "borrowed"))
    );
}
