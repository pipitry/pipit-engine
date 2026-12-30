use pipit_mod::*;
use std::collections::BTreeMap;

fn sample(id: &str) -> Manifest {
    Manifest::parse(&format!(
        r#"id="{id}"
name="Example"
version="1.2.0"
api_version="1"
capabilities=["sim.content"]
[entrypoints]
sim="main.js""#
    ))
    .unwrap()
}
#[test]
fn rejects_invalid_ids_and_graphs() {
    for id in [
        "empty", ":a", "A:x", "a:b:c", "a:../b", "a:/x", "a:a//b", "a:.", "a:x\\b",
    ] {
        assert!(ResourceId::parse(id).is_err(), "{id}");
    }
    let mut a = sample("a");
    let mut b = sample("b");
    let load = |mods: Vec<Manifest>| ModLoader::resolve(mods.into_iter().map(|m| (m, [1; 32])));
    assert!(matches!(
        load(vec![a.clone(), a.clone()]),
        Err(ModError::Duplicate(_))
    ));
    a.dependencies.required.insert("b".into(), "^1".into());
    assert!(matches!(
        load(vec![a.clone()]),
        Err(ModError::Missing { .. })
    ));
    b.version = "2.0.0".into();
    assert!(matches!(
        load(vec![a.clone(), b]),
        Err(ModError::Incompatible { .. })
    ));
    b = sample("b");
    b.dependencies.conflicts.insert("a".into(), "*".into());
    assert!(matches!(
        load(vec![a.clone(), b]),
        Err(ModError::Conflict { .. })
    ));
    let mut b = sample("b");
    b.dependencies.optional.insert("a".into(), "*".into());
    assert!(matches!(load(vec![a,b]),Err(ModError::Cycle(ids)) if ids==["a","b","a"]));
}
#[test]
fn stable_topology_and_content_identity() {
    let mut a = sample("a");
    a.dependencies.optional.insert("z".into(), "~1.2".into());
    let b = sample("b");
    let z = sample("z");
    let order = |mods: Vec<Manifest>, hash| {
        ModLoader::resolve(mods.into_iter().map(|m| (m, [hash; 32]))).unwrap()
    };
    let first = order(vec![z.clone(), a.clone(), b.clone()], 1);
    assert_eq!(first.ids, ["b", "z", "a"]);
    assert_eq!(
        first.digest,
        order(vec![b.clone(), a.clone(), z.clone()], 1).digest
    );
    assert_ne!(first.digest, order(vec![b, a, z], 2).digest);
}
#[test]
fn lifecycle_tags_and_priority() {
    let id = ResourceId::parse("ore:blue").unwrap();
    let tag = TagId::parse("#ore:gems").unwrap();
    let mut reg = Registry::default();
    assert!(reg.register("ore", id.clone(), 0).is_err());
    reg.advance(Phase::Construct).unwrap();
    reg.advance(Phase::Register).unwrap();
    reg.register("ore", id.clone(), 0).unwrap();
    reg.tag(tag.clone(), id.clone()).unwrap();
    reg.advance(Phase::Modify).unwrap();
    reg.patch(&id, Priority::Highest, |v| *v *= 2).unwrap();
    reg.patch(&id, Priority::Low, |v| *v += 5).unwrap();
    reg.advance(Phase::Freeze).unwrap();
    assert_eq!(reg.get(&id), Some(&10));
    assert_eq!(reg.tags(&id).collect::<Vec<_>>(), [&tag]);
    assert!(matches!(
        reg.register("ore", id.clone(), 3),
        Err(ModError::Phase { .. })
    ));
    reg.advance(Phase::Runtime).unwrap();
    assert!(reg.tag(tag, id).is_err());
}
#[test]
fn cancellation_and_rollback() {
    let mut bus = EventBus::default();
    for (owner, priority) in [
        ("late", Priority::Low),
        ("bad", Priority::Highest),
        ("good", Priority::High),
    ] {
        bus.subscribe(owner, priority, ());
    }
    let mut faults = FaultIsolator::default();
    let mut e = Event::new(0);
    bus.dispatch(&mut e, &mut faults, |name, _, e| {
        e.payload += 1;
        if name == "bad" {
            return Err(ModError::Invalid("bad".into()));
        }
        e.cancel();
        Ok(())
    });
    assert_eq!(e.payload, 1);
    assert!(e.cancelled());
    assert!(faults.disabled("bad"));
}
#[test]
fn bounded_storage_overlay_and_archive() {
    let mut s = ScopedStorage::new(32);
    s.set("one", "a", vec![2]).unwrap();
    assert!(s.set("one", "a", vec![4; 32]).is_err());
    let s = ScopedStorage::restore(32, &s.encode().unwrap()).unwrap();
    assert_eq!(s.get("one", "a"), Some([2].as_slice()));
    assert!(s.get("two", "a").is_none());
    let mut overlay = VirtualOverlay::default();
    overlay.insert("one", "k", 1);
    overlay.insert("two", "k", 2);
    assert_eq!(overlay.lookup("k"), Some(("two", &2)));
    let bad = Archive::new(BTreeMap::from([("../file".into(), vec![])]));
    assert!(bad.is_err());
    let mut bytes = Archive::new(BTreeMap::from([("a".into(), vec![1, 2, 3])]))
        .unwrap()
        .encode();
    assert_eq!(Archive::decode(&bytes).unwrap().encode(), bytes);
    for length in 0..bytes.len() {
        assert!(Archive::decode(&bytes[..length]).is_err())
    }
    bytes[9] ^= 1;
    assert!(Archive::decode(&bytes).is_err());
}
