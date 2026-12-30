use super::{HEADER, MAX_ASSET_SIZE};
use serde_json::json;

// Opaque black 1x1 PNG and its single UASTC block from the pack example.
pub(super) const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4, 0,
    0, 0, 181, 28, 12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15, 0, 1, 5, 1, 1,
    39, 24, 227, 102, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];
pub(super) const BASIS: &[u8; 116] = &[
    115, 66, 19, 0, 77, 0, 1, 69, 39, 0, 0, 0, 208, 107, 1, 0, 0, 1, 0, 0, 1, 16, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 77, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 0, 1, 0, 100,
    0, 0, 0, 16, 0, 0, 0, 203, 56, 23, 0, 0, 224, 31, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];
pub(super) const SECOND: u64 = HEADER + PNG.len() as u64;
pub(super) const INDEX: u64 = SECOND + BASIS.len() as u64;

pub(super) fn stored_pack(padding: u64, sidecars: &[&str]) -> Vec<u8> {
    let mut files = json!({});
    for i in 0..padding {
        files[format!("padding{i}")] = json!({
            "offset": HEADER + i * MAX_ASSET_SIZE, "stored_size": MAX_ASSET_SIZE,
            "original_size": MAX_ASSET_SIZE, "compression": "stored", "checksum": 0
        });
    }
    let gap = padding * MAX_ASSET_SIZE;
    let mut payload = Vec::new();
    for (name, bytes) in [("page/pixel.png", PNG), ("page/pixel.basis", BASIS)]
        .into_iter()
        .chain(sidecars.iter().map(|&path| (path, b"metadata".as_slice())))
    {
        files[name] = json!({
            "offset": gap + HEADER + payload.len() as u64, "stored_size": bytes.len(), "original_size": bytes.len(),
            "compression": "stored", "checksum": crc32fast::hash(bytes)
        });
        payload.extend_from_slice(bytes);
    }
    let index = serde_json::to_vec(&json!({
        "addresses": {"pixel": "page/pixel.png", "texture": "page/pixel.basis"}, "files": files
    }))
    .unwrap();
    let mut bytes = b"PIPPAK01".to_vec();
    bytes.extend((gap + HEADER + payload.len() as u64).to_le_bytes());
    bytes.extend((index.len() as u64).to_le_bytes());
    bytes.extend(crc32fast::hash(&index).to_le_bytes());
    bytes.extend(payload);
    bytes.extend(index);
    bytes
}
