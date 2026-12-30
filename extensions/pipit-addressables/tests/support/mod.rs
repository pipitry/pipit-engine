//! 两侧测试共用的隔离目录，不依赖构建器或 Bevy。

pub mod golden;

use std::{
    fs, io,
    ops::Deref,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir();
        loop {
            let candidate = root.join(format!(
                "pipit-addressables-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            if let Err(error) = fs::create_dir(&candidate) {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    continue;
                }
                panic!("cannot create {}: {error}", candidate.display());
            }
            return Self(candidate);
        }
    }
}

impl Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub struct Fixture(pub TempDir);
impl Fixture {
    pub fn new() -> Self {
        let root = TempDir::new();
        fs::create_dir_all(root.join("assets/角色")).unwrap();
        Self(root)
    }

    pub fn write(&self, path: &str, bytes: &[u8]) {
        let path = self.0.join("assets").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}
