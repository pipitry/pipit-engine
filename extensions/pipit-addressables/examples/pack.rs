//! 离线打包：pack assets addressables.xml asset-packs --platform macos

use pipit_addressables::{
    build::{BuildOptions, build_catalog_with_options},
    config::BuildConfig,
};
use std::{env, io};

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if !(args.len() == 5 || (args.len() == 6 && args[5] == "--rebuild")) || args[3] != "--platform"
    {
        return Err(io::Error::other(
            "用法: pack <资源目录> <配置.xml> <输出目录> --platform <windows|macos|linux|android|ios|web> [--rebuild]",
        ));
    }
    let platform = args[4]
        .to_str()
        .ok_or_else(|| io::Error::other("平台名称必须为 UTF-8"))?
        .parse()?;
    let config = BuildConfig::read(&args[1])?;
    let report = build_catalog_with_options(
        &args[0],
        &config,
        &args[2],
        platform,
        BuildOptions {
            rebuild: args.len() == 6,
        },
    )?;
    let mut original = 0;
    let mut packed = report.catalog_bytes;
    for group in &report.groups {
        original += group.stats.source_bytes;
        packed += group.stats.pack_bytes;
        println!(
            "{} [{}]: {} files ({} compressed, {} images reencoded), {} -> {} -> {} bytes\n  {}",
            group.name,
            if group.reused { "reused" } else { "built" },
            group.stats.files,
            group.stats.compressed_files,
            group.stats.reencoded_images,
            group.stats.source_bytes,
            group.stats.original_bytes,
            group.stats.pack_bytes,
            group.pak.display()
        );
    }
    println!(
        "{platform:?}: {} groups, {} -> {} bytes including catalog, saved {:.2}%\n  {}",
        report.groups.len(),
        original,
        packed,
        if original == 0 {
            0.0
        } else {
            100.0 * (1.0 - packed as f64 / original as f64)
        },
        report.catalog.display()
    );
    Ok(())
}
