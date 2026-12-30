//! 每个索引、文件或纹理页独立串行初始化；失败不占用缓存槽。
//! `load` 在非重入锁内执行。嵌套只允许按页 → 文件字节 → 组索引方向，
//! 读源及其游标必须遵守 [`crate::AssetReadSource`] 的禁止同步重入契约。

use std::{
    io,
    sync::{Arc, Mutex, PoisonError},
};

pub(crate) type Slot<T> = Mutex<Option<Arc<T>>>;

pub(crate) fn cached<T: ?Sized>(
    slot: &Slot<T>,
    load: impl FnOnce() -> io::Result<Arc<T>>,
) -> io::Result<Arc<T>> {
    let mut value = slot.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(handle) = value.as_ref() {
        return Ok(Arc::clone(handle));
    }
    let handle = load()?;
    *value = Some(Arc::clone(&handle));
    Ok(handle)
}
