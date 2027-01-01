// Shared by the SDL regression host and the dual-backend conformance host.
const SIZE: [u32; 2] = [96, 64];
const TARGET: TextureDesc = TextureDesc {
    size: SIZE,
    format: TextureFormat::Rgba8Unorm,
    usage: TextureUsage::Color,
    samples: SampleCount::One,
};
const CLEAR: LoadOp = LoadOp::Clear([0., 0., 0., 1.]);
const WHITE: CssColor = CssColor::WHITE;
const RED: CssColor = CssColor {
    r: 1.,
    g: 0.,
    b: 0.,
    a: 1.,
};
const GREEN: CssColor = CssColor {
    r: 0.,
    g: 1.,
    b: 0.,
    a: 1.,
};
const BLUE: CssColor = CssColor {
    r: 0.,
    g: 0.,
    b: 1.,
    a: 1.,
};
const BLACK: [u8; 4] = [0, 0, 0, 255];

fn surface() -> Surface {
    Viewport {
        width: 48.,
        height: 32.,
        scale_factor: 2.,
        ..Default::default()
    }
    .into()
}
fn rect(x: f32, y: f32, width: f32, height: f32) -> LayoutBox {
    LayoutBox {
        x,
        y,
        width,
        height,
        ..Default::default()
    }
}
fn panel(rect: LayoutBox, color: CssColor) -> Cmd {
    Cmd::Rect {
        rect,
        color,
        radius: [0.; 4],
    }
}
fn list(commands: Vec<Cmd>) -> DisplayList {
    DisplayList {
        commands,
        ..Default::default()
    }
}

#[derive(Default)]
struct Stamp {
    pixels: [u8; 9],
    pair: Option<[u8; 2]>,
}
impl Rasterizer for Stamp {
    fn advance_em(&self, ch: char) -> f32 {
        if ch == 'Z' { 0. } else { 1. }
    }
    fn height_em(&self) -> f32 {
        1.
    }
    fn rasterize(&mut self, ch: char) -> Result<Bitmap<'_>, TextError> {
        let value = match ch {
            'A' => self.pair.map_or(255, |p| p[0]),
            'B' => self.pair.map_or(96, |p| p[1]),
            'Z' => 255,
            _ => (ch as u8 - b'0' + 1) * 24,
        };
        self.pixels.fill(value);
        Ok(Bitmap {
            width: 3,
            height: 3,
            pixels: &self.pixels,
        })
    }
}

// Host-owned draw resources, shared by the slot-order and layered tests.
// Upload once, outside the UI submissions whose traffic we measure.
struct CanvasQuad<'p> {
    program: &'p Program<'p>,
    pipe: CustomPipelineId<'p>,
    buffer: GpuBufferId,
    image: GpuTextureId,
    sampler: GpuSamplerId,
}

impl<'p> CanvasQuad<'p> {
    fn new(
        gpu: &mut impl GpuDevice,
        program: &'p Program<'p>,
        area: LayoutBox,
        color: CssColor,
    ) -> Result<Self, Error> {
        let pipe = gpu.custom_pipeline(program, PipelineDesc::default())?;
        let buffer = gpu.gpu_buffer(BufferKind::Storage, 160)?;
        let sampler = gpu.gpu_sampler(Filter::Nearest, AddressMode::ClampToEdge)?;
        let image = gpu.gpu_texture(TextureDesc {
            size: [1, 1],
            usage: TextureUsage::Sampled,
            ..TARGET
        })?;
        let mut emitter = UiEmitter::new(Stamp::default(), [16, 16]).expect("atlas");
        let scene = list(vec![panel(area, color)]);
        let quad = emitter.emit(&scene, surface()).expect("canvas quad");
        let _ = gpu.frame(|cmd| {
            cmd.write_texture(image, &[255; 4])?;
            cmd.write_buffer(buffer, 0, quad.bytes())
        })?;
        Ok(Self {
            program,
            pipe,
            buffer,
            image,
            sampler,
        })
    }

    fn draw(
        &self,
        cmd: &mut dyn GpuFrame,
        target: GpuTextureId,
        scissor: [u32; 4],
    ) -> Result<(), Error> {
        let [x, y, width, height] = scissor;
        let uniform = [48f32, 32., 0., 0.].map(f32::to_ne_bytes);
        cmd.custom_pass(
            self.pipe,
            RenderTargets::new(target, LoadOp::Load),
            &CustomDrawPass {
                program: self.program,
                blend: Blend::Opaque,
                size: SIZE,
                vertex: &[
                    DrawBinding {
                        slot: 0,
                        resource: Resource::ReadBuffer(self.buffer.range()),
                    },
                    DrawBinding {
                        slot: 0,
                        resource: Resource::Uniform(uniform.as_flattened()),
                    },
                ],
                fragment: &[0, 1].map(|slot| DrawBinding {
                    slot,
                    resource: Resource::Sampled {
                        texture: self.image.key(),
                        sampler: self.sampler.key(),
                    },
                }),
                draws: &[DrawStream::procedural(
                    6,
                    1,
                    Rect {
                        x,
                        y,
                        width,
                        height,
                    },
                )],
            },
        )
    }

    fn release(self, gpu: &mut impl GpuDevice) -> Result<(), Error> {
        gpu.release_buffer(self.buffer)?;
        gpu.release_custom_pipeline(self.pipe)?;
        gpu.release_texture(self.image)?;
        gpu.release_sampler(self.sampler)
    }
}
