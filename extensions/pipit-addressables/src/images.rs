//! 离线打包时按平台缩放 PNG，可保留 PNG 或将不透明背景编码为 JPEG。

use crate::{config::Platform, pack::invalid};
use image::{
    DynamicImage, GenericImageView, ImageFormat, Rgba, Rgba32FImage,
    codecs::{jpeg, png},
};
use serde::{Deserialize, Serialize};
use std::io;

pub use crate::config::MAX_IMAGE_SIZE;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResizeFilter {
    Nearest,
    Triangle,
    CatmullRom,
    Gaussian,
    Lanczos3,
}

impl From<ResizeFilter> for image::imageops::FilterType {
    fn from(filter: ResizeFilter) -> Self {
        match filter {
            ResizeFilter::Nearest => Self::Nearest,
            ResizeFilter::Triangle => Self::Triangle,
            ResizeFilter::CatmullRom => Self::CatmullRom,
            ResizeFilter::Gaussian => Self::Gaussian,
            ResizeFilter::Lanczos3 => Self::Lanczos3,
        }
    }
}

/// PNG 无损重编码强度：用离线打包时间换体积。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EncodeEffort {
    Fast,
    Normal,
    Best,
}

impl From<EncodeEffort> for png::CompressionType {
    fn from(effort: EncodeEffort) -> Self {
        match effort {
            EncodeEffort::Fast => Self::Fast,
            EncodeEffort::Normal => Self::Default,
            EncodeEffort::Best => Self::Best,
        }
    }
}

/// `auto` 只丢弃逐像素验证过用不上的通道，像素值本身不变。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorMode {
    Keep,
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageEncoding {
    Png,
    Jpeg,
    /// Legacy offline interchange, never needed by the native reader.
    Basis,
    Native,
    Bc7,
    Astc4x4,
    Rgba8,
}
impl ImageEncoding {
    pub(crate) fn native(self) -> bool {
        matches!(self, Self::Native | Self::Bc7 | Self::Astc4x4 | Self::Rgba8)
    }
}

/// 一条图片处理配置。字段为 `None` 表示沿用上一层，全部未设置时保持源文件原始字节。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageRule {
    /// 省略表示全平台默认；写明平台则只覆写该平台。
    #[serde(rename = "@platform", default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<Platform>,
    #[serde(rename = "@max-size", default, skip_serializing_if = "Option::is_none")]
    pub max_size: Option<u32>,
    #[serde(rename = "@filter", default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<ResizeFilter>,
    #[serde(rename = "@effort", default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<EncodeEffort>,
    #[serde(rename = "@color", default, skip_serializing_if = "Option::is_none")]
    pub color: Option<ColorMode>,
    #[serde(rename = "@format", default, skip_serializing_if = "Option::is_none")]
    pub format: Option<ImageEncoding>,
    /// Transfer function of source RGB, not a request for gamma conversion.
    #[serde(rename = "@srgb", default, skip_serializing_if = "Option::is_none")]
    pub srgb: Option<bool>,
    #[serde(
        rename = "@jpeg-quality",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub jpeg_quality: Option<u8>,
}

impl ImageRule {
    /// 覆写层写明的字段生效，其余沿用上一层；平台限定不进入合并结果。
    pub(crate) fn merge(&mut self, other: &Self) {
        self.max_size = other.max_size.or(self.max_size);
        self.filter = other.filter.or(self.filter);
        self.effort = other.effort.or(self.effort);
        self.color = other.color.or(self.color);
        self.format = other.format.or(self.format);
        self.srgb = other.srgb.or(self.srgb);
        self.jpeg_quality = other.jpeg_quality.or(self.jpeg_quality);
    }

    pub(crate) fn validate(&self, scope: &str) -> io::Result<()> {
        if self
            .max_size
            .is_some_and(|size| size == 0 || size > MAX_IMAGE_SIZE)
        {
            return Err(invalid(format!(
                "{scope} 的 image max-size 必须在 1..={MAX_IMAGE_SIZE}"
            )));
        }
        if self
            .jpeg_quality
            .is_some_and(|quality| !(1..=100).contains(&quality))
        {
            return Err(invalid(format!(
                "{scope} 的 image jpeg-quality 必须在 1..=100"
            )));
        }
        Ok(())
    }

    /// 只处理 PNG；单独写 `filter` 不改变任何像素，因此仍然原样存储。
    pub(crate) fn applies_to(&self, path: &str) -> bool {
        (self.max_size.is_some()
            || self.effort.is_some()
            || self.color == Some(ColorMode::Auto)
            || self.format.is_some_and(|f| f != ImageEncoding::Png))
            && is_png(path)
    }

    /// 使用真实扩展名；逻辑地址不变。
    pub fn output_path(&self, path: &str) -> String {
        let extension = match self.format {
            Some(f) if f.native() && is_png(path) => Some("ptex"),
            Some(ImageEncoding::Jpeg) if is_png(path) => Some("jpg"),
            Some(ImageEncoding::Basis) if is_png(path) => Some("basis"),
            _ => None,
        };
        match extension {
            Some(extension) => std::path::Path::new(path)
                .with_extension(extension)
                .to_string_lossy()
                .into_owned(),
            None => path.to_owned(),
        }
    }

    /// 解码并按 `max-size` 等比缩放；不做通道裁剪和编码，供合图集复用。
    pub(crate) fn decode_scaled(&self, raw: &[u8]) -> io::Result<DynamicImage> {
        Ok(self.scale(decode_png(raw)?))
    }

    fn scale(&self, decoded: DynamicImage) -> DynamicImage {
        let Some(max) = self.max_size else {
            return decoded;
        };
        if decoded.width() <= max && decoded.height() <= max {
            return decoded;
        }
        let filter = self.filter.unwrap_or(ResizeFilter::Lanczos3);
        if !decoded.has_alpha() || filter == ResizeFilter::Nearest {
            return decoded.resize(max, max, filter.into());
        }
        // 输入/输出是 straight alpha；滤波前预乘，避免透明像素的 RGB 污染边缘。
        // 浮点中间值避免预乘时丢失低 alpha 和 16 位输入的精度。
        let color = decoded.color();
        let mut premultiplied = decoded.into_rgba32f();
        for pixel in premultiplied.pixels_mut() {
            let alpha = pixel[3];
            for channel in &mut pixel.0[..3] {
                *channel *= alpha;
            }
        }
        let resized = DynamicImage::ImageRgba32F(premultiplied)
            .resize(max, max, filter.into())
            .into_rgba32f();
        let resized = DynamicImage::ImageRgba32F(unpremultiply(&resized));
        match color {
            image::ColorType::La8 => resized.into_luma_alpha8().into(),
            image::ColorType::La16 => resized.into_luma_alpha16().into(),
            image::ColorType::Rgba8 => resized.into_rgba8().into(),
            image::ColorType::Rgba16 => resized.into_rgba16().into(),
            _ => unreachable!("PNG alpha images use 8-bit or 16-bit channels"),
        }
    }

    /// PNG 仅在尺寸未变化且重编码无体积收益时保留原文件；JPEG 始终转换。
    pub(crate) fn encode(&self, raw: &[u8]) -> io::Result<Option<Vec<u8>>> {
        let decoded = decode_png(raw)?;
        if let Some(f) = self.format
            && (f.native() || f == ImageEncoding::Basis)
        {
            let rgba = self.scale(decoded).into_rgba8();
            let srgb = self.srgb.unwrap_or(true);
            if f == ImageEncoding::Rgba8 {
                use crate::native_block::Format;
                return native_page(
                    rgba.dimensions(),
                    if srgb {
                        Format::Rgba8Srgb
                    } else {
                        Format::Rgba8Unorm
                    },
                    rgba.into_raw(),
                )
                .map(Some);
            }
            #[cfg(feature = "build")]
            return encode_blocks(&rgba, f, srgb).map(Some);
            #[cfg(not(feature = "build"))]
            return Err(invalid(
                "block encoding requires pipit-addressables/build (pack with --features offline)",
            ));
        }
        if self.format == Some(ImageEncoding::Jpeg) {
            // JPEG 无透明通道；在缩放前验证，避免缩小掩盖透明像素。
            let opaque = match &decoded {
                DynamicImage::ImageLumaA8(image) => image.pixels().all(|pixel| pixel[1] == u8::MAX),
                DynamicImage::ImageLumaA16(image) => {
                    image.pixels().all(|pixel| pixel[1] == u16::MAX)
                }
                DynamicImage::ImageRgba8(image) => image.pixels().all(|pixel| pixel[3] == u8::MAX),
                DynamicImage::ImageRgba16(image) => {
                    image.pixels().all(|pixel| pixel[3] == u16::MAX)
                }
                _ => true,
            };
            if !opaque {
                return Err(invalid("JPEG 不支持透明像素，请保留 PNG"));
            }
            let rgb = self.scale(decoded).into_rgb8();
            let mut encoded = Vec::new();
            jpeg::JpegEncoder::new_with_quality(&mut encoded, self.jpeg_quality.unwrap_or(95))
                .encode_image(&rgb)
                .map_err(|error| invalid(format!("JPEG 编码失败: {error}")))?;
            return Ok(Some(encoded));
        }
        let original_size = decoded.dimensions();
        let mut decoded = self.scale(decoded);
        let resized = decoded.dimensions() != original_size;
        if self.color == Some(ColorMode::Auto) {
            decoded = prune_channels(decoded);
        }
        let encoded = encode_png(&decoded, self.effort.unwrap_or(EncodeEffort::Normal))?;
        Ok((resized || encoded.len() < raw.len()).then_some(encoded))
    }
}

/// 恢复 straight alpha。全透明像素取相邻可见像素按 alpha 加权的颜色，
/// 运行时 straight alpha 双线性采样跨过边缘时不会混入黑色。
fn unpremultiply(premultiplied: &Rgba32FImage) -> Rgba32FImage {
    let (width, height) = premultiplied.dimensions();
    Rgba32FImage::from_fn(width, height, |x, y| {
        let alpha = premultiplied.get_pixel(x, y)[3];
        let radius = if alpha > 0.0 { 0 } else { 1 };
        let (mut color, mut weight) = ([0.0_f32; 3], 0.0);
        for ny in y.saturating_sub(radius)..=(y + radius).min(height - 1) {
            for nx in x.saturating_sub(radius)..=(x + radius).min(width - 1) {
                let pixel = premultiplied.get_pixel(nx, ny);
                if pixel[3] > 0.0 {
                    for (sum, channel) in color.iter_mut().zip(&pixel.0[..3]) {
                        *sum += channel;
                    }
                    weight += pixel[3];
                }
            }
        }
        let color = color.map(|sum| {
            if weight > 0.0 {
                (sum / weight).clamp(0.0, 1.0)
            } else {
                0.0
            }
        });
        Rgba([color[0], color[1], color[2], alpha.clamp(0.0, 1.0)])
    })
}

/// 合图集组内每个子图独立按此判定；页本身总是重编码。
pub(crate) fn is_png(path: &str) -> bool {
    path.rsplit('.')
        .next()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
}

pub(crate) fn decode_png(raw: &[u8]) -> io::Result<DynamicImage> {
    image::load_from_memory_with_format(raw, ImageFormat::Png)
        .map_err(|error| invalid(format!("PNG 解码失败: {error}")))
}

pub(crate) fn encode_png(decoded: &DynamicImage, effort: EncodeEffort) -> io::Result<Vec<u8>> {
    let mut encoded = Vec::new();
    let encoder =
        png::PngEncoder::new_with_quality(&mut encoded, effort.into(), png::FilterType::Adaptive);
    decoded
        .write_with_encoder(encoder)
        .map_err(|error| invalid(format!("PNG 编码失败: {error}")))?;
    Ok(encoded)
}

fn native_page(
    (width, height): (u32, u32),
    format: crate::native_block::Format,
    bytes: Vec<u8>,
) -> io::Result<Vec<u8>> {
    crate::native_block::Header {
        width,
        height,
        format,
        mip_count: 1,
    }
    .wrap(bytes)
}

#[cfg(feature = "build")]
fn encode_blocks(
    rgba: &image::RgbaImage,
    target: ImageEncoding,
    srgb: bool,
) -> io::Result<Vec<u8>> {
    use crate::basis::{BasisDecoder, SupportedFormats};
    let (width, height) = rgba.dimensions();
    if width.max(height) > MAX_IMAGE_SIZE
        || rgba.as_raw().len() as u64 > crate::pack::MAX_ASSET_SIZE
    {
        return Err(invalid("image too large"));
    }
    let encoded = encode_basis(rgba, srgb)?;
    if target == ImageEncoding::Basis {
        if !srgb {
            return Err(invalid("linear authoring requires PTEX output"));
        }
        return Ok(encoded);
    }
    let supported = SupportedFormats {
        bc7_srgb: target == ImageEncoding::Bc7,
        astc4x4_srgb: target == ImageEncoding::Astc4x4,
        bc7_unorm: target == ImageEncoding::Bc7,
        astc4x4_unorm: target == ImageEncoding::Astc4x4,
    };
    let page = BasisDecoder { supported, mip: 0 }.transcode(&encoded)?;
    if (page.width, page.height) != (width, height) || page.format.block_dimensions() != (4, 4) {
        return Err(invalid("unexpected offline block format"));
    }
    // UASTC 0.3.1 may mark its intermediate sRGB even with perceptual
    // weighting disabled. The codec is identical for both views: only the
    // source rule determines the transfer function of the final PTEX.
    native_page((width, height), supported.select(srgb), page.bytes)
}

#[cfg(feature = "build")]
fn encode_basis(rgba: &image::RgbaImage, srgb: bool) -> io::Result<Vec<u8>> {
    use basis_universal::{BasisTextureFormat, ColorSpace, Compressor, CompressorParams};
    let (width, height) = rgba.dimensions();
    let mut params = CompressorParams::new();
    params.set_basis_format(BasisTextureFormat::UASTC4x4);
    params.set_color_space(if srgb {
        ColorSpace::Srgb
    } else {
        ColorSpace::Linear
    });
    params.set_generate_mipmaps(false);
    params.set_uastc_quality_level(basis_universal::UASTC_QUALITY_DEFAULT);
    {
        let mut source = params.source_image_mut(0);
        source.init(rgba.as_raw(), width, height, 4);
    }
    let mut compressor = Compressor::new(num_encode_threads());
    // SAFETY: params 在 compressor 处理期间保持有效，且仅单线程本地使用。
    unsafe {
        compressor.init(&params);
        compressor
            .process()
            .map_err(|error| invalid(format!("basis 编码失败: {error:?}")))?;
    }
    Ok(compressor.basis_file().to_vec())
}

#[cfg(feature = "build")]
fn num_encode_threads() -> u32 {
    std::thread::available_parallelism()
        .map(|count| count.get() as u32)
        .unwrap_or(1)
}

/// 逐像素确认 alpha 和彩色通道确实用不上再丢弃；16 位图保持原样，不降低精度。
fn prune_channels(decoded: DynamicImage) -> DynamicImage {
    use image::ColorType::{L8, La8, Rgb8, Rgba8};
    if !matches!(decoded.color(), L8 | La8 | Rgb8 | Rgba8) {
        return decoded;
    }
    let (mut opaque, mut gray) = (true, true);
    for (_, _, pixel) in decoded.pixels() {
        opaque &= pixel[3] == u8::MAX;
        gray &= pixel[0] == pixel[1] && pixel[1] == pixel[2];
        if !opaque && !gray {
            return decoded;
        }
    }
    match (gray, opaque) {
        (true, true) => decoded.to_luma8().into(),
        (true, false) => decoded.to_luma_alpha8().into(),
        (false, true) => decoded.to_rgb8().into(),
        (false, false) => decoded,
    }
}
