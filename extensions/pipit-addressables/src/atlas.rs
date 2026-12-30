//! 离线合图集：MaxRects 排版、2 的幂页尺寸和边缘扩展，输出页 PNG 与子图区域。
//! 页尺寸是 2 的幂；当前输出 PNG，不承担 GPU 块压缩格式的对齐。

use crate::{
    config::AtlasRule,
    images::{EncodeEffort, encode_png},
    pack::invalid,
};
use image::RgbaImage;
use std::io;

/// 子图在页上的实际像素区域（不含边缘扩展）。
#[derive(Debug, Clone)]
pub struct PackedSprite {
    pub address: String,
    /// 页下标，对应 `PackedAtlas::pages`。
    pub page: usize,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug)]
pub struct PackedAtlas {
    /// 页 PNG 字节与边长；下标即 `PackedSprite::page`。
    pub pages: Vec<(Vec<u8>, u32)>,
    pub sprites: Vec<PackedSprite>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl Rect {
    fn contains(&self, other: &Rect) -> bool {
        self.x <= other.x
            && self.y <= other.y
            && self.x + self.w >= other.x + other.w
            && self.y + self.h >= other.y + other.h
    }
    fn intersects(&self, other: &Rect) -> bool {
        self.x < other.x + other.w
            && other.x < self.x + self.w
            && self.y < other.y + other.h
            && other.y < self.y + self.h
    }
}

/// MaxRects（Best Short Side Fit）；无旋转，输入顺序确定时布局可复现。
struct MaxRects {
    free: Vec<Rect>,
}

impl MaxRects {
    fn new(size: u32) -> Self {
        Self {
            free: vec![Rect {
                x: 0,
                y: 0,
                w: size,
                h: size,
            }],
        }
    }

    fn insert(&mut self, w: u32, h: u32) -> Option<Rect> {
        let mut best: Option<(u32, u32, Rect)> = None;
        for rect in &self.free {
            if w > rect.w || h > rect.h {
                continue;
            }
            // 最短边剩余最小者优先，其次最长边剩余。
            let candidate = (
                (rect.w - w).min(rect.h - h),
                (rect.w - w).max(rect.h - h),
                *rect,
            );
            if best.is_none_or(|best| (candidate.0, candidate.1) < (best.0, best.1)) {
                best = Some(candidate);
            }
        }
        let (_, _, mut placed) = best?;
        placed.w = w;
        placed.h = h;
        self.split(&placed);
        Some(placed)
    }

    /// 用放置矩形切割所有重叠空闲区，再移除被其他空闲区完全包含的冗余项。
    fn split(&mut self, placed: &Rect) {
        let mut next = Vec::with_capacity(self.free.len() * 2);
        for rect in &self.free {
            if !rect.intersects(placed) {
                next.push(*rect);
                continue;
            }
            let left = placed.x.saturating_sub(rect.x);
            let top = placed.y.saturating_sub(rect.y);
            let right = (rect.x + rect.w).saturating_sub(placed.x + placed.w);
            let bottom = (rect.y + rect.h).saturating_sub(placed.y + placed.h);
            for cut in [
                Rect {
                    x: rect.x,
                    y: rect.y,
                    w: left,
                    h: rect.h,
                },
                Rect {
                    x: placed.x + placed.w,
                    y: rect.y,
                    w: right,
                    h: rect.h,
                },
                Rect {
                    x: rect.x,
                    y: rect.y,
                    w: rect.w,
                    h: top,
                },
                Rect {
                    x: rect.x,
                    y: placed.y + placed.h,
                    w: rect.w,
                    h: bottom,
                },
            ] {
                if cut.w > 0 && cut.h > 0 {
                    next.push(cut);
                }
            }
        }
        let mut pruned = Vec::with_capacity(next.len());
        for (index, rect) in next.iter().enumerate() {
            let redundant = next
                .iter()
                .enumerate()
                .any(|(other, candidate)| other != index && candidate.contains(rect));
            if !redundant {
                pruned.push(*rect);
            }
        }
        self.free = pruned;
    }
}

/// 依次尝试从小到大的 2 的幂页；都装不下时以 `max_size` 分页继续。
/// 子图按面积降序排版，保证相同输入得到相同布局。
pub fn build_atlas(
    sprites: Vec<(String, RgbaImage)>,
    rule: &AtlasRule,
    effort: EncodeEffort,
) -> io::Result<PackedAtlas> {
    rule.validate("图集")?;
    let padding = rule.padding;
    let mut sprites = sprites;
    sprites.sort_by_key(|(_, image)| std::cmp::Reverse(image.width() * image.height()));
    for (address, image) in &sprites {
        let padded = (
            image.width().checked_add(2 * padding),
            image.height().checked_add(2 * padding),
        );
        if image.width() == 0
            || image.height() == 0
            || padded.0.is_none_or(|w| w > rule.max_size)
            || padded.1.is_none_or(|h| h > rule.max_size)
        {
            return Err(invalid(format!(
                "子图 {address} 含边缘扩展后超过图集页上限 {}",
                rule.max_size
            )));
        }
    }
    let padded_size =
        |image: &RgbaImage| (image.width() + 2 * padding, image.height() + 2 * padding);
    let mut placements: Vec<Option<(usize, Rect)>> = vec![None; sprites.len()];
    let mut page_sizes: Vec<u32> = Vec::new();
    let mut size = 64_u32;
    while page_sizes.is_empty() && size <= rule.max_size {
        let mut rects = MaxRects::new(size);
        let fits = sprites.iter().enumerate().all(|(index, (_, image))| {
            let (w, h) = padded_size(image);
            placements[index] = rects.insert(w, h).map(|rect| (0, rect));
            placements[index].is_some()
        });
        if fits {
            page_sizes.push(size);
        } else {
            placements.iter_mut().for_each(|slot| *slot = None);
            size *= 2;
        }
    }
    if page_sizes.is_empty() {
        let mut unplaced: Vec<usize> = (0..sprites.len()).collect();
        while !unplaced.is_empty() {
            let page = page_sizes.len();
            page_sizes.push(rule.max_size);
            let mut rects = MaxRects::new(rule.max_size);
            let mut placed_this_page = 0;
            unplaced.retain(|&index| {
                let (w, h) = padded_size(&sprites[index].1);
                match rects.insert(w, h) {
                    Some(rect) => {
                        placements[index] = Some((page, rect));
                        placed_this_page += 1;
                        false
                    }
                    None => true,
                }
            });
            if placed_this_page == 0 {
                return Err(invalid("图集排版失败：页尺寸不足以容纳子图"));
            }
        }
    }
    // 分页仍按上限排版，输出按含 padding 的占用范围收缩，避免尾页浪费显存。
    page_sizes.fill(64);
    for &(page, rect) in placements.iter().flatten() {
        let extent = (rect.x + rect.w).max(rect.y + rect.h);
        page_sizes[page] = page_sizes[page].max(extent.next_power_of_two());
    }
    let mut packed = PackedAtlas {
        pages: Vec::new(),
        sprites: Vec::new(),
    };
    for (page_index, &size) in page_sizes.iter().enumerate() {
        let mut canvas = RgbaImage::new(size, size);
        for (index, (address, image)) in sprites.iter().enumerate() {
            let Some((page, rect)) = placements[index] else {
                continue;
            };
            if page != page_index {
                continue;
            }
            blit(&mut canvas, &rect, image, padding);
            packed.sprites.push(PackedSprite {
                address: address.clone(),
                page: page_index,
                x: rect.x + padding,
                y: rect.y + padding,
                width: image.width(),
                height: image.height(),
            });
        }
        packed.pages.push((
            encode_png(&image::DynamicImage::ImageRgba8(canvas), effort)?,
            size,
        ));
    }
    Ok(packed)
}

/// 复制子图像素并把边缘向外延伸 `padding` 圈，双线性采样不会漏进相邻子图。
fn blit(canvas: &mut RgbaImage, rect: &Rect, image: &RgbaImage, padding: u32) {
    for dy in 0..rect.h {
        let y = (dy as i64 - padding as i64).clamp(0, image.height() as i64 - 1) as u32;
        for dx in 0..rect.w {
            let x = (dx as i64 - padding as i64).clamp(0, image.width() as i64 - 1) as u32;
            canvas.put_pixel(rect.x + dx, rect.y + dy, *image.get_pixel(x, y));
        }
    }
}
