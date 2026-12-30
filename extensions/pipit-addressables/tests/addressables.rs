//! 离线配置、图像处理、增量发布与共享格式校验，不依赖 Bevy 运行时。

use std::{fs, io, path::Path, time::Duration};

#[path = "addressables/images.rs"]
mod images;
#[path = "addressables/packages.rs"]
mod packages;
mod support;
use image::GenericImageView;
use pipit_addressables::{
    build::{
        BuildOptions, BuildReport, build_catalog, build_catalog_with_options, cache_directory,
    },
    catalog::AssetCatalog,
    config::{AssetConfig, BuildConfig, GroupConfig, Platform},
    geometry::UVec2,
    images::{ColorMode, EncodeEffort, ImageEncoding, ImageRule, ResizeFilter},
    pack::{AssetPack, Compression},
};

impl Fixture {
    fn build(&self, config: &BuildConfig) -> BuildReport {
        self.build_for(config, Platform::Macos)
    }

    fn build_for(&self, config: &BuildConfig, platform: Platform) -> BuildReport {
        build_catalog(
            self.0.join("assets"),
            config,
            self.0.join("packs"),
            platform,
        )
        .unwrap()
    }
}
use support::Fixture;

/// 可预测的渐变图，便于断言缩放尺寸和通道裁剪后的像素一致性。
fn png(width: u32, height: u32, opaque: bool) -> Vec<u8> {
    let mut buffer = image::RgbaImage::new(width, height);
    for (x, y, pixel) in buffer.enumerate_pixels_mut() {
        let alpha = if opaque { u8::MAX } else { (x % 256) as u8 };
        *pixel = image::Rgba([(x % 256) as u8, (y % 256) as u8, 128, alpha]);
    }
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(buffer)
        .write_to(&mut io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    bytes
}

fn one_group(paths: &[&str], compression: Compression) -> BuildConfig {
    BuildConfig {
        version: 1,
        images: Vec::new(),
        groups: vec![GroupConfig {
            name: "main".into(),
            compression,
            level: None,
            images: Vec::new(),
            atlas: None,
            assets: paths
                .iter()
                .map(|path| AssetConfig {
                    path: (*path).into(),
                    address: None,
                    platforms: "*".into(),
                })
                .collect(),
        }],
    }
}

fn xml(groups: &str) -> BuildConfig {
    BuildConfig::from_xml(&format!(
        "<addressables version=\"1\">{groups}</addressables>"
    ))
    .unwrap()
}

fn rebuilt_groups(report: &BuildReport) -> Vec<&str> {
    report
        .groups
        .iter()
        .filter(|g| !g.reused)
        .map(|g| g.name.as_str())
        .collect()
}

#[test]
fn xml_configuration_validates_platforms_names_and_compression_options() {
    let valid = r#"<?xml version="1.0"?><addressables version="1">
      <group name="main" compression="zstd" level="19">
        <asset address="角色/a&amp;b" path="a&amp;b.blob" platforms="android, ios"/>
        <asset path="common.blob"/>
      </group>
    </addressables>"#;
    let config = BuildConfig::from_xml(valid).unwrap();
    let asset = &config.groups[0].assets[0];
    assert_eq!(asset.path, "a&b.blob");
    assert_eq!(asset.address.as_deref(), Some("角色/a&b"));
    assert!(asset.included_on(Platform::Android).unwrap());
    assert!(asset.included_on(Platform::Ios).unwrap());
    assert!(!asset.included_on(Platform::Macos).unwrap());
    assert!(
        config.groups[0].assets[1]
            .included_on(Platform::Web)
            .unwrap()
    );
    for invalid in [
        valid.replace("addressables", "wrong-root"),
        valid.replace("version=\"1\"", "version=\"2\""),
        valid.replace("platforms=", "platform="),
        valid.replace("android, ios", "andriod"),
        valid.replace("android, ios", "*,android"),
        valid.replace("android, ios", ""),
        valid.replace("android, ios", "android,"),
        valid.replace("name=\"main\"", "name=\"../main\""),
        valid.replace("compression=\"zstd\"", "compression=\"unknown\""),
        valid.replace("compression=\"zstd\"", "compression=\"lz4\""),
        valid.replace("level=\"19\"", "level=\"20\""),
        valid.replace("level=\"19\"", "level=\"0\""),
        valid.replace("path=\"common.blob\"", "path=\"../common.blob\""),
        valid.replace("a&amp;b.blob", "a.blob.meta"),
        format!("{valid}<addressables version=\"1\"/>"),
        format!("<!DOCTYPE addressables>{valid}"),
        format!("{valid}garbage"),
        valid.replace("</addressables>", ""),
    ] {
        assert!(BuildConfig::from_xml(&invalid).is_err(), "{invalid}");
    }
    assert!("*".parse::<Platform>().is_err(), "打包目标必须是具体平台");
}

#[test]
fn image_rules_merge_platform_overrides_on_top_of_all_platform_defaults() {
    let valid = r#"<addressables version="1">
      <image effort="best" color="auto"/>
      <image platform="android" max-size="1024" filter="triangle" format="jpeg" jpeg-quality="90"/>
      <group name="main" compression="lz4">
        <image platform="android" max-size="512"/>
        <asset path="icon.png"/>
      </group>
    </addressables>"#;
    let config = BuildConfig::from_xml(valid).unwrap();
    let group = &config.groups[0];
    let desktop = config.image_rule(group, Platform::Macos);
    assert_eq!(desktop.max_size, None, "平台覆写不应泄漏到其他平台");
    assert_eq!(desktop.effort, Some(EncodeEffort::Best));
    assert_eq!(desktop.color, Some(ColorMode::Auto));
    assert_eq!(desktop.format, None);
    assert_eq!(desktop.jpeg_quality, None);
    let android = config.image_rule(group, Platform::Android);
    assert_eq!(android.max_size, Some(512), "group 覆写优先于根配置");
    assert_eq!(android.filter, Some(ResizeFilter::Triangle));
    assert_eq!(
        android.effort,
        Some(EncodeEffort::Best),
        "未写明的字段沿用默认"
    );
    assert_eq!(android.color, Some(ColorMode::Auto));
    assert_eq!(android.format, Some(ImageEncoding::Jpeg));
    assert_eq!(android.jpeg_quality, Some(90));
    assert_eq!(config.image_rule(group, Platform::Ios), desktop);
    for invalid in [
        valid.replace(
            "platform=\"android\" max-size=\"1024\"",
            "max-size=\"1024\"",
        ),
        valid.replace(
            "platform=\"android\" max-size=\"512\"",
            "platforms=\"android\"",
        ),
        valid.replace("max-size=\"512\"", "max-size=\"0\""),
        valid.replace("max-size=\"512\"", "max-size=\"16385\""),
        valid.replace("effort=\"best\"", "effort=\"maximum\""),
        valid.replace("filter=\"triangle\"", "filter=\"bilinear\""),
        valid.replace("color=\"auto\"", "color=\"palette\""),
        valid.replace("<image effort", "<image quality=\"3\" effort"),
        valid.replace("format=\"jpeg\"", "format=\"webp\""),
        valid.replace("jpeg-quality=\"90\"", "jpeg-quality=\"0\""),
        valid.replace("jpeg-quality=\"90\"", "jpeg-quality=\"101\""),
    ] {
        assert!(BuildConfig::from_xml(&invalid).is_err(), "{invalid}");
    }
}

#[test]
fn atlas_group_without_selected_pngs_keeps_plain_assets_loadable() {
    let fixture = Fixture::new();
    fixture.write("font.otf", b"font bytes");
    let config = xml(r#"
      <group name="ui" compression="lz4">
        <atlas/>
        <asset address="touch" path="missing.png" platforms="android"/>
        <asset address="font" path="font.otf"/>
      </group>"#);
    let report = fixture.build(&config);
    let catalog = AssetCatalog::open(&report.catalog).unwrap();
    assert_eq!(catalog.read("font.otf").unwrap(), b"font bytes");
    assert_eq!(report.groups[0].stats.files, 1, "不生成无子图的空页");
    assert!(catalog.atlas("ui").is_err());
}

#[test]
fn atlas_groups_pack_power_of_two_pages_with_pixel_exact_sprites() {
    let fixture = Fixture::new();
    let sources = [
        ("ui/a.png", png(64, 32, true)),
        ("ui/b.png", png(17, 23, false)),
        ("ui/c.png", png(40, 40, true)),
    ];
    for (path, bytes) in &sources {
        fixture.write(path, bytes);
    }
    fixture.write("ui/font.otf", b"font bytes");
    let config = xml(r#"
      <group name="ui" compression="lz4">
        <atlas max-size="256" padding="2"/>
        <asset address="ui/a" path="ui/a.png"/>
        <asset address="ui/a-alias" path="ui/a.png"/>
        <asset address="ui/b" path="ui/b.png"/>
        <asset address="ui/c" path="ui/c.png"/>
        <asset address="ui/font" path="ui/font.otf"/>
      </group>"#);
    let report = fixture.build(&config);
    let original_catalog = fs::read(&report.catalog).unwrap();
    let original_pack = fs::read(&report.groups[0].pak).unwrap();
    let report = fixture.build(&config);
    assert!(report.groups[0].reused, "图集页和地址区域一起复用");
    assert_eq!(fs::read(&report.catalog).unwrap(), original_catalog);
    let stats = &report.groups[0].stats;
    assert_eq!(stats.atlas_sprites, 3);
    assert_eq!(stats.files, 2, "三个子图合并后入包的是一页和字体");
    let catalog = AssetCatalog::open(&report.catalog).unwrap();
    for (path, _) in &sources {
        assert!(!catalog.files().contains_key(*path), "源文件不单独入包");
    }
    let atlas = catalog.atlas("ui").unwrap();
    assert!(atlas.sprites.contains_key("ui/a"));
    assert_eq!(atlas.sprites.len(), 4);
    assert_eq!(atlas.sprites["ui/a"].page, atlas.sprites["ui/a-alias"].page);
    assert_eq!(atlas.sprites["ui/a"].rect, atlas.sprites["ui/a-alias"].rect);
    assert_eq!(
        stats.source_bytes,
        sources
            .iter()
            .map(|(_, bytes)| bytes.len() as u64)
            .sum::<u64>()
            + 10
    );
    assert_eq!(atlas.pages.len(), 1);
    let size = atlas.pages[0].size;
    assert_eq!(
        (size.x.count_ones(), size.y.count_ones()),
        (1, 1),
        "页尺寸是 2 的幂"
    );
    assert!(size.x >= 64 && size.y >= 40);
    let page = image::load_from_memory(&catalog.read(&atlas.pages[0].path).unwrap())
        .unwrap()
        .to_rgba8();
    assert_eq!(page.dimensions(), (size.x, size.y));
    for (address, (_, source)) in [
        ("ui/a", &sources[0]),
        ("ui/b", &sources[1]),
        ("ui/c", &sources[2]),
    ] {
        let sprite = &atlas.sprites[address];
        let expected = image::load_from_memory(source).unwrap().to_rgba8();
        assert_eq!(
            (sprite.rect.width(), sprite.rect.height()),
            expected.dimensions(),
            "子图区域与源图尺寸一致"
        );
        for y in 0..expected.height() {
            for x in 0..expected.width() {
                assert_eq!(
                    page.get_pixel(sprite.rect.min.x + x, sprite.rect.min.y + y),
                    expected.get_pixel(x, y),
                    "{address} 在 ({x},{y}) 的像素应与源图一致"
                );
            }
        }
        assert_eq!(
            catalog.addresses().get(address).map(String::as_str),
            Some(atlas.pages[sprite.page].path.as_str()),
            "地址解析到页文件"
        );
    }
    assert_eq!(catalog.read("ui/font.otf").unwrap(), b"font bytes");

    let full = build_catalog_with_options(
        fixture.0.join("assets"),
        &config,
        fixture.0.join("packs"),
        Platform::Macos,
        BuildOptions { rebuild: true },
    )
    .unwrap();
    assert!(!full.groups[0].reused);
    assert_eq!(fs::read(&full.catalog).unwrap(), original_catalog);
    assert_eq!(fs::read(&full.groups[0].pak).unwrap(), original_pack);

    let mut repadded = config.clone();
    repadded.groups[0].atlas.as_mut().unwrap().padding = 4;
    let report = fixture.build(&repadded);
    assert!(!report.groups[0].reused, "图集排版参数变化必须重建页和区域");
    let repadded = AssetCatalog::open(&report.catalog).unwrap();
    assert_ne!(
        repadded.atlas("ui").unwrap().sprites["ui/a"].rect.min,
        atlas.sprites["ui/a"].rect.min
    );
}

#[test]
fn atlas_rejects_unnamed_png_and_invalid_page_size() {
    let fixture = Fixture::new();
    fixture.write("ui/a.png", &png(64, 32, true));
    for invalid in [
        // PNG 无地址：构建阶段报错。
        r#"<group name="ui" compression="lz4">
        <atlas/>
        <asset path="ui/a.png"/>
      </group>"#,
        // max-size 非 2 的幂：配置校验阶段报错。
        r#"<group name="ui" compression="lz4">
        <atlas max-size="3000"/>
        <asset address="ui/a" path="ui/a.png"/>
      </group>"#,
    ] {
        let config = BuildConfig::from_xml(&format!(
            "<addressables version=\"1\">{invalid}</addressables>"
        ));
        match config {
            Err(_) => continue,
            Ok(config) => assert!(
                build_catalog(
                    fixture.0.join("assets"),
                    &config,
                    fixture.0.join("packs"),
                    Platform::Macos,
                )
                .is_err(),
                "图集配置应当报错: {invalid}"
            ),
        }
    }
}

#[test]
fn atlas_overflow_pages_shrink_to_fit_their_contents() {
    let fixture = Fixture::new();
    fixture.write("large.png", &png(252, 252, true));
    fixture.write("small.png", &png(60, 60, true));
    let config = xml(r#"
      <group name="ui" compression="lz4">
        <atlas max-size="256" padding="2"/>
        <asset address="large" path="large.png"/>
        <asset address="small" path="small.png"/>
      </group>"#);
    let report = fixture.build(&config);
    let catalog = AssetCatalog::open(&report.catalog).unwrap();
    let atlas = catalog.atlas("ui").unwrap();
    assert_eq!(atlas.pages.len(), 2);
    #[cfg(feature = "native-runtime")]
    let native = pipit_addressables::NativeAddressables::open(&report.catalog).unwrap();
    for (address, size) in [("large", 256), ("small", 64)] {
        let sprite = atlas.sprites[address];
        let page = &atlas.pages[sprite.page];
        assert_eq!(page.size, UVec2::splat(size), "小页不按上限分配纹理");
        let decoded = image::load_from_memory(&catalog.read(&page.path).unwrap()).unwrap();
        assert_eq!(decoded.dimensions(), (size, size));
        #[cfg(feature = "native-runtime")]
        {
            let loaded = native.image(address).unwrap();

            let expected = sprite.rect;
            assert_eq!(loaded.rect, expected);
            assert_eq!(loaded.page.as_raw(), decoded.to_rgba8().as_raw());
        }
        assert_eq!(
            decoded.get_pixel(size - 1, size - 1),
            decoded.get_pixel(sprite.rect.max.x - 1, sprite.rect.max.y - 1),
            "收缩后仍保留边缘扩展"
        );
    }
}
