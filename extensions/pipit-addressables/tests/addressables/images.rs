use super::*;

#[test]
fn jpeg_output_uses_jpg_paths_for_catalog_pack_and_aliases_even_when_larger() {
    let fixture = Fixture::new();
    let mut source = Vec::new();
    image::DynamicImage::new_rgb8(16, 8)
        .write_to(&mut io::Cursor::new(&mut source), image::ImageFormat::Png)
        .unwrap();
    fixture.write("maps/scene.png", &source);
    fixture.write("maps/scene.png.meta", b"source metadata");
    fixture.write("data.blob", b"not an image");
    let report = fixture.build(&xml(r#"
      <group name="map" compression="lz4">
        <image format="jpeg"/>
        <asset address="maps/scene" path="maps/scene.png"/>
        <asset address="maps/alias" path="maps/scene.png"/>
        <asset path="data.blob"/>
      </group>"#));
    let catalog = AssetCatalog::open(&report.catalog).unwrap();
    let pack = AssetPack::open(&report.groups[0].pak).unwrap();
    for address in ["maps/scene", "maps/alias"] {
        assert_eq!(catalog.addresses()[address], "maps/scene.jpg");
        assert_eq!(pack.addresses()[address], catalog.addresses()[address]);
    }
    assert!(!catalog.files().contains_key("maps/scene.png"));
    let packed = catalog.read("maps/scene.jpg").unwrap();
    assert_eq!(
        image::guess_format(&packed).unwrap(),
        image::ImageFormat::Jpeg
    );
    assert_eq!(
        image::load_from_memory(&packed).unwrap().dimensions(),
        (16, 8)
    );
    assert!(
        packed.len() > source.len(),
        "明确的格式转换不能因体积回退为 PNG"
    );
    assert_eq!(catalog.read("data.blob").unwrap(), b"not an image");
    #[cfg(feature = "native-runtime")]
    {
        let assets = pipit_addressables::NativeAddressables::open(&report.catalog).unwrap();
        let image = assets.image("maps/alias").unwrap();
        assert_eq!(image.page.dimensions(), (16, 8));
        assert_eq!(&*assets.read_file("data.blob").unwrap(), b"not an image");
    }
    assert_eq!(
        catalog.read("maps/scene.png.meta").unwrap(),
        b"source metadata"
    );
    assert_eq!(
        fs::read(fixture.0.join("assets/maps/scene.png")).unwrap(),
        source
    );
}

#[test]
fn jpeg_respects_platform_size_and_invalidates_cache_when_quality_changes() {
    let fixture = Fixture::new();
    fixture.write("scene.png", &png(128, 64, true));
    let config = xml(r#"
      <image max-size="256"/>
      <group name="map" compression="stored">
        <image format="jpeg" jpeg-quality="95"/>
        <image platform="android" max-size="32"/>
        <asset address="map" path="scene.png"/>
      </group>"#);
    for (platform, dimensions) in [(Platform::Macos, (128, 64)), (Platform::Android, (32, 16))] {
        let report = fixture.build_for(&config, platform);
        let catalog = AssetCatalog::open(&report.catalog).unwrap();
        let bytes = catalog.read(&catalog.addresses()["map"]).unwrap();
        assert_eq!(
            image::load_from_memory(&bytes).unwrap().dimensions(),
            dimensions
        );
        assert!(fixture.build_for(&config, platform).groups[0].reused);
        let mut lower_quality = config.clone();
        lower_quality.groups[0].images[0].jpeg_quality = Some(35);
        let changed = fixture.build_for(&lower_quality, platform);
        assert!(!changed.groups[0].reused, "JPEG 质量改变必须使缓存失效");
        let changed_catalog = AssetCatalog::open(&changed.catalog).unwrap();
        assert_ne!(bytes, changed_catalog.read("scene.jpg").unwrap());
        let rebuilt = build_catalog_with_options(
            fixture.0.join("assets"),
            &lower_quality,
            fixture.0.join("packs"),
            platform,
            BuildOptions { rebuild: true },
        )
        .unwrap();
        assert_eq!(
            changed.groups[0].pak, rebuilt.groups[0].pak,
            "增量与全量结果一致"
        );
    }
}

#[test]
fn native_targets_are_deterministic_and_preserve_straight_color() {
    use pipit_addressables::native_block::{Format, Header, SupportedFormats, cpu};
    let fixture = Fixture::new();
    let mut raw = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(7, 5, image::Rgba([211, 64, 123, 86]))
        .write_to(&mut raw, image::ImageFormat::Png)
        .unwrap();
    fixture.write("nonaligned.png", raw.get_ref());
    let cfg = xml(
        r#"<group name="pixels" compression="zstd"><image format="native"/><asset address="tile" path="nonaligned.png"/></group>"#,
    );
    let mut seen = std::collections::HashMap::new();
    for (p, format) in [
        (Platform::Macos, Format::Bc7Srgb),
        (Platform::Linux, Format::Bc7Srgb),
        (Platform::Windows, Format::Bc7Srgb),
        (Platform::Android, Format::Astc4x4Srgb),
        (Platform::Ios, Format::Astc4x4Srgb),
        (Platform::Web, Format::Rgba8Srgb),
    ] {
        let catalog = AssetCatalog::open(fixture.build_for(&cfg, p).catalog).unwrap();
        let bytes = catalog.read(catalog.resolve("tile").unwrap()).unwrap();
        let h = Header::parse(&bytes).unwrap();
        assert_eq!((h.width, h.height, h.format), (7, 5, format));
        if let Some(old) = seen.insert(format, bytes.clone()) {
            assert_eq!(old, bytes);
        }
        if p != Platform::Web {
            assert!(SupportedFormats::default().check(format, true).is_err());
        }
        if p == Platform::Macos || p == Platform::Web {
            let (_, _, pixels) = cpu::rgba(bytes).unwrap();
            for pixel in pixels.chunks_exact(4) {
                assert!(
                    pixel
                        .iter()
                        .zip([211, 64, 123, 86])
                        .all(|(a, b)| a.abs_diff(b) <= 2),
                    "{pixel:?}"
                );
            }
        }
    }
}

#[test]
fn explicit_linear_pages_never_negotiate_an_srgb_sampler() {
    use pipit_addressables::native_block::{Format, Header, SupportedFormats};
    let f = Fixture::new();
    f.write("page.png", &png(13, 11, true));
    let srgb = SupportedFormats {
        bc7_srgb: true,
        astc4x4_srgb: true,
        ..Default::default()
    };
    for (target, expected) in [
        ("bc7", Format::Bc7Unorm),
        ("astc4x4", Format::Astc4x4Unorm),
        ("rgba8", Format::Rgba8Unorm),
    ] {
        let config = xml(&format!(
            r#"<group name="test" compression="lz4"><image format="{target}" srgb="false"/><asset address="page" path="page.png"/></group>"#
        ));
        let c = AssetCatalog::open(f.build(&config).catalog).unwrap();
        let h = Header::parse(&c.read("page.ptex").unwrap()).unwrap();
        assert_eq!(h.format, expected);
        assert_eq!(srgb.check(h.format, true).is_ok(), target == "rgba8");
    }
}

#[test]
fn basis_keeps_address_and_logical_size_and_rejects_atlas_groups() {
    let fixture = Fixture::new();
    // 非 4 的倍数：块压缩不得改动逻辑尺寸，否则图集 UV 会错位。
    fixture.write("unit.png", &png(130, 66, true));
    let config = xml(r#"
      <group name="unit" compression="stored">
        <image format="basis"/>
        <asset address="unit" path="unit.png"/>
      </group>"#);
    let report = fixture.build(&config);
    let catalog = AssetCatalog::open(&report.catalog).unwrap();
    assert_eq!(catalog.addresses()["unit"], "unit.basis");
    let bytes = catalog.read("unit.basis").unwrap();
    let mut transcoder = basis_universal::Transcoder::new();
    transcoder.prepare_transcoding(&bytes).unwrap();
    let info = transcoder.image_info(&bytes, 0).unwrap();
    assert_eq!((info.m_orig_width, info.m_orig_height), (130, 66));

    let atlas = xml(r#"
      <group name="ui" compression="stored">
        <image format="basis"/>
        <asset address="unit" path="unit.png"/><atlas/>
      </group>"#);
    let error = build_catalog(
        fixture.0.join("assets"),
        &atlas,
        fixture.0.join("packs"),
        Platform::Macos,
    )
    .unwrap_err();
    assert!(error.to_string().contains("basis"), "{error}");
}

#[test]
fn jpeg_rejects_transparency_before_resizing_without_replacing_published_catalog() {
    let fixture = Fixture::new();
    let config = xml(r#"<group name="map" compression="stored">
      <asset address="map" path="scene.png"/>
    </group>"#);
    fixture.write("scene.png", &png(4, 2, true));
    let report = fixture.build(&config);
    let published = fs::read(&report.catalog).unwrap();
    let mut jpeg = config.clone();
    jpeg.groups[0].images.push(ImageRule {
        format: Some(ImageEncoding::Jpeg),
        max_size: Some(1),
        ..Default::default()
    });
    for decoded in [
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([0, 80, 0, 254]),
        )),
        image::DynamicImage::ImageRgba16(image::ImageBuffer::from_pixel(
            2,
            2,
            image::Rgba([0, 8000, 0, 65534]),
        )),
    ] {
        let mut bytes = Vec::new();
        decoded
            .write_to(&mut io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        fixture.write("scene.png", &bytes);
        let error = build_catalog(
            fixture.0.join("assets"),
            &jpeg,
            fixture.0.join("packs"),
            Platform::Macos,
        )
        .unwrap_err();
        assert!(error.to_string().contains("scene.png"));
        assert!(error.to_string().contains("透明"));
        assert_eq!(fs::read(&report.catalog).unwrap(), published);
    }
}

#[test]
fn jpeg_rejects_conflicting_output_paths_and_atlas_groups() {
    let fixture = Fixture::new();
    fixture.write("scene.png", &png(8, 8, true));
    fixture.write("scene.jpg", b"existing file");
    for extra in ["<asset path=\"scene.jpg\"/>", "<atlas/>"] {
        let config = xml(&format!(
            r#"<group name="map" compression="stored">
          <image format="jpeg"/>
          <asset address="map" path="scene.png"/>{extra}
        </group>"#
        ));
        assert!(
            build_catalog(
                fixture.0.join("assets"),
                &config,
                fixture.0.join("packs"),
                Platform::Macos
            )
            .is_err()
        );
        assert!(!fixture.0.join("packs/catalog.xml").exists());
    }
}

#[test]
fn jpeg_cross_group_file_and_directory_conflict_preserves_previous_release() {
    let fixture = Fixture::new();
    fixture.write("scene.png", &png(8, 8, true));
    fixture.write("scene.jpg/detail.bin", b"detail");
    let config = xml(r#"
      <group name="map" compression="stored"><asset address="map" path="scene.png"/></group>
      <group name="detail" compression="stored"><asset path="scene.jpg/detail.bin"/></group>"#);
    let report = fixture.build(&config);
    let published = fs::read(&report.catalog).unwrap();
    let packs = report
        .groups
        .iter()
        .map(|group| fs::read(&group.pak).unwrap())
        .collect::<Vec<_>>();

    let mut jpeg = config.clone();
    jpeg.groups[0].images.push(ImageRule {
        format: Some(ImageEncoding::Jpeg),
        ..Default::default()
    });
    let error = build_catalog(
        fixture.0.join("assets"),
        &jpeg,
        fixture.0.join("packs"),
        Platform::Macos,
    )
    .unwrap_err();
    assert!(error.to_string().contains("文件与文件夹冲突"));
    assert_eq!(fs::read(&report.catalog).unwrap(), published);
    for (group, bytes) in report.groups.iter().zip(packs) {
        assert_eq!(fs::read(&group.pak).unwrap(), bytes);
    }
    assert_eq!(
        fs::read_dir(fixture.0.join("packs")).unwrap().count(),
        report.groups.len() + 1
    );
    let rebuilt = fixture.build(&config);
    assert_eq!(
        AssetCatalog::open(&rebuilt.catalog)
            .unwrap()
            .read("scene.jpg/detail.bin")
            .unwrap(),
        b"detail"
    );
}

#[test]
fn png_reencoding_follows_target_platform_and_leaves_other_files_untouched() {
    let fixture = Fixture::new();
    let source = png(256, 128, true);
    fixture.write("ui/icon.png", &source);
    fixture.write("ui/icon.png.meta", b"metadata");
    fixture.write("data.blob", b"not an image");
    let config = xml(r#"
      <image color="auto" effort="best"/>
      <image platform="android" max-size="64" filter="triangle"/>
      <group name="ui" compression="lz4">
        <asset address="ui/icon" path="ui/icon.png"/>
        <asset path="data.blob"/>
      </group>"#);

    let desktop = fixture.build_for(&config, Platform::Macos);
    assert_eq!(desktop.groups[0].stats.reencoded_images, 1);
    assert!(desktop.groups[0].stats.original_bytes < desktop.groups[0].stats.source_bytes);
    let catalog = AssetCatalog::open(&desktop.catalog).unwrap();
    let packed = catalog.read("ui/icon.png").unwrap();
    let decoded = image::load_from_memory(&packed).unwrap();
    assert_eq!(decoded.dimensions(), (256, 128), "桌面没有配置 max-size");
    assert_eq!(
        decoded.color(),
        image::ColorType::Rgb8,
        "不透明图应丢弃 alpha 通道"
    );
    assert_eq!(
        decoded.to_rgba8(),
        image::load_from_memory(&source).unwrap().to_rgba8(),
        "通道裁剪不改变像素"
    );
    assert!(packed.len() < source.len());
    assert_eq!(catalog.read("data.blob").unwrap(), b"not an image");
    assert_eq!(catalog.read("ui/icon.png.meta").unwrap(), b"metadata");

    let android = fixture.build_for(&config, Platform::Android);
    let packed = AssetCatalog::open(&android.catalog)
        .unwrap()
        .read("ui/icon.png")
        .unwrap();
    assert_eq!(
        image::load_from_memory(&packed).unwrap().dimensions(),
        (64, 32),
        "长边缩到 max-size 并保持宽高比"
    );
    assert!(packed.len() < desktop.groups[0].stats.original_bytes as usize);

    let mut resized = config.clone();
    resized.groups[0].images.push(ImageRule {
        max_size: Some(32),
        ..Default::default()
    });
    let report = fixture.build_for(&resized, Platform::Android);
    assert!(!report.groups[0].reused, "同平台生效的图片规则变动必须失效");
    let packed = AssetCatalog::open(&report.catalog)
        .unwrap()
        .read("ui/icon.png")
        .unwrap();
    assert_eq!(
        image::load_from_memory(&packed).unwrap().dimensions(),
        (32, 16)
    );
    assert!(fixture.build_for(&resized, Platform::Android).groups[0].reused);

    let untouched = fixture.build_for(
        &xml(r#"<group name="ui" compression="lz4"><asset path="ui/icon.png"/></group>"#),
        Platform::Macos,
    );
    assert_eq!(
        AssetCatalog::open(&untouched.catalog)
            .unwrap()
            .read("ui/icon.png")
            .unwrap(),
        source,
        "未配置图片处理时保持源文件原始字节"
    );
}

#[test]
fn png_max_size_is_enforced_even_when_reencoding_increases_bytes() {
    let fixture = Fixture::new();
    let mut source = Vec::new();
    image::DynamicImage::new_luma8(256, 256)
        .write_with_encoder(image::codecs::png::PngEncoder::new_with_quality(
            &mut source,
            image::codecs::png::CompressionType::Best,
            image::codecs::png::FilterType::Adaptive,
        ))
        .unwrap();
    fixture.write("icon.png", &source);
    let report = fixture.build(&xml(r#"
      <image max-size="255" effort="fast"/>
      <group name="ui" compression="stored"><asset path="icon.png"/></group>"#));
    let packed = AssetCatalog::open(&report.catalog)
        .unwrap()
        .read("icon.png")
        .unwrap();
    assert_eq!(
        image::load_from_memory(&packed).unwrap().dimensions(),
        (255, 255)
    );
    assert!(packed.len() > source.len(), "尺寸限制优先于 PNG 字节收益");
}

#[test]
fn resized_pngs_preserve_straight_alpha_colors_and_bit_depth() {
    let fixture = Fixture::new();
    for sixteen_bit in [false, true] {
        let source = if sixteen_bit {
            image::DynamicImage::ImageRgba16(
                image::ImageBuffer::from_raw(2, 1, vec![40000_u16, 0, 0, 65535, 0, 0, 65535, 0])
                    .unwrap(),
            )
        } else {
            image::DynamicImage::ImageRgba8(
                image::RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 0]).unwrap(),
            )
        };
        let mut bytes = Vec::new();
        source
            .write_to(&mut io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        fixture.write("icon.png", &bytes);
        for atlas in [false, true] {
            let atlas_config = if atlas { "<atlas/>" } else { "" };
            let report = fixture.build(&xml(&format!(
                r#"
              <image max-size="1" filter="triangle"/>
              <group name="ui" compression="stored">{atlas_config}
                <asset address="icon" path="icon.png"/>
              </group>"#
            )));
            let catalog = AssetCatalog::open(&report.catalog).unwrap();
            let decoded =
                image::load_from_memory(&catalog.read(&catalog.addresses()["icon"]).unwrap())
                    .unwrap();
            let (x, y) = if atlas {
                let rect = catalog.atlas("ui").unwrap().sprites["icon"].rect;
                assert_eq!(rect.size(), UVec2::ONE);
                (rect.min.x, rect.min.y)
            } else {
                assert_eq!(decoded.dimensions(), (1, 1));
                assert_eq!(decoded.color(), source.color(), "普通 PNG 保留位深");
                (0, 0)
            };
            let pixel = decoded.to_rgba16().get_pixel(x, y).0;
            let expected_red = if sixteen_bit { 40000 } else { 65535 };
            // 图集统一 RGBA8，量化误差最多一个 8 位步长。
            let tolerance = if atlas { 257 } else { 1 };
            assert!(pixel[0].abs_diff(expected_red) <= tolerance, "{pixel:?}");
            assert_eq!((pixel[1], pixel[2]), (0, 0), "透明像素不能污染可见颜色");
            assert!(
                pixel[3].abs_diff(32768) <= 257,
                "缩放后保持半透明: {pixel:?}"
            );
        }
    }
}

#[test]
fn resized_transparent_pixels_take_adjacent_visible_color() {
    let fixture = Fixture::new();
    // 左侧不透明红色，右侧透明黑色；缩小后紧邻可见区的全透明像素应带上红色。
    let source = image::RgbaImage::from_fn(16, 1, |x, _| {
        if x < 4 {
            image::Rgba([255, 0, 0, 255])
        } else {
            image::Rgba([0, 0, 0, 0])
        }
    });
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(source)
        .write_to(&mut io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    fixture.write("icon.png", &bytes);
    let report = fixture.build(&xml(r#"
      <image max-size="8" filter="triangle"/>
      <group name="ui" compression="stored">
        <asset address="icon" path="icon.png"/>
      </group>"#));
    let catalog = AssetCatalog::open(&report.catalog).unwrap();
    let decoded = image::load_from_memory(&catalog.read("icon.png").unwrap())
        .unwrap()
        .to_rgba8();
    let pixels: Vec<_> = decoded.pixels().map(|pixel| pixel.0).collect();
    let edge = pixels
        .iter()
        .position(|pixel| pixel[3] == 0)
        .expect("缩小后仍应保留全透明区域");
    assert!(edge > 0, "{pixels:?}");
    assert_eq!(
        &pixels[edge][..3],
        &[255, 0, 0],
        "双线性采样跨过边缘时不能混入黑色: {pixels:?}"
    );
    assert_eq!(
        pixels.last().unwrap(),
        &[0, 0, 0, 0],
        "远离可见区的透明像素不需要颜色: {pixels:?}"
    );
}
