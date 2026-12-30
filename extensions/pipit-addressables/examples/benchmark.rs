//! 对目录中的原字节比较无损包压缩；计时包含分配和 CRC32，不包含资源格式解码。
//! 使用 --release；OS 热缓存读取不代表冷盘或游戏启动速度。

use pipit_addressables::{
    catalog::AssetCatalog,
    pack::{AssetPack, Compression},
};
use std::{
    env, fs,
    hint::black_box,
    io,
    time::{Duration, Instant},
};

struct Sample {
    path: String,
    raw: Vec<u8>,
    checksum: u32,
}

struct Encoded {
    bytes: Vec<u8>,
    compression: Compression,
}

fn decode(encoded: &Encoded, length: usize) -> io::Result<Vec<u8>> {
    match encoded.compression {
        Compression::Stored => Ok(encoded.bytes.clone()),
        Compression::Lz4 => {
            lz4_flex::block::decompress(&encoded.bytes, length).map_err(io::Error::other)
        }
        Compression::Zstd => zstd::bulk::decompress(&encoded.bytes, length),
    }
}

fn measure(mut action: impl FnMut(), bytes: usize) -> (f64, f64) {
    action();
    let start = Instant::now();
    let mut rounds = 0_u64;
    while start.elapsed() < Duration::from_millis(350) {
        action();
        rounds += 1;
    }
    let elapsed = start.elapsed().as_secs_f64();
    (
        elapsed * 1_000_000.0 / rounds as f64,
        bytes as f64 * rounds as f64 / elapsed / (1024.0 * 1024.0),
    )
}

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() != 1 {
        return Err(io::Error::other("用法: benchmark <catalog.xml>"));
    }
    let catalog = AssetCatalog::open(&args[0])?;
    let mut samples = Vec::new();
    let mut package_bytes = fs::metadata(&args[0])?.len();
    for group in catalog.group_names() {
        let path = catalog.group_pack_path(group)?;
        package_bytes += fs::metadata(path)?.len();
        let pack = AssetPack::open(path)?;
        for (path, entry) in pack.entries() {
            let raw = catalog.read(path)?;
            println!(
                "{group}/{path}: {:?}, {} -> {} bytes",
                entry.compression, entry.original_size, entry.stored_size
            );
            samples.push(Sample {
                path: path.clone(),
                checksum: crc32fast::hash(&raw),
                raw,
            });
        }
    }
    let original: usize = samples.iter().map(|s| s.raw.len()).sum();
    println!("raw {original} bytes; published paks + catalog {package_bytes} bytes");
    for (codec, level) in [
        (Compression::Stored, 0),
        (Compression::Lz4, 0),
        (Compression::Zstd, 3),
        (Compression::Zstd, 9),
        (Compression::Zstd, 19),
    ] {
        let start = Instant::now();
        let mut encoded = Vec::new();
        for sample in &samples {
            let compressed = match codec {
                Compression::Stored => Vec::new(),
                Compression::Lz4 => lz4_flex::block::compress(&sample.raw),
                Compression::Zstd => zstd::bulk::compress(&sample.raw, level)?,
            };
            encoded.push(
                if codec != Compression::Stored && compressed.len() < sample.raw.len() {
                    Encoded {
                        bytes: compressed,
                        compression: codec,
                    }
                } else {
                    Encoded {
                        bytes: sample.raw.clone(),
                        compression: Compression::Stored,
                    }
                },
            );
        }
        let build_ms = start.elapsed().as_secs_f64() * 1000.0;
        for (sample, encoded) in samples.iter().zip(&encoded) {
            assert_eq!(
                decode(encoded, sample.raw.len())?,
                sample.raw,
                "{}",
                sample.path
            );
        }
        let timing = measure(
            || {
                for (sample, encoded) in samples.iter().zip(&encoded) {
                    let decoded = decode(black_box(encoded), sample.raw.len()).unwrap();
                    assert_eq!(decoded.len(), sample.raw.len());
                    assert_eq!(crc32fast::hash(&decoded), sample.checksum);
                    black_box(decoded);
                }
            },
            original,
        );
        println!(
            "{codec:?} level {level}: payload {} bytes; encode {build_ms:.2} ms; decode + CRC32 {:.2} us / {:.1} MiB/s",
            encoded.iter().map(|data| data.bytes.len()).sum::<usize>(),
            timing.0,
            timing.1
        );
    }
    let timing = measure(
        || {
            for sample in &samples {
                black_box(catalog.read(&sample.path).unwrap());
            }
        },
        original,
    );
    println!(
        "catalog read + decode + CRC32 (warm OS cache): {:.2} us / {:.1} MiB/s",
        timing.0, timing.1
    );
    Ok(())
}
