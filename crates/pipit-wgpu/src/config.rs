use super::*;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderPolicy {
    #[default]
    Auto,
    ForceWgsl,
    ForceSpirV,
}
impl ShaderPolicy {
    pub fn formats(self) -> &'static [Format] {
        match self {
            Self::Auto => &[Format::Wgsl, Format::SpirV],
            Self::ForceWgsl => &[Format::Wgsl],
            Self::ForceSpirV => &[Format::SpirV],
        }
    }
}
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdapterPolicy {
    #[default]
    HighPerformance,
    LowPower,
    Software,
}
#[derive(Clone, Copy, Debug)]
pub struct TransferLimits {
    pub baseline: u32,
    pub max_bytes: u32,
}
impl Default for TransferLimits {
    fn default() -> Self {
        Self {
            baseline: 4 << 20,
            max_bytes: 64 << 20,
        }
    }
}
impl TransferLimits {
    pub(crate) fn padded(self, bytes: u32) -> Result<u32, Error> {
        let spare = self
            .max_bytes
            .checked_sub(bytes)
            .ok_or(Error::InvalidLimits)?;
        let mut n = bytes.next_multiple_of(512).min(bytes + spare % 512);
        if let Some(left) = self.baseline.checked_sub(bytes) {
            n = n.min(bytes + left % 512);
        }
        Ok(n)
    }
}
#[derive(Clone, Copy, Debug)]
pub struct UniformLimits {
    pub page_bytes: u32,
    pub max_pages: usize,
}
impl Default for UniformLimits {
    fn default() -> Self {
        Self {
            page_bytes: 65536,
            max_pages: 256,
        }
    }
}
/// Hard limits on physical copy buffers, including row padding.
#[derive(Clone, Copy, Debug)]
pub struct StagingLimits {
    /// Per flight (two flights): the aligned baseline plus transient uploads,
    /// including uniforms. This must cover the configured baseline.
    pub upload_bytes: u64,
    /// Device-wide across all recorded, in-flight and retained downloads.
    pub readback_bytes: u64,
}
impl Default for StagingLimits {
    fn default() -> Self {
        Self {
            upload_bytes: 128 << 20,
            readback_bytes: 128 << 20,
        }
    }
}
#[derive(Default, Clone, Copy, Debug)]
pub struct DeviceConfig {
    pub shader_policy: ShaderPolicy,
    pub transfer: TransferLimits,
    pub staging: StagingLimits,
    pub uniform: UniformLimits,
    pub adapter: AdapterPolicy,
}
impl DeviceConfig {
    pub(crate) fn validate(self) -> Result<(), Error> {
        let TransferLimits {
            baseline,
            max_bytes,
        } = self.transfer;
        let UniformLimits {
            page_bytes,
            max_pages,
        } = self.uniform;
        if baseline == 0
            || baseline > max_bytes
            || self.staging.upload_bytes < u64::from(baseline).next_multiple_of(8)
            || self.staging.readback_bytes < 8
            || max_bytes > 1 << 30
            || !(4..=1 << 30).contains(&page_bytes)
            || !page_bytes.is_multiple_of(4)
            || max_pages == 0
        {
            return Err(Error::InvalidLimits);
        }
        Ok(())
    }
}
#[test]
fn default_upload_cap_is_independent_of_logical_limits() {
    let mut config = DeviceConfig::default();
    let cap = 128 << 20;
    assert_eq!(config.staging.upload_bytes, cap);
    config.transfer.baseline = cap as u32 + 8;
    config.transfer.max_bytes = config.transfer.baseline;
    assert!(matches!(config.validate(), Err(Error::InvalidLimits)));
    config.staging.upload_bytes = cap + 8;
    assert!(config.validate().is_ok());
}

/// Backend work, separately from the application's transfer counters.
#[derive(Clone, Copy, Default, Debug)]
pub struct BackendMetrics {
    pub uniform_pages: u64,
    pub uniform_bytes: u64,
    pub render_passes: u64,
    pub mip_passes: u64,
    pub pipeline_hits: u64,
    pub bind_group_hits: u64,
    pub bind_groups: u64,
    pub wgsl_pipelines: u64,
    pub spirv_pipelines: u64,
}
