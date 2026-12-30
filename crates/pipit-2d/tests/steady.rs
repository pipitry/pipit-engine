//! Counts the emitting thread's Rust heap traffic, not driver allocations.
use pipit_2d::native::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;

thread_local! { static ALLOCATIONS: Cell<usize> = const { Cell::new(0) }; }

struct Probe;
#[global_allocator]
static PROBE: Probe = Probe;

// SAFETY: forward the exact pointer and layout to System. The default
// realloc and alloc_zeroed implementations also pass through alloc.
unsafe impl GlobalAlloc for Probe {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.set(ALLOCATIONS.get().wrapping_add(1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

fn measure(f: impl FnOnce()) -> usize {
    ALLOCATIONS.set(0);
    f();
    ALLOCATIONS.get()
}

const N: usize = 256;

#[test]
fn moving_hierarchy_propagates_without_steady_allocations() {
    const NODES: usize = 512;
    let mut graph = SceneGraph::with_capacity(NODES);
    let mut ids = Vec::new();
    let control = measure(|| {
        for i in 0..NODES {
            let node = graph.spawn_with(Transform2d::from_xyz(1., 0., 1.), Visibility::Inherited);
            if i > 0 {
                graph.set_parent(node, ids[(i - 1) / 4]).unwrap();
            }
            ids.push(node);
        }
    });
    assert!(control > 0, "constructing the tree must allocate");
    assert_eq!(graph.propagate(), NODES);
    let leaf = ids[NODES - 1];
    let start = graph.global_transform(leaf).unwrap().translation[0];
    let allocations = measure(|| {
        for frame in 1..=1000 {
            let delta = black_box(frame as f32);
            graph
                .set_transform(ids[0], Transform2d::from_xyz(1. + delta, 0., 1.))
                .unwrap();
            assert_eq!(graph.propagate(), NODES);
            assert_eq!(
                black_box(graph.global_transform(leaf)).unwrap().translation[0],
                start + delta
            );
        }
    });
    println!(
        "hierarchy: nodes={NODES} frames=1000 allocations={allocations} cold_control={control}"
    );
    assert_eq!(allocations, 0);
}

fn fixture() -> (Camera2d, [Sprite2d; N]) {
    let size = [1280, 720];
    let view = Rect::full(size);
    let camera = Camera2d::new(size, view, view.into(), [0.; 2], 1., LoadOp::Load).unwrap();
    let sprites = std::array::from_fn(|i| Sprite2d {
        layer: (i % 3) as i32,
        instance: QuadInstance {
            texture_slot: (i % 4) as u32,
            position: [i as f32, 0.],
            ..Default::default()
        },
        ..Default::default()
    });
    (camera, sprites)
}

#[test]
fn moving_sprites_sort_batch_and_emit_without_steady_allocations() {
    let (camera, mut sprites) = fixture();
    let mut batcher = Scene2dBatcher::default();
    let control = measure(|| {
        black_box(batcher.prepare(&camera, &sprites).unwrap());
    });
    assert!(control > 0, "cold cache must grow");

    let mut batcher = Scene2dBatcher::with_capacity(N);
    let step = |frame: usize, sprites: &mut [Sprite2d], batcher: &mut Scene2dBatcher| {
        for (i, s) in sprites.iter_mut().enumerate() {
            s.instance.position[1] += 0.5;
            s.instance.rotation += 0.01;
            s.z = ((i * 47 + frame) % 61) as f32;
        }
        let scene = batcher.prepare(&camera, black_box(sprites)).unwrap();
        assert!(scene.rebuilt && scene.dirty);
        assert_eq!(
            black_box(scene.upload().unwrap()).len(),
            N * size_of::<QuadInstance>()
        );
        let mut emitted = 0;
        for batch in scene.batches {
            black_box(batch.uniform(&scene.camera));
            emitted += batch.count;
        }
        assert_eq!(emitted as usize, N);
    };
    step(0, &mut sprites, &mut batcher);
    let allocations = measure(|| {
        for frame in 1..=300 {
            step(frame, &mut sprites, &mut batcher);
        }
    });
    println!("active: sprites={N} frames=300 allocations={allocations} cold_control={control}");
    assert_eq!(allocations, 0);
}

#[test]
fn static_frames_reuse_storage_and_skip_uploads() {
    let (camera, mut sprites) = fixture();
    let mut cache = Scene2dBatcher::default();
    let first = cache.prepare(&camera, &sprites).unwrap();
    assert!(first.rebuilt && first.dirty);
    let storage = first.instances.as_ptr();
    let (mut rebuilds, mut dirty, mut uploads) = (0, 0, 0);
    let allocations = measure(|| {
        for _ in 0..300 {
            let frame = cache.prepare(&camera, black_box(&sprites)).unwrap();
            assert_eq!(frame.instances.as_ptr(), storage);
            assert_eq!(frame.instances.len(), N);
            rebuilds += usize::from(frame.rebuilt);
            dirty += usize::from(frame.dirty);
            uploads += usize::from(frame.upload().is_some());
        }
    });
    println!(
        "static: frames=300 rebuilds={rebuilds} dirty={dirty} uploads={uploads} allocations={allocations}"
    );
    assert_eq!((rebuilds, dirty, uploads, allocations), (0, 0, 0, 0));
    sprites[N - 1].instance.radius = 0.25;
    let changed = cache.prepare(&camera, &sprites).unwrap();
    assert!(changed.rebuilt && changed.upload().is_some());
}
