//! Real SDL file I/O, without starting any subsystem. Keep the descriptor
//! measurement in its own test executable, isolated from other tests' files.
#![cfg(all(
    feature = "window",
    any(target_os = "macos", target_os = "linux", windows)
))]

use pipit_sdl::platform::{IoReader, open_asset, open_read};
use std::{
    fs::{self, File},
    io::{self, ErrorKind, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    thread,
};

// Must not emit an entry point or even reference the callback on desktop.
pipit_sdl::android_main!(android_only_callback);

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[test]
fn independent_binary_streams() -> io::Result<()> {
    fn assert_reader<T: Read + Seek + Send>() {}
    assert_reader::<IoReader>();
    let path = std::env::temp_dir().join(format!("pipit-流-{}.bin", std::process::id()));
    drop(File::create_new(&path)?);
    let fixture = Fixture(path);
    let path = &fixture.0;
    assert_eq!(
        open_asset(path).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    let mut empty = open_read(path)?;
    assert!(empty.is_empty());
    assert_eq!(empty.read(&mut [0])?, 0);
    drop(empty);

    let data: Vec<u8> = (0..65537u32).map(|v| (v ^ (v >> 8)) as u8).collect();
    fs::write(path, &data)?;
    boundaries(path, &data)?;
    move_to_worker(path, &data)?;
    concurrent(path, &data)?;
    #[cfg(unix)]
    sparse_file(path)?;
    repeated_open(path)?;
    fs::remove_file(path)?;
    assert_eq!(open_read(path).unwrap_err().kind(), ErrorKind::NotFound);
    Ok(())
}

fn boundaries(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut reader = open_read(path)?;
    let len = data.len() as u64;
    assert_eq!(reader.len(), len);
    assert!(!reader.is_empty());
    assert_eq!(reader.seek(SeekFrom::End(0))?, len);
    assert_eq!(reader.seek(SeekFrom::End(-3))?, len - 3);
    let mut buf = [0; 8];
    assert_eq!(reader.read(&mut buf)?, 3);
    assert_eq!(&buf[..3], &data[data.len() - 3..]);
    assert_eq!(reader.read(&mut buf)?, 0);
    assert_eq!(
        reader.read_exact(&mut buf).unwrap_err().kind(),
        ErrorKind::UnexpectedEof
    );
    assert_eq!(reader.seek(SeekFrom::End(9))?, len + 9);
    assert_eq!(reader.read(&mut buf)?, 0);
    assert_eq!(reader.seek(SeekFrom::Current(-17))?, len - 8);
    reader.read_exact(&mut buf)?;
    assert_eq!(buf, &data[data.len() - 8..]);

    reader.rewind()?;
    reader.read_exact(&mut buf)?;
    assert_eq!(buf, &data[..8]);
    for bad in [
        SeekFrom::Start(u64::MAX),
        SeekFrom::Start(1 << 63),
        SeekFrom::Current(-9),
        SeekFrom::Current(i64::MIN),
        SeekFrom::Current(i64::MAX),
        SeekFrom::End(-(len as i64) - 1),
        SeekFrom::End(i64::MIN),
        SeekFrom::End(i64::MAX),
    ] {
        assert_eq!(
            reader.seek(bad).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(reader.stream_position()?, 8);
    }
    assert_eq!(reader.len(), len);
    assert_eq!(reader.read(&mut [])?, 0);
    reader.read_exact(&mut buf)?;
    assert_eq!(buf, &data[8..16]);
    assert_eq!(
        reader.seek(SeekFrom::Start(i64::MAX as u64))?,
        i64::MAX as u64
    );
    assert_eq!(reader.read(&mut buf)?, 0);
    reader.rewind()?;
    let mut all = Vec::new();
    reader.read_to_end(&mut all)?;
    assert_eq!(all, data);
    Ok(())
}

fn move_to_worker(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut reader = open_read(path)?;
    let worker = thread::spawn(move || -> io::Result<_> {
        reader.seek(SeekFrom::Start(17))?;
        let mut buf = [0; 8];
        reader.read_exact(&mut buf)?;
        drop(reader);
        Ok(buf)
    });
    assert_eq!(worker.join().unwrap()?, &data[17..25]);
    Ok(())
}

fn concurrent(path: &Path, data: &[u8]) -> io::Result<()> {
    thread::scope(|scope| {
        let mut workers = Vec::new();
        for seed in 1..=8u64 {
            workers.push(scope.spawn(move || -> io::Result<()> {
                let mut reader = open_read(path)?;
                let mut state = seed;
                let mut buf = [0; 257];
                for step in 0..512 {
                    state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                    let target = state as usize % (data.len() - buf.len());
                    let from = match step % 3 {
                        0 => SeekFrom::Start(target as u64),
                        1 => SeekFrom::End(target as i64 - data.len() as i64),
                        _ => SeekFrom::Current(target as i64 - reader.stream_position()? as i64),
                    };
                    assert_eq!(reader.seek(from)?, target as u64);
                    reader.read_exact(&mut buf)?;
                    assert_eq!(buf, &data[target..target + buf.len()]);
                }
                Ok(())
            }));
        }
        for worker in workers {
            worker.join().unwrap()?;
        }
        Ok(())
    })
}

#[cfg(unix)]
fn sparse_file(path: &Path) -> io::Result<()> {
    use std::io::Write;

    let offset = (1u64 << 33) + 17;
    let mut file = File::create(path)?;
    file.seek(SeekFrom::Start(offset))?;
    file.write_all(b"\0\xff\r\n")?;
    drop(file);
    let mut reader = open_read(path)?;
    assert_eq!(reader.len(), offset + 4);
    assert_eq!(reader.seek(SeekFrom::Start(offset))?, offset);
    assert_eq!(reader.seek(SeekFrom::Current(-(offset as i64)))?, 0);
    assert_eq!(reader.seek(SeekFrom::Current(offset as i64))?, offset);
    let mut bytes = [0; 4];
    reader.read_exact(&mut bytes)?;
    assert_eq!(&bytes, b"\0\xff\r\n");
    assert_eq!(reader.seek(SeekFrom::End(-4))?, offset);
    assert_eq!(reader.seek(SeekFrom::End(-(offset as i64) - 4))?, 0);
    Ok(())
}

fn repeated_open(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    let count = || fs::read_dir("/dev/fd").map(Iterator::count);
    #[cfg(unix)]
    let before = count()?;
    for _ in 0..1024 {
        let mut reader = open_read(path)?;
        reader.read_exact(&mut [0; 1])?;
    }
    #[cfg(unix)]
    assert_eq!(count()?, before);
    Ok(())
}
