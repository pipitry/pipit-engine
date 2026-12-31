use super::*;
use pshd::{Binding, Kind, Layout, Shader, Stage};
struct PassStage<'a> {
    shader: Shader<'a>,
    layout: Layout,
}

impl PassStage<'_> {
    fn spec(&self, entry: &'static str) -> StageSpec<'_> {
        StageSpec {
            shader: &self.shader,
            layout: &self.layout,
            entry,
        }
    }
}

pub struct Shaders<'a> {
    vertex: PassStage<'a>,
    fragment: PassStage<'a>,
}

/// Separate ABI: a CPU-evaluated `ParticleFrame` cannot be submitted here.
pub struct BallisticShaders<'a>(Shaders<'a>);

impl<'a> BallisticShaders<'a> {
    pub fn parse(vertex: &'a [u8], fragment: &'a [u8]) -> Result<Self, Error> {
        let bindings = vec![
            Binding {
                kind: Kind::ReadBuffer,
                slot: 0,
                bytes: size_of::<ParticleSeed>() as u32,
            },
            Binding {
                kind: Kind::ReadBuffer,
                slot: 1,
                bytes: size_of::<CurveSample>() as u32,
            },
            Binding {
                kind: Kind::Uniform,
                slot: 0,
                bytes: size_of::<Params>() as u32,
            },
        ];
        let shaders = Self(Shaders::with_bindings(vertex, fragment, bindings)?);
        shaders.program().select(&FORMATS)?;
        Ok(shaders)
    }

    pub fn program(&self) -> Program<'_> {
        Program {
            vertex: self.0.vertex.spec("ballistic_vertex"),
            fragment: self.0.fragment.spec("ballistic_fragment"),
        }
    }
}

impl<'a> Shaders<'a> {
    /// Parse trusted offline packages. Match against the storage stride and
    /// vertex uniform emitted by the host, not the package's own reflection.
    pub fn parse(vertex: &'a [u8], fragment: &'a [u8]) -> Result<Self, Error> {
        let slot = |kind, bytes| Binding {
            kind,
            slot: 0,
            bytes,
        };
        Self::with_bindings(
            vertex,
            fragment,
            vec![slot(Kind::ReadBuffer, 64), slot(Kind::Uniform, 48)],
        )
    }

    fn with_bindings(
        vertex: &'a [u8],
        fragment: &'a [u8],
        bindings: Vec<Binding>,
    ) -> Result<Self, Error> {
        let stage = |bytes, stage, bindings| -> Result<_, Error> {
            Ok(PassStage {
                shader: Shader::from_bytes(bytes).map_err(Error::Shader)?,
                layout: Layout::new(stage, [0; 3], bindings).map_err(Error::Shader)?,
            })
        };
        Ok(Self {
            vertex: stage(vertex, Stage::Vertex, bindings)?,
            fragment: stage(
                fragment,
                Stage::Fragment,
                vec![Binding {
                    kind: Kind::Sampler,
                    slot: 0,
                    bytes: 0,
                }],
            )?,
        })
    }

    pub fn program(&self) -> Program<'_> {
        Program {
            vertex: self.vertex.spec("particle_vertex"),
            fragment: self.fragment.spec("particle_fragment"),
        }
    }
}
