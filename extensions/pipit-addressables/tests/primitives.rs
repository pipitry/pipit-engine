#![forbid(unsafe_code)]
use pipit_addressables::{
    NativeImage, RgbaPage,
    decoder::{DecodedAsset, DecoderRegistry},
    native_geometry::{URect, UVec2},
    readiness::{
        CameraActivity::*, CameraId, ReadinessReceipt, ReadinessTracker, ResourceStage::*,
    },
    store::{
        AssetEvent::*,
        AssetStore, CycleDetected, DependencyGraph,
        LoadState::{Failed as LoadFailed, Loaded, Loading, NotLoaded},
    },
};
use std::{io, sync::Arc};

#[test]
fn native_identity_is_independent_of_the_host_and_codec() {
    let rect = URect::new(0, 0, 1, 2);
    assert!(RgbaPage::new(UVec2::splat(u32::MAX), vec![0]).is_err());
    let page = Arc::new(RgbaPage::new(rect.size(), vec![1; 8]).unwrap());
    assert!(page.get_pixel(1, 0).is_none());
    let mut store = AssetStore::new();
    let id = store.insert(NativeImage { page, rect });
    let native: URect = store.get(id).unwrap().rect;
    assert_eq!(native, rect);
}

#[test]
fn pins_prevent_removal_and_ids_cannot_escape_the_store_or_generation() {
    struct Value;
    let mut a = AssetStore::new();
    let mut b = AssetStore::new();
    let id = a.insert_with_address("item", Value).unwrap();
    let other = b.insert(Value);
    assert_eq!(a.insert_with_address("item", Value), Err(id));
    assert!(!a.contains(other));
    assert!(b.get(id).is_none() && b.get_mut(id).is_none() && b.remove(id).is_none());
    assert!(b.events(&mut a.cursor()).is_none());
    let first = a.handle(id).unwrap();
    let second = first.clone();
    assert_eq!(a.handle_count(id), Some(2));
    drop(first);
    assert!(a.remove(second.id()).is_none());
    drop(second);
    assert_eq!(a.revision(), 1);
    assert!(a.remove(id).is_some());
    assert!(a.is_empty() && a.by_address("item").is_none());
    let replacement = a.insert(Value);
    assert_eq!(id.key().index, replacement.key().index);
    assert_ne!(id.key().generation, replacement.key().generation);
    assert!(a.get_mut(id).is_none() && a.handle(id).is_none() && a.remove(id).is_none());
    assert!(a.contains(replacement));
}

#[test]
fn independent_readers_resume_after_history_is_cleared() {
    let mut store = AssetStore::new();
    let mut early = store.cursor();
    let id = store.insert(1);
    let mut late = store.cursor();
    assert_eq!(store.events(&mut early).unwrap(), &[Added(id)]);
    *store.get_mut(id).unwrap() += 3;
    assert_eq!(store.asset_revision(id), Some(2));
    assert_eq!(store.events(&mut early).unwrap(), &[Modified(id)]);
    assert_eq!(store.events(&mut late).unwrap(), &[Added(id), Modified(id)]);
    let second = store.insert(5);
    assert_eq!(store.events(&mut early).unwrap(), &[Added(second)]);
    store.clear_events();
    assert_eq!(store.remove(id), Some(4));
    for reader in [&mut late, &mut early] {
        assert_eq!(store.events(reader).unwrap(), &[Removed(id)]);
        assert!(store.events(reader).unwrap().is_empty());
    }
    assert_eq!(store.revision(), 4);
    assert_eq!(store.asset_revision(second), Some(3));
    assert_eq!(store.asset_revision(id), None);
}

#[test]
fn transitive_state_includes_missing_shared_and_failed_nodes() {
    let mut graph = DependencyGraph::new();
    for (parent, dependency) in [(0, 1), (1, 3), (0, 2), (2, 3), (0, 2)] {
        graph.add_dependency(parent, dependency).unwrap();
        graph.set_state(parent, Loaded);
    }
    assert_eq!(graph.dependencies(&0), &[1, 2]);
    assert_eq!(graph.add_dependency(0, 0), Err(CycleDetected));
    assert_eq!(graph.add_dependency(3, 0), Err(CycleDetected));
    assert!(graph.dependencies(&3).is_empty());
    assert_eq!(graph.recursive_load_state(0), NotLoaded);
    graph.set_state(3, Loading);
    assert_eq!(graph.recursive_load_state(0), Loading);
    graph.set_state(3, Loaded);
    assert_eq!(graph.recursive_load_state(0), Loaded);
    graph.set_state(0, NotLoaded);
    assert_eq!(graph.recursive_load_state(0), NotLoaded);
    graph.set_state(3, LoadFailed("broken".into()));
    assert_eq!(graph.recursive_load_state(0), LoadFailed("broken".into()));
}

#[test]
fn decoder_errors_do_not_poison_the_cache() {
    let mut registry = DecoderRegistry::new();
    let mut store = AssetStore::new();
    registry.register(".BIN", |bytes: &[u8]| {
        let value = *bytes
            .first()
            .ok_or_else(|| io::Error::other("missing version"))?;
        Ok(DecodedAsset {
            value,
            dependencies: vec!["side".into()],
        })
    });
    assert_eq!(
        registry.decode("unknown", &[]).unwrap_err().kind(),
        io::ErrorKind::Unsupported
    );
    let load =
        |store: &mut AssetStore<_>, bytes: &[u8]| registry.decode_into(store, "item", "bin", bytes);
    assert_eq!(
        load(&mut store, &[]).unwrap_err().to_string(),
        "missing version"
    );
    assert!(store.is_empty());
    let id = load(&mut store, &[3]).unwrap();
    assert_eq!(load(&mut store, &[]).unwrap(), id);
    assert_eq!(store.dependencies(id).unwrap(), &["side"]);
    assert_eq!(store.remove(id), Some(3));
    assert_ne!(load(&mut store, &[4]).unwrap(), id);
}

#[test]
fn uploads_and_submissions_cannot_cross_preparations() {
    let mut tracker = ReadinessTracker::default();
    let cameras = [
        (CameraId(1), Active),
        (CameraId(2), Active),
        (CameraId(3), Dormant),
    ];
    let mut old = tracker.generation();
    for _ in 0..2 {
        let generation = tracker.prepare(["data", "page"], cameras);
        assert!(generation > old && !tracker.is_ready());
        let receipt = ReadinessReceipt {
            generation,
            camera: CameraId(1),
            activation: tracker.camera_activation(CameraId(1)).unwrap(),
            frame: 7,
        };
        assert!(!tracker.submit(receipt));
        for name in ["page", "data"] {
            assert_eq!(tracker.stage(name), Some(&PendingRead));
            assert!(!tracker.advance(generation, name, Decoded));
            assert!(tracker.advance(generation, name, Read));
            assert!(!tracker.advance(generation, name, Uploaded { generation }));
            assert!(tracker.advance(generation, name, Decoded));
            assert!(!tracker.advance(old, name, Uploaded { generation }));
            assert!(!tracker.advance(generation, name, Uploaded { generation: old }));
            assert!(!tracker.submit(receipt));
            assert!(tracker.advance(generation, name, Uploaded { generation }));
        }
        assert!(!tracker.submit(ReadinessReceipt {
            generation: old,
            ..receipt
        }));
        assert!(tracker.receipt(CameraId(1)).is_none());
        assert!(tracker.submit(receipt));
        assert!(!tracker.is_ready());
        assert!(tracker.submit(ReadinessReceipt {
            camera: CameraId(2),
            activation: tracker.camera_activation(CameraId(2)).unwrap(),
            ..receipt
        }));
        assert!(tracker.is_ready());
        old = generation;
    }
    tracker.set_camera(CameraId(3), Active);
    assert!(!tracker.is_ready());
    tracker.set_camera(CameraId(3), Dormant);
    assert!(tracker.is_ready());
    assert!(tracker.advance(old, "data", Failed("lost".into())));
    assert!(!tracker.is_ready());
    assert!(!tracker.advance(old, "data", Uploaded { generation: old }));
}

#[test]
fn reactivation_rejects_replays_and_late_submissions() {
    let camera = CameraId(9);
    let mut tracker = ReadinessTracker::default();
    assert_eq!(tracker.camera_activation(camera), None);
    tracker.set_camera(camera, Active);
    let first = ReadinessReceipt {
        camera,
        generation: tracker.generation(),
        activation: tracker.camera_activation(camera).unwrap(),
        frame: 100,
    };
    let late = ReadinessReceipt {
        frame: 500,
        ..first
    };
    assert!(tracker.submit(first));
    tracker.set_camera(camera, Dormant);
    assert_eq!(tracker.camera_activation(camera), None);
    assert!(!tracker.submit(late));
    tracker.set_camera(camera, Active);
    assert_eq!(tracker.receipt(camera), None);
    let activation = tracker.camera_activation(camera).unwrap();
    assert!(activation > first.activation);
    let fresh = ReadinessReceipt {
        activation,
        frame: 101,
        ..first
    };
    for stale in [
        first,
        late,
        ReadinessReceipt { frame: 99, ..fresh },
        ReadinessReceipt {
            frame: 100,
            ..fresh
        },
    ] {
        assert!(!tracker.submit(stale));
        assert!(!tracker.is_ready());
        assert_eq!(tracker.receipt(camera), None);
    }
    assert!(tracker.submit(fresh));
    tracker.set_camera(camera, Active);
    assert_eq!(tracker.camera_activation(camera), Some(activation));
    assert_eq!(tracker.receipt(camera), Some(fresh));
    assert!(tracker.is_ready());
    tracker.retire_camera(camera);
    assert_eq!(tracker.tracked_cameras(), 0);
    assert_eq!(tracker.receipt(camera), None);
    assert!(!tracker.submit(fresh));
    tracker.set_camera(camera, Active);
    assert!(tracker.camera_activation(camera).unwrap() > activation);
    assert!(!tracker.submit(ReadinessReceipt {
        frame: 600,
        ..fresh
    }));
}
