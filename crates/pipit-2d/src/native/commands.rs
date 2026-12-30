//! One ordered command stream per view. IDs are not driver pointers.
use super::{
    BlendMode, Camera2d, PreparedScene,
    resources::{CaptureId, TextureFormat, TextureId},
};
use bytemuck::{Pod, Zeroable};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompositeSpace {
    Srgb,
    Linear,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleCount {
    X1,
    X4,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepthFormat {
    Depth32Float,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Projection {
    Ortho,
    /// Right handed; camera looks down -Z. Vertical field of view in radians.
    Perspective {
        fov_y: f32,
        near: f32,
        far: f32,
    },
}

impl Projection {
    /// Column major, reverse Z: -near maps to one, -far to zero.
    pub fn matrix(self, camera: &Camera2d) -> Option<[[f32; 4]; 4]> {
        let Self::Perspective { fov_y, near, far } = self else {
            return Some(camera.projection());
        };
        if !(0. < fov_y
            && fov_y < std::f32::consts::PI
            && 0. < near
            && near < far
            && far.is_finite())
        {
            return None;
        }
        let [w, h] = camera.area().size;
        let sy = camera.zoom() / (0.5 * fov_y).tan();
        let sx = sy * (h / w);
        let a = near / (far - near);
        let [x, y] = camera.position();
        let m = [
            [sx, 0., 0., 0.],
            [0., sy, 0., 0.],
            [0., 0., a, -1.],
            [-sx * x, -sy * y, far * a, 0.],
        ];
        (sx > 0. && sy > 0. && a > 0. && m.iter().flatten().all(|v| v.is_finite())).then_some(m)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraKey {
    /// Storage/sampling view after resolve. This is not the blend attachment.
    pub format: TextureFormat,
    /// Fragment output and blending space, including premultiplication.
    pub composite: CompositeSpace,
    pub samples: SampleCount,
    pub depth: Option<DepthFormat>,
    pub projection: Projection,
}
impl CameraKey {
    pub const WINDOW: Self = Self {
        format: TextureFormat::Rgba8Unorm,
        composite: CompositeSpace::Srgb,
        samples: SampleCount::X1,
        depth: None,
        projection: Projection::Ortho,
    };
    pub const OFFSCREEN: Self = Self {
        format: TextureFormat::Rgba8UnormSrgb,
        ..Self::WINDOW
    };
    pub const LINEAR: Self = Self {
        composite: CompositeSpace::Linear,
        ..Self::OFFSCREEN
    };
    /// True when a shader must encode straight RGB before blending.
    /// Alpha is always linear. The storage format never decides this flag.
    pub fn encodes_srgb(self) -> bool {
        self.composite == CompositeSpace::Srgb
    }
    /// Interpretation of the resolved attachment when sampled by another pass.
    pub fn target_sample(self) -> ImageSample {
        match (self.composite, self.format.srgb()) {
            (CompositeSpace::Linear, _) => ImageSample::LinearPma,
            (CompositeSpace::Srgb, true) => ImageSample::DecodedSrgbPma,
            (CompositeSpace::Srgb, false) => ImageSample::SrgbPma,
        }
    }
    /// First `QuadUniform::reserved` word shared by built-in and custom quads.
    pub fn quad_mode(self, source: ImageSample) -> u32 {
        ((source as u32) << 1) | u32::from(self.encodes_srgb())
    }
    pub const fn perspective(fov_y: f32, near: f32, far: f32) -> Self {
        Self {
            projection: Projection::Perspective { fov_y, near, far },
            samples: SampleCount::X4,
            depth: Some(DepthFormat::Depth32Float),
            ..Self::OFFSCREEN
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub camera_id: u64,
    pub generation: u64,
    pub camera: Camera2d,
    pub key: CameraKey,
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Lane([u8; 16]);

/// Grow during preparation only. Bind borrowed slices after all pushes.
#[derive(Default)]
pub struct UniformArena(Vec<Lane>);
#[derive(Clone, Copy, Debug)]
pub struct UniformRange {
    first: usize,
    bytes: usize,
}
impl UniformArena {
    pub fn with_capacity(bytes: usize) -> Self {
        Self(Vec::with_capacity(bytes.div_ceil(16)))
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn push<T: Pod>(&mut self, value: &T) -> UniformRange {
        self.push_bytes(bytemuck::bytes_of(value))
    }
    pub fn push_bytes(&mut self, data: &[u8]) -> UniformRange {
        let first = self.0.len();
        self.0
            .resize(first + data.len().div_ceil(16), Lane::zeroed());
        bytemuck::cast_slice_mut(&mut self.0[first..])[..data.len()].copy_from_slice(data);
        UniformRange {
            first,
            bytes: data.len(),
        }
    }
    pub fn get(&self, r: UniformRange) -> Option<&[u8]> {
        bytemuck::cast_slice(self.0.get(r.first..)?).get(..r.bytes)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BufferId(pub u32);
/// Wire values for `filtered_target` in common.slang. Only render targets
/// have an implicit alpha convention; ordinary textures belong to the material.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageSample {
    Texture = 0,
    /// Hardware decoding yields linear premultiplied RGB.
    LinearPma = 1,
    /// Hardware decoded the product sRGB * alpha, not its straight RGB.
    DecodedSrgbPma = 2,
    /// UNORM holds the unmodified product sRGB * alpha.
    SrgbPma = 3,
}
#[derive(Clone, Copy, Debug)]
pub enum ImageSource {
    Texture(TextureId),
    Target { camera: u64, generation: u64 },
}
#[derive(Clone, Copy, Debug)]
pub enum Binding<'a> {
    Uniform(u32, &'a [u8]),
    /// 64-byte camera matrix in a vertex uniform slot.
    Projection(u32),
    Storage(u32, BufferId),
    WriteStorage(u32, BufferId),
    Sampled(u32, ImageSource),
}
#[derive(Clone, Copy, Debug)]
pub struct Material<'a> {
    pub shader: u32,
    pub blend: BlendMode,
    pub vertex: &'a [Binding<'a>],
    pub fragment: &'a [Binding<'a>],
}
#[derive(Clone, Copy, Debug)]
pub enum Indices<'a> {
    U16(&'a [u16]),
    U32(&'a [u32]),
}
#[derive(Clone, Copy, Debug)]
pub struct MeshDraw<'a> {
    /// Per-instance vertex stream and first record index, required only by pipelines with instance attributes.
    pub instance_buffer: Option<(BufferId, u32)>,
    pub vertices: BufferId,
    pub indices: BufferId,
    pub mirror: Indices<'a>,
    pub material: Material<'a>,
    pub instances: u32,
}

/// Uploads and compute precede the optional Begin..Resolve pair. Capture and
/// presentation are trailing commands. Draw order is never sorted here.
#[derive(Clone, Copy, Debug)]
pub enum FrameCommand<'a> {
    UploadTexture(TextureId),
    UploadBuffer {
        id: BufferId,
        offset: u32,
        data: &'a [u8],
    },
    Compute {
        kernel: u32,
        groups: [u32; 3],
        bindings: &'a [Binding<'a>],
    },
    Begin(View),
    Quads {
        scene: &'a PreparedScene<'a>,
        textures: &'a [ImageSource],
    },
    Mesh(MeshDraw<'a>),
    Custom {
        material: Material<'a>,
        vertices: u32,
        instances: u32,
    },
    Resolve,
    Capture(CaptureId),
    Present(u64),
}

/// A successful queue submission is neither a completed GPU fence nor a present.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[must_use = "poll receipts that requested a capture"]
pub struct RenderReceipt {
    pub uploaded_textures: usize,
    pub uploaded_texture_bytes: usize,
    pub uploaded_instances: usize,
    pub uploaded_buffers: usize,
    pub drawn_objects: u64,
    pub largest_batch: u32,
    pub msaa_attachments: usize,
    pub msaa_peak_attachments: usize,
    pub tracked_cameras: usize,
    /// All three live counts are refreshed together on submit and poll,
    /// excluding retired resources held only by in-flight work.
    pub live_targets: usize,
    pub live_textures: usize,
    pub live_buffers: usize,
    pub submitted: bool,
    pub view_submitted: bool,
    pub camera_id: Option<u64>,
    pub presented: bool,
    /// A driver error after a successful scene submit, not mere unavailability.
    pub presentation_failed: bool,
    pub(super) evidence: super::submission::Evidence,
    pub(super) owner: u64,
    pub(super) submission: u64,
    pub(super) gpu_completed: bool,
    pub completed_captures: usize,
}

impl RenderReceipt {
    /// True only after the submitting backend has observed completion.
    pub fn gpu_completed(&self) -> bool {
        self.gpu_completed
    }
    /// Device-local serial. Zero denotes an idle transaction.
    pub fn submission(&self) -> u64 {
        self.submission
    }
}

#[test]
fn replacing_an_arena_prefix_keeps_capacity_and_zeroes_padding() {
    let mut arena = UniformArena::with_capacity(1);
    let large = arena.push_bytes(&[0xff; 35]);
    let capacity = arena.0.capacity();
    assert!(capacity >= 3);
    for data in [&[1, 2, 3][..], &[7, 8, 9, 10, 11], &[42], &[]] {
        arena.clear();
        assert!(arena.get(large).is_none());
        let range = arena.push_bytes(data);
        assert_eq!(arena.get(range), Some(data));
        assert_eq!(arena.0.capacity(), capacity);
        let bytes: &[u8] = bytemuck::cast_slice(&arena.0);
        assert_eq!(bytes.len(), data.len().next_multiple_of(16));
        assert!(bytes[data.len()..].iter().all(|&b| b == 0));
    }
}
