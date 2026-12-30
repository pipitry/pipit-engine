#![forbid(unsafe_code)]
use pipit_2d::native::{
    GlobalTransform2d, HierarchyError::*, InheritedVisibility, SceneGraph, Transform2d,
    Visibility::*,
};
use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4};

fn close(actual: [f32; 2], expected: [f32; 2]) {
    assert!(
        actual
            .into_iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1e-5),
        "{actual:?} vs {expected:?}"
    );
}

#[test]
fn affine_composition_preserves_shear_depth_and_reflection() {
    let parent = GlobalTransform2d::from(Transform2d {
        translation: [1., 2., 3.],
        rotation: FRAC_PI_2,
        scale: [2., -4.],
    });
    let child = Transform2d {
        rotation: FRAC_PI_4,
        ..Transform2d::from_xyz(2., 3., -7.)
    };
    let combined = parent.mul_transform(child);
    let p = [2., 3.];
    close(combined.transform_point([0.; 2]), [13., 6.]);
    let world = combined.transform_point(p);
    close(
        world,
        parent.transform_point(GlobalTransform2d::from(child).transform_point(p)),
    );
    close(combined.inverse_transform_point(world).unwrap(), p);
    assert_eq!(combined.translation[2], -4.);
    assert_eq!(combined.decompose(), None);
    for scale in [
        [3., 4.],
        [-2., 1.],
        [2., -3.],
        [-1., -1.],
        [0., 1.],
        [2., 0.],
        [0.; 2],
    ] {
        let m = GlobalTransform2d::from(Transform2d { scale, ..child });
        let roundtrip = GlobalTransform2d::from(m.decompose().unwrap());
        assert_eq!(m.translation, roundtrip.translation);
        close(roundtrip.linear()[0], m.linear()[0]);
        close(roundtrip.linear()[1], m.linear()[1]);
        if scale.contains(&0.) {
            assert!(m.inverse_transform_point(p).is_none());
        }
    }
}

#[test]
fn parent_first_updates_override_hidden_ancestors_and_skip_clean_frames() {
    let mut tree = SceneGraph::new();
    // Spawn bottom-up: storage order is deliberately not topological.
    let leaf = tree.spawn_with(Transform2d::from_xyz(3., 0., 1.), Inherited);
    let branch = tree.spawn_with(Transform2d::from_xyz(1., 0., 2.), Inherited);
    let root = tree.spawn_with(
        Transform2d {
            scale: [-2., 1.],
            ..Transform2d::from_xyz(9., 2., 4.)
        },
        Hidden,
    );
    tree.set_parent(leaf, branch).unwrap();
    tree.set_parent(branch, root).unwrap();
    assert_eq!(tree.propagate(), 3);
    for id in [root, branch, leaf] {
        assert_eq!(
            tree.inherited_visibility(id),
            Some(InheritedVisibility(false))
        );
    }
    assert_eq!(
        tree.global_transform(leaf).unwrap().translation,
        [1., 2., 7.]
    );
    tree.set_visibility(branch, Visible).unwrap();
    tree.propagate();
    assert!(tree.inherited_visibility(leaf).unwrap().0);
    assert!(!tree.inherited_visibility(root).unwrap().0);
    tree.set_visibility(branch, Visible).unwrap();
    tree.set_transform(leaf, tree.transform(leaf).unwrap())
        .unwrap();
    assert_eq!(tree.propagate(), 0);
    tree.set_parent(leaf, root).unwrap();
    tree.propagate();
    assert!(!tree.inherited_visibility(leaf).unwrap().0);
    assert!(tree.children(branch).unwrap().is_empty());
    tree.detach(leaf).unwrap();
    tree.propagate();
    assert!(tree.inherited_visibility(leaf).unwrap().0);
    assert_eq!(
        tree.global_transform(leaf).unwrap().translation,
        [3., 0., 1.]
    );
}

#[test]
fn failed_links_are_atomic_and_recursive_removal_invalidates_every_id() {
    let mut tree = SceneGraph::default();
    let [root, a, b, c, d] = std::array::from_fn(|_| tree.spawn());
    let foreign = SceneGraph::new().spawn();
    for (child, parent) in [(a, root), (b, a), (c, b), (d, a), (d, a)] {
        tree.set_parent(child, parent).unwrap();
    }
    tree.propagate();
    assert_eq!(tree.set_parent(a, c), Err(CycleDetected));
    assert_eq!(tree.set_parent(b, b), Err(CycleDetected));
    assert_eq!(tree.set_parent(a, foreign), Err(InvalidNode));
    assert_eq!(tree.detach(foreign), Err(InvalidNode));
    assert_eq!(tree.propagate(), 0);
    assert_eq!(tree.parent(a), Some(root));
    assert_eq!(tree.children(a).unwrap(), &[b, d]);
    assert_eq!(tree.despawn_recursive(a), vec![a, b, c, d]);
    assert!(tree.children(root).unwrap().is_empty());
    for _ in 0..4 {
        tree.spawn();
    }
    for old in [a, b, c, d, foreign] {
        assert!(tree.children(old).is_none() && tree.global_transform(old).is_none());
        assert_eq!(tree.set_parent(root, old), Err(InvalidNode));
        assert!(tree.despawn_recursive(old).is_empty());
        assert!(tree.set_visibility(old, Visible).is_err());
    }
    assert_eq!(tree.len(), 5);
}

#[test]
fn full_rank_parent_preserves_both_directions_after_cancellation() {
    let n = 2_f32.powi(20);
    let parent = GlobalTransform2d::from_matrix([[n, n - 1.], [n - 1., n]], [0.; 3]);
    let global = parent.mul_transform(Transform2d {
        rotation: FRAC_PI_4,
        scale: [2_f32.powi(-21), 1.],
        ..Transform2d::IDENTITY
    });
    let p = [1., 2.];
    let k = FRAC_1_SQRT_2;
    close(global.transform_point([1., 0.]), [k, k]);
    close(global.transform_point([0., 1.]), [-k, k]);
    assert_eq!(
        global.inverse_transform_point(global.transform_point(p)),
        Some(p)
    );
    // Even before reconditioning, the parent's thin direction is invertible.
    assert_eq!(parent.inverse_transform_point([1., -1.]), Some([1., -1.]));
}

#[test]
fn singular_parent_stays_singular_after_underflow_and_rescaling() {
    let a = 2_f32.powi(-75);
    let mut global = GlobalTransform2d::from_matrix([[a, a], [2. * a, 2. * a]], [0.; 3]);
    for scale in [[a, 2. * a], [2_f32.powi(75); 2], [2_f32.powi(74); 2]] {
        global = global.mul_transform(Transform2d {
            scale,
            ..Transform2d::IDENTITY
        });
        assert_eq!(global.inverse_transform_point([1., 2.]), None);
    }
    // The first product rounds to [[0, u], [u, 2u]] for u = 2^-149.
    assert_eq!(global.linear(), [[0., 1.], [1., 2.]]);
    let standalone = GlobalTransform2d::from_matrix(global.linear(), [0.; 3]);
    assert_ne!(global, standalone);
    assert_eq!(standalone.inverse_transform_point([1., 2.]), Some([0., 1.]));
}

#[test]
fn singular_ancestor_cannot_regain_rank_from_rounding() {
    let mut global = GlobalTransform2d::from_matrix([[1., 1.], [3., 3.]], [0.; 3]);
    for (scale, rotation) in [
        ([1., 0.1], 0.),
        // Cancellation followed by anisotropic scaling amplifies rounding noise.
        ([0.1, 0.2], -0.27339387),
        ([10., 0.1], -0.9058591),
        ([0.3, -7.], 0.4),
        ([5., 0.2], -0.9),
    ] {
        let local = Transform2d {
            scale,
            rotation,
            ..Transform2d::IDENTITY
        };
        let previous = global;
        global = previous.mul_transform(local);
        close(
            global.transform_point([1., 2.]),
            previous.transform_point(GlobalTransform2d::from(local).transform_point([1., 2.])),
        );
        assert_eq!(global.inverse_transform_point([1., 3.]), None, "{global:?}");
    }
    let tiny = GlobalTransform2d::from(Transform2d {
        scale: [1e-10; 2],
        ..Transform2d::IDENTITY
    });
    close(
        tiny.inverse_transform_point([2e-10, -3e-10]).unwrap(),
        [2., -3.],
    );
    let thin = GlobalTransform2d::from(Transform2d {
        scale: [1e-10, 1.],
        rotation: FRAC_PI_4,
        ..Transform2d::IDENTITY
    });
    let restored = thin.mul_transform(Transform2d {
        scale: [1e10, 1.],
        ..Transform2d::IDENTITY
    });
    close(
        restored
            .inverse_transform_point(restored.transform_point([1., 2.]))
            .unwrap(),
        [1., 2.],
    );
}
