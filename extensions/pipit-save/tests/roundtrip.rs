//! Integration tests link pipit-save without cfg(test). Run with --release to cover the shipped path.
use pipit_save::{Change, Result, SaveDocument, SaveError, SaveStore};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Sample(f32);
impl SaveDocument for Sample {
    const KEY: &'static str = "sample";
    const VERSION: u32 = 1;
}

#[derive(Serialize, Deserialize)]
struct Nullable {
    entries: Vec<Option<f64>>,
}
impl SaveDocument for Nullable {
    const KEY: &'static str = "nullable";
    const VERSION: u32 = 1;
}

#[derive(Serialize, Deserialize)]
struct MissingField {
    #[serde(skip_serializing)]
    required: u32,
}
impl SaveDocument for MissingField {
    const KEY: &'static str = "missing";
    const VERSION: u32 = 1;
    fn validate(&self) -> Result<()> {
        self.required
            .checked_sub(1)
            .map(|_| ())
            .ok_or_else(|| SaveError::Invalid("zero".into()))
    }
}

#[derive(Serialize, Deserialize)]
struct Checked {
    #[serde(skip_serializing, default)]
    valid: bool,
}
impl SaveDocument for Checked {
    const KEY: &'static str = "checked";
    const VERSION: u32 = 1;
    fn validate(&self) -> Result<()> {
        self.valid
            .then_some(())
            .ok_or_else(|| SaveError::Invalid("invalid flag".into()))
    }
}

fn write(store: &SaveStore, value: &impl SaveDocument) -> Result<u64> {
    store.commit(store.revision()?, vec![Change::put("slot", value)?])
}

#[test]
fn rejects_nonfinite_numbers_before_sqlite_even_in_nullable_fields() {
    let store = SaveStore::in_memory().unwrap();
    let reader = store.clone();
    write(&store, &Sample(12.5)).unwrap();
    write(
        &store,
        &Nullable {
            entries: vec![None, Some(0.5)],
        },
    )
    .unwrap();
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(matches!(
            write(&store, &Sample(value)),
            Err(SaveError::Codec(_))
        ));
        assert!(matches!(
            write(
                &store,
                &Nullable {
                    entries: vec![Some(value.into())]
                }
            ),
            Err(SaveError::Codec(_))
        ));
    }
    assert_eq!(reader.revision().unwrap(), 2);
    let sample = reader.load::<Sample>("slot").unwrap().unwrap();
    assert!(!sample.recovered);
    assert_eq!(sample.value.0, 12.5);
    assert_eq!(
        reader
            .load::<Nullable>("slot")
            .unwrap()
            .unwrap()
            .value
            .entries,
        [None, Some(0.5)]
    );
}

#[test]
fn validates_the_decoded_document_before_commit() {
    let store = SaveStore::in_memory().unwrap();
    assert!(matches!(
        write(&store, &MissingField { required: 0 }),
        Err(SaveError::Invalid(_))
    ));
    assert!(matches!(
        write(&store, &MissingField { required: 1 }),
        Err(SaveError::Codec(_))
    ));
    assert!(matches!(
        write(&store, &Checked { valid: true }),
        Err(SaveError::Invalid(_))
    ));
    assert_eq!(store.revision().unwrap(), 0);
    assert!(store.load::<Checked>("slot").unwrap().is_none());
}
