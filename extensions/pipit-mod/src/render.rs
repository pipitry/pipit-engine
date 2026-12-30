use super::*;
#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub enum Blend {
    #[default]
    Alpha,
    Add,
    Opaque,
}
#[derive(Clone, Debug)]
pub struct CpuMeshSubmission {
    pub texture: ResourceId,
    pub blend: Blend,
    pub layer: i16,
    /// Interleaved position, UV, straight RGBA.
    pub vertices: Vec<[f32; 8]>,
    pub indices: Vec<u32>,
}
impl CpuMeshSubmission {
    pub fn validate(&self) -> Result<()> {
        if !(3..=65536).contains(&self.vertices.len())
            || !(3..=196608).contains(&self.indices.len())
            || !self.indices.len().is_multiple_of(3)
        {
            return Err(ModError::Quota);
        }
        if self
            .indices
            .iter()
            .any(|&i| i as usize >= self.vertices.len())
            || self.vertices.iter().any(|v| {
                v[..2].iter().any(|x| !x.is_finite() || x.abs() > 65536.)
                    || v[2..].iter().any(|x| !(0.0..=1.).contains(x))
            })
        {
            return Err(invalid("mesh"));
        }
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct GpuShaderSpec {
    pub id: ResourceId,
    pub bytes: Vec<u8>,
    pub uniform_floats: usize,
}
#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub enum Target {
    #[default]
    Scene,
    Offscreen,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GpuDrawSubmission {
    pub shader: ResourceId,
    pub uniforms: Vec<f32>,
    #[serde(default)]
    pub blend: Blend,
    #[serde(default)]
    pub target: Target,
}
impl GpuDrawSubmission {
    pub fn validate(&self, spec: &GpuShaderSpec) -> Result<()> {
        let n = self.uniforms.len();
        if self.shader != spec.id
            || n != spec.uniform_floats
            || !(4..=64).contains(&n)
            || !n.is_multiple_of(4)
            || self
                .uniforms
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 65536.)
        {
            return Err(invalid("uniform ABI"));
        }
        Ok(())
    }
}
