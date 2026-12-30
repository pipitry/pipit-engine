use pipit_physics::math::{
    self, Affine2, IVec2, Isometry2d, Quat, Rect, Transform2d, UVec2, Vec2, Vec3, Vec4,
};
use pipit_physics::{Bounds, FixedMotion, FixedVelocity, Hitbox, Segment, Step};
use serde::{Serialize, de::DeserializeOwned};
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};
use std::fmt::Debug;

fn snapshot<T: Serialize + DeserializeOwned + Debug + PartialEq>(value: T, wire: &str) {
    assert_eq!(serde_json::to_string(&value).unwrap(), wire);
    assert_eq!(serde_json::from_str::<T>(wire).unwrap(), value);
}

#[test]
fn native_snapshots_keep_array_order_and_transform_defaults() {
    snapshot(Vec2::new(-2.5, 1.0), "[-2.5,1.0]");
    snapshot(IVec2::new(i32::MIN, 7), "[-2147483648,7]");
    snapshot(UVec2::new(2, u32::MAX), "[2,4294967295]");
    snapshot(Vec3::new(1.0, -2.5, 3.0), "[1.0,-2.5,3.0]");
    snapshot(Vec4::new(1.0, 2.0, 3.0, -4.0), "[1.0,2.0,3.0,-4.0]");
    let rotation = Quat::from_xyzw(0.0, 0.0, -0.6, 0.8);
    snapshot(rotation, "[0.0,0.0,-0.6,0.8]");
    snapshot(
        Rect::new(1.0, 0.0, 3.0, 2.0),
        r#"{"min":[1.0,0.0],"max":[3.0,2.0]}"#,
    );
    let translated = Transform2d::from_xyz(1.0, -2.5, 3.0);
    snapshot(
        translated
            .with_rotation(rotation)
            .with_scale(Vec3::new(2.0, -1.0, 0.5)),
        r#"{"translation":[1.0,-2.5,3.0],"rotation":[0.0,0.0,-0.6,0.8],"scale":[2.0,-1.0,0.5]}"#,
    );
    let partial = r#"{"translation":[1.0,-2.5,3.0]}"#;
    assert_eq!(
        serde_json::from_str::<Transform2d>(partial).unwrap(),
        translated
    );
    assert!(serde_json::from_str::<Quat>("[1,2,3]").is_err());
    assert!(serde_json::from_str::<Vec2>(r#"{"x":1,"y":2}"#).is_err());
}

fn close<const N: usize>(actual: [f32; N], expected: [f32; N]) {
    for (a, b) in actual.into_iter().zip(expected) {
        assert!((a - b).abs() < 5e-6, "{actual:?} != {expected:?}");
    }
}

#[test]
fn vector_geometry_and_degenerate_directions() {
    let v = Vec2::new(3.0, 4.0);
    assert_eq!(v.length(), 5.0);
    assert_eq!(v.perp_dot(v.perp()), 25.0);
    assert_eq!(v.dot(v.perp()), 0.0);
    close(v.normalize().into(), [0.6, 0.8]);
    close(v.clamp_length_max(2.0).into(), [1.2, 1.6]);
    close(
        Vec2::from_angle(v.to_angle()).rotate(Vec2::Y).into(),
        [-0.8, 0.6],
    );
    assert_eq!(Vec2::ZERO.try_normalize(), None);
    assert_eq!(Vec3::INFINITY.normalize_or_zero(), Vec3::ZERO);
    assert_eq!(Vec4::NAN.normalize_or_zero(), Vec4::ZERO);
    let wide = v.extend(-2.0).extend(1.0);
    assert_eq!(wide.truncate().truncate(), v);
    assert_eq!(wide.length_squared(), 30.0);
    assert_eq!(wide.lerp(-wide, 0.5), Vec4::ZERO);
    assert_eq!(Vec3::X.cross(Vec3::Y), Vec3::Z);
    assert_eq!(Vec3::Y.distance_squared(Vec3::Z), 2.0);
}

#[test]
fn axis_masks_grid_arithmetic_and_scalar_order() {
    let delta = Vec2::new(-1.75, 0.0);
    let step = Vec2::select(delta.cmpne(Vec2::ZERO), delta.signum(), Vec2::ZERO);
    assert_eq!(step, Vec2::NEG_X);
    assert_eq!(delta.fract().x, -0.75);
    assert_eq!(delta.floor().as_ivec2(), IVec2::new(-2, 0));
    assert_eq!(delta.ceil().as_uvec2(), UVec2::ZERO);
    let mut cell = IVec2::ONE;
    cell[1] += 2;
    cell += IVec2::X;
    cell *= IVec2::new(3, 4);
    cell /= 2;
    cell -= 1;
    assert_eq!(cell.to_array(), [2, 5]);
    assert!(cell.cmpge(IVec2::ONE).all() && cell.cmplt(IVec2::splat(6)).all());
    assert_eq!(10 - cell, IVec2::new(8, 5));
    assert_eq!(10 / cell, IVec2::new(5, 2));
    assert_eq!(cell.distance_squared(-cell), 116);
    assert_eq!(IVec2::MIN.chebyshev_distance(IVec2::MAX), u32::MAX);
    assert_eq!(IVec2::MAX.saturating_add(cell), IVec2::MAX);
    assert_eq!(UVec2::ONE.saturating_sub(UVec2::MAX), UVec2::ZERO);
    assert_eq!(UVec2::X.distance_squared(UVec2::Y), 2);
    assert_eq!(UVec2::MAX.distance_squared(UVec2::ZERO), u32::MAX);
    let mut v = 4.0 * cell.as_vec2();
    v /= Vec2::new(2.0, 5.0);
    v *= 0.25;
    assert_eq!(v, Vec2::ONE);
}

#[test]
fn reversed_corners_and_inclusive_edges() {
    const R: Rect = Rect::new(4.0, 3.0, -2.0, -1.0);
    assert_eq!(R.center(), Vec2::ONE);
    assert_eq!(R.size(), Vec2::new(6.0, 4.0));
    assert!(R.contains(R.min) && R.contains(R.max));
    let other = Rect::from_corners(Vec2::new(9.0, 0.0), Vec2::new(3.0, 8.0));
    assert_eq!(R.intersect(other), Rect::new(3.0, 0.0, 4.0, 3.0));
    assert_eq!(R.union(other), Rect::new(-2.0, -1.0, 9.0, 8.0));
    assert_eq!(Rect::EMPTY.union_point(R.max).union_point(R.min), R);
    let gap = R.intersect(other.inflate(-2.0));
    assert!(gap.is_empty());
    assert_eq!(gap.min.x, R.max.x);
    assert_eq!(R.inflate(1.0).inset(1.0), R);
    assert_eq!(R.with_center(Vec2::ZERO).min, -R.half_size());
}

#[test]
fn shortest_arc_interpolation_and_inverse_rotation() {
    let quarter = Quat::from_rotation_z(FRAC_PI_2);
    close((quarter * Vec3::X).into(), Vec3::Y.into());
    let halfway = Quat::IDENTITY.slerp(quarter, 0.5);
    close([halfway.to_rotation_z()], [FRAC_PI_4]);
    close((halfway * halfway).to_array(), quarter.to_array());
    close(
        (quarter.inverse() * quarter).to_array(),
        Quat::IDENTITY.to_array(),
    );
    let opposite = Quat::from_xyzw(-quarter.x, -quarter.y, -quarter.z, -quarter.w);
    close(quarter.slerp(opposite, 0.5).to_array(), quarter.to_array());
    let near_pi = Quat::from_rotation_z(3.0).slerp(Quat::from_rotation_z(-3.0), 0.5);
    close((near_pi * Vec3::X).into(), Vec3::NEG_X.into());
}

#[test]
fn rigid_and_affine_inverses_preserve_points_under_composition() {
    let point = Vec2::new(-3.5, 1.25);
    let offset = Vec2::new(2.0, -4.0);
    let rigid = Isometry2d::new(offset, 0.7);
    let moved = rigid.transform_point(point);
    close(rigid.inverse().transform_point(moved).into(), point.into());
    let rotation = Affine2::from_angle(0.7);
    let a = Affine2::from_translation(offset) * rotation;
    close(a.transform_point2(point).into(), moved.into());
    close(a.transform_vector2(point).into(), (moved - offset).into());
    let b = Affine2::from_scale_angle_translation(Vec2::new(2.0, -0.5), 0.25, Vec2::Y);
    let composed = b * a;
    close(
        composed.transform_point2(point).into(),
        b.transform_point2(moved).into(),
    );
    close(
        (composed.inverse() * composed).to_cols_array(),
        Affine2::IDENTITY.to_cols_array(),
    );
}

fn poses() -> (Transform2d, Transform2d) {
    let parent = Transform2d::from_xyz(5.0, -3.0, 11.0)
        .with_rotation(Quat::from_rotation_z(FRAC_PI_2))
        .with_scale(Vec3::new(2.0, 3.0, 4.0));
    let child = Transform2d::from_rotation(Quat::from_rotation_z(-FRAC_PI_4))
        .with_scale(Vec3::new(3.0, 0.5, 2.0))
        .with_translation(Vec3::new(1.0, 2.0, -2.0));
    (parent, child)
}

#[test]
fn nonuniform_parent_trs_retains_depth_but_affine_retains_shear() {
    let (parent, child) = poses();
    let combined = parent.mul_transform(child);
    close(combined.translation.into(), [-1.0, -1.0, 3.0]);
    assert_eq!(combined.scale, Vec3::new(6.0, 1.5, 8.0));
    close([combined.rotation.to_rotation_z()], [FRAC_PI_4]);
    close(combined.local_z().into(), Vec3::Z.into());
    close(parent.up().into(), Vec3::NEG_X.into());
    close(parent.right().into(), Vec3::Y.into());
    let probe = Vec3::X + Vec3::Z;
    let exact = parent.transform_point(child.transform_point(probe));
    let trs = combined.transform_point(probe);
    close([trs.z, exact.z], [11.0, 11.0]);
    let planar = parent.compute_affine2() * child.compute_affine2();
    close(
        planar.transform_point2(Vec2::X).into(),
        exact.truncate().into(),
    );
    assert!(trs.distance(exact) > 1.0);
}

#[test]
fn native_physics_boundary_does_not_depend_on_host_feature() {
    let start = Vec2::new(-2.0, 1.0);
    let mut body = FixedMotion::from_raw(math::point(start).into_physics());
    let mut velocity = FixedVelocity::linear((Vec2::X * 4.0).into_physics());
    body.integrate(&mut velocity, Step::SECOND);
    let end = IVec2::from_physics(body.position);
    let mut pose = Transform2d::from_xyz(0.0, 0.0, 7.0);
    body.publish_native(&mut pose);
    assert_eq!(pose.translation, math::project(end).extend(7.0));

    let hitbox = Hitbox::centered(Vec2::ONE.into_physics());
    let rect = Rect::from_physics(hitbox.world_rect(Vec2::Y.into_physics()));
    let bounds = Bounds::rect(rect.into_physics());
    assert_eq!(Rect::from_physics(bounds.to_rect()), rect);
    let path = Segment::from_raw(math::point(start).into_physics(), end.into_physics(), 0);
    let hit = path.clip(bounds).unwrap();
    assert_eq!(hit.value(), 0.25);
    assert_eq!(
        Vec2::from_physics(path.surface(bounds, hit)),
        Vec2::new(-1.0, 1.0)
    );
}

#[test]
fn extreme_affine_scales_preserve_representable_inverses() {
    for scale in [1e-25, 1e20] {
        let m = Affine2::from([scale, 0., 0., scale, scale, -scale]);
        let inv = m.inverse();
        assert_eq!(m.try_inverse(), Some(inv));
        close((inv * m).to_cols_array(), Affine2::IDENTITY.to_cols_array());
        close(inv.translation.into(), [-1., 1.]);
    }
    for invalid in [
        [1., 3., 1., 3., 0., 0.],
        [f32::from_bits(1), 0., 0., 1., 0., 0.],
        [1e-25, 0., 0., 1., 1e20, 0.],
        [1., 0., 0., 1., f32::INFINITY, 0.],
        [f32::NAN, 0., 0., 1., 0., 0.],
    ] {
        assert_eq!(Affine2::from(invalid).try_inverse(), None);
    }
    // The terms of the inverse translation overflow f32 but cancel exactly.
    let shear = Affine2::from([1e-20, 0., 1., 1., 1e20, 1e20]);
    assert_eq!(
        shear.try_inverse().unwrap().translation,
        Vec2::new(0., -1e20)
    );
}

#[test]
fn extreme_vector_lengths_preserve_direction() {
    for scale in [1e-25, 1e20, f32::MAX, f32::from_bits(1)] {
        let v = Vec2::new(scale, 0.);
        assert_eq!(v.length(), scale);
        assert_eq!(v.try_normalize(), Some(Vec2::X));
        assert_eq!(Vec3::new(0., -scale, 0.).normalize(), Vec3::NEG_Y);
        assert_eq!(Vec4::splat(scale).normalize(), Vec4::splat(0.5));
    }
    assert_eq!(Vec3::ZERO.normalize(), Vec3::ZERO);
    assert_eq!(Vec4::INFINITY.try_normalize(), None);
    assert_eq!(Vec2::new(1e20, 0.).clamp_length_max(2.), Vec2::new(2., 0.));
}

#[test]
fn extreme_quaternion_lengths_preserve_rotation() {
    for scale in [1e-25, 1e20] {
        let rotation = Quat::from_xyzw(0., 0., 0., scale);
        assert_eq!(rotation.length(), scale);
        assert_eq!(rotation.try_normalize(), Some(Quat::IDENTITY));
        assert_eq!(rotation.normalize(), Quat::IDENTITY);
    }
    for component in [0., f32::NAN, f32::INFINITY] {
        let invalid = Quat::from_array([component; 4]);
        assert_eq!(invalid.try_normalize(), None);
        assert_eq!(invalid.normalize(), Quat::IDENTITY);
    }
}

// Captured from the host comparisons above, including its asymmetric empty
// intersection (collapse at max, not at the midpoint or the nearest edge).
#[test]
fn rectangle_collapse_and_union_goldens() {
    let base = Rect::new(5., -4., 1., 2.);
    let original = Rect::new(1., -4., 5., 2.);
    let point = |x, y| Rect::new(x, y, x, y);
    let neg_inf = f32::NEG_INFINITY;
    for (other, intersection, union) in [
        (Rect::EMPTY, point(neg_inf, neg_inf), original),
        (Rect::default(), point(0., 0.), Rect::new(0., -4., 5., 2.)),
        (base.inset(1.), Rect::new(2., -3., 4., 1.), original),
        (base.inflate(3.), original, Rect::new(-2., -7., 8., 5.)),
    ] {
        assert_eq!(base.intersect(other), intersection);
        assert_eq!(base.union(other), union);
    }
    assert_eq!(base.inset(4.), point(1., -2.));
}

#[test]
fn tilted_child_trs_and_xy_projection_goldens() {
    let (parent, child) = poses();
    // Y(0.68) * X(0.2), recorded in xyzw order, not a planar approximation.
    let tilt = Quat::from_array([0.094118424, 0.33182105, -0.033293158, 0.93804485]);
    for (local, rotation, [x, y, z]) in [
        (
            child,
            [0., 0., 0.3826834, 0.9238795],
            [-7.36396, -3.1213198, 3.0000005],
        ),
        (
            child.with_rotation(tilt),
            [-0.16808113, 0.30118468, 0.639756, 0.68683964],
            [-3.9401987, -5.290671, 7.236198],
        ),
    ] {
        let pose = parent * local;
        close(pose.translation.into(), [-1., -1., 3.]);
        close(pose.rotation.to_array(), rotation);
        assert_eq!(pose.scale.to_array(), [6., 1.5, 8.]);
        close(
            pose.transform_point(Vec3::new(-1., 2., 0.)).into(),
            [x, y, z],
        );
        close(
            pose.compute_affine2()
                .transform_point2(Vec2::new(-1., 2.))
                .into(),
            [x, y],
        );
    }
}
