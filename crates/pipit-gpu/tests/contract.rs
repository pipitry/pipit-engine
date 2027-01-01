use pipit_gpu::{backend::Table, *};

#[test]
fn stale_session_cannot_validate_even_its_own_saved_identity() {
    struct Cached(DeviceId);
    impl DeviceIdentity for Cached {
        fn identity(&self) -> DeviceId {
            self.0.clone()
        }
    }
    let owner = DeviceToken::default();
    let id = owner.identity();
    let other = DeviceToken::default();
    let cached = Cached(id.clone());
    let dynamic: &dyn DeviceIdentity = &owner;
    assert_eq!(id.check(dynamic), Ok(()));
    assert!(id.check(&other).is_err());
    drop(owner);
    assert!(id.check(&cached).is_err());
}

#[test]
fn generations_are_shared_across_tables_and_types() -> Result<(), Error> {
    let mut textures = Table::default();
    let mut samplers = Table::default();
    let first = textures.insert_texture(1u8)?;
    let other = samplers.insert_sampler(2u16)?;
    assert_ne!(first.key(), other.key());
    assert!(textures.get(other.key()).is_err());
    textures.release(first.key())?;
    let next = textures.insert_texture(3)?;
    assert!(next.key() > first.key());
    assert!(textures.get(first.key()).is_err());
    Ok(())
}

#[test]
fn frames_support_dynamic_recorders() {
    fn record(frame: &mut dyn GpuFrame, targets: RenderTargets) -> Result<(), Error> {
        frame.attachment_pass(targets)
    }
    let _ = record;
}
