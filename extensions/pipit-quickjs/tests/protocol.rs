#![forbid(unsafe_code)]
use pipit_quickjs::{Bundle, FORMAT, JsError, SandboxLimits};

#[test]
fn rejects_untrusted_lengths_and_invalid_versions_without_vm() {
    assert_eq!(FORMAT, b"PJS1");
    assert!(SandboxLimits::default().interrupt_polls > 0);
    let mut data = Vec::from(*FORMAT);
    data.extend_from_slice(&u32::MAX.to_le_bytes());
    data.extend_from_slice(&[0; 32]);
    for n in 0..=data.len() {
        assert!(matches!(
            Bundle::from_bytes_with(&data[..n], |_| [0; 32]),
            Err(JsError::InvalidBundle(_))
        ));
    }
    data[3] = b'2';
    assert!(Bundle::from_bytes_with(&data, |_| [0; 32]).is_err());
}
