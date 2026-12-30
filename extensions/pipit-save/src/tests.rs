use super::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct Progress {
    value: u32,
}
impl SaveDocument for Progress {
    const KEY: &'static str = "progress";
    const VERSION: u32 = 2;
    fn migrate(version: u32, mut value: Value) -> Result<Value> {
        if version == 1 {
            value["value"] = value["old_value"].take();
        }
        Ok(value)
    }
    fn validate(&self) -> Result<()> {
        if self.value > 100 {
            Err(SaveError::Invalid("进度越界".into()))
        } else {
            Ok(())
        }
    }
}

fn put(scope: &str, value: u32) -> Change {
    Change::put(scope, &Progress { value }).unwrap()
}
fn read(store: &SaveStore, scope: &str) -> u32 {
    store.load::<Progress>(scope).unwrap().unwrap().value.value
}

// A unique directory per case isolates the DB, WAL and shared-memory files while
// shrinking or running tests in parallel. Never open a player's own save path.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let pid = std::process::id();
        std::iter::repeat_with(|| {
            let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            std::env::temp_dir().join(format!("pipit-save-test-{pid}-{seq}"))
        })
        .find_map(|path| match std::fs::create_dir(&path) {
            Ok(()) => Some(Self(path)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => None,
            Err(error) => panic!("cannot create {}: {error}", path.display()),
        })
        .unwrap()
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct TestDb(TempDir);
impl TestDb {
    fn new() -> Self {
        Self(TempDir::new())
    }
    fn path(&self) -> std::path::PathBuf {
        self.0.join("state.sqlite3")
    }
}

#[test]
fn store_rejects_zero_application_id_without_creating_files() {
    let dir = TempDir::new();
    let path = dir.join("nested/state.sqlite3");
    assert!(matches!(
        SaveStore::open_with_application_id(&path, 0),
        Err(SaveError::Invalid(_))
    ));
    assert!(!path.parent().unwrap().exists());
    assert!(!path.exists());
}

#[test]
fn store_identity_is_persistent_and_mismatched_opens_never_relabel_it() {
    for id in [0x5049_5054, 0x1234_5678, 0x4445_4d4f] {
        let db = TestDb::new();
        let path = db.path();
        let store = if id == 0x5049_5054 {
            SaveStore::open(&path)
        } else {
            SaveStore::open_with_application_id(&path, id)
        }
        .unwrap();
        store.commit(0, vec![put("player", 17)]).unwrap();
        drop(store);
        let header = std::fs::read(&path).unwrap();
        assert_eq!(&header[68..72], &id.to_be_bytes());
        assert!(matches!(
            SaveStore::open_with_application_id(&path, id + 1),
            Err(SaveError::Invalid(_))
        ));
        if id != DEFAULT_APPLICATION_ID {
            assert!(matches!(SaveStore::open(&path), Err(SaveError::Invalid(_))));
        }
        let reopened = SaveStore::open_with_application_id(&path, id).unwrap();
        assert_eq!(read(&reopened, "player"), 17);
        assert_eq!(reopened.commit(1, vec![put("player", 18)]).unwrap(), 2);
    }
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config { cases: 48, rng_seed: proptest::test_runner::RngSeed::Fixed(0x5A7E), failure_persistence: None, ..Default::default() })]
    #[test]
    fn saved_values_round_trip_across_transactions_and_tombstones(ops in proptest::collection::vec((0u8..5, 0usize..3, 0u32..=100), 1..32)) {
        let scopes = ["run/a", "run/b", "settings"];
        let db = TestDb::new();
        let store = SaveStore::open(db.path()).unwrap();
        let mut values = [None; 3];
        let mut revision = 0;
        for (op, i, value) in ops {
            let change = match op {
                1 => Change::remove::<Progress>(scopes[i]).unwrap(),
                2 => Change::discard_prefix("run/").unwrap(),
                _ => put(scopes[i], value),
            };
            let expected = match op { 3 => revision + 1, 4 if revision > 0 => revision - 1, _ => revision };
            let submitted = store.commit(expected, vec![change]);
            if expected != revision {
                proptest::prop_assert!(matches!(submitted, Err(SaveError::Conflict { .. })), "stale writer must be rejected");
            } else {
                revision += 1;
                proptest::prop_assert_eq!(submitted.unwrap(), revision);
                match op { 1 => values[i] = None, 2 => values[..2].fill(None), _ => values[i] = Some(value) }
            }
            proptest::prop_assert_eq!(store.revision().unwrap(), revision);
            for (j, scope) in scopes.iter().enumerate() {
                proptest::prop_assert_eq!(store.load::<Progress>(scope).unwrap().map(|r| r.value.value), values[j]);
            }
        }
        drop(store);
        let reopened = SaveStore::open(db.path()).unwrap();
        proptest::prop_assert_eq!(reopened.revision().unwrap(), revision);
        for (j, scope) in scopes.iter().enumerate() {
            proptest::prop_assert_eq!(reopened.load::<Progress>(scope).unwrap().map(|r| r.value.value), values[j]);
        }
    }
}

#[test]
fn modes_are_independent_and_profile_shares_the_transaction() {
    let store = SaveStore::in_memory().unwrap();
    let revision = store
        .commit(
            0,
            vec![put("profile", 3), put("endless", 8), put("football", 2)],
        )
        .unwrap();
    store
        .commit(revision, vec![put("profile", 4), put("endless", 9)])
        .unwrap();
    assert_eq!(
        (
            read(&store, "profile"),
            read(&store, "endless"),
            read(&store, "football")
        ),
        (4, 9, 2)
    );
}

#[test]
fn failed_batch_rolls_back_all_documents_and_revision() {
    let store = SaveStore::in_memory().unwrap();
    store
        .commit(0, vec![put("profile", 3), put("endless", 8)])
        .unwrap();
    store.lock().unwrap().execute_batch("CREATE TRIGGER fail_write BEFORE INSERT ON documents WHEN NEW.scope='endless' BEGIN SELECT RAISE(ABORT,'disk failure fixture'); END;").unwrap();
    assert!(
        store
            .commit(1, vec![put("profile", 4), put("endless", 9)])
            .is_err()
    );
    assert_eq!(store.revision().unwrap(), 1);
    assert_eq!((read(&store, "profile"), read(&store, "endless")), (3, 8));
}

#[test]
fn two_document_batches_change_both_values_and_revision_or_none() {
    // Enumerate two writers' expectations and every ordered pair of operations on
    // two scopes, including a discard spanning both. Observe SQLite, not its SQL.
    let scopes = ["run/a", "run/b"];
    #[derive(Clone, Copy, Debug)]
    enum Op {
        Put(usize),
        Remove(usize),
        Discard,
    }
    use Op::*;
    let operations = [Put(0), Put(1), Remove(0), Remove(1), Discard];
    for first in operations {
        for second in operations {
            for offset in [-1, 0, 1] {
                let store = SaveStore::in_memory().unwrap();
                let revision = store
                    .commit(0, vec![put(scopes[0], 1), put(scopes[1], 2)])
                    .unwrap();
                let changes = [first, second].map(|op| match op {
                    Put(i) => put(scopes[i], 3),
                    Remove(i) => Change::remove::<Progress>(scopes[i]).unwrap(),
                    Discard => Change::discard_prefix("run/").unwrap(),
                });
                let compatible = match (first, second) {
                    (Discard, Discard) => true,
                    (Put(i) | Remove(i), Put(j) | Remove(j)) => i != j,
                    _ => false,
                };
                let claimed = revision.checked_add_signed(offset).unwrap();
                let accepted = compatible && claimed == revision;
                let result = store.commit(claimed, changes.into());
                assert_eq!(
                    result.is_ok(),
                    accepted,
                    "{first:?}, {second:?}, claimed revision={claimed}"
                );
                let mut expected = [Some(1), Some(2)];
                if accepted {
                    for op in [first, second] {
                        match op {
                            Put(i) => expected[i] = Some(3),
                            Remove(i) => expected[i] = None,
                            Discard => expected = [None; 2],
                        }
                    }
                }
                assert_eq!(store.revision().unwrap(), revision + u64::from(accepted));
                assert_eq!(
                    scopes.map(|s| store
                        .load::<Progress>(s)
                        .unwrap()
                        .map(|row| row.value.value)),
                    expected
                );
            }
        }
    }
}

#[test]
fn concurrent_batches_have_one_durable_winner_and_a_retryable_conflict() {
    let db = TestDb::new();
    let store = SaveStore::open(db.path()).unwrap();
    let start = std::sync::Barrier::new(2);
    let mut results = std::thread::scope(|scope| {
        let writers = [24, 75].map(|value| {
            let writer = store.clone();
            let start = &start;
            scope.spawn(move || {
                let changes = vec![put("run", value), put("profile", 100 - value)];
                start.wait();
                (value, writer.commit(0, changes))
            })
        });
        writers.map(|writer| writer.join().unwrap())
    });
    results.sort_unstable_by_key(|(_, result)| result.is_err());
    let [(winner, committed), (retry, rejected)] = results;
    assert_eq!(committed.unwrap(), 1);
    assert!(matches!(
        rejected,
        Err(SaveError::Conflict {
            expected: 0,
            actual: 1
        })
    ));
    drop(store);
    let reopened = SaveStore::open(db.path()).unwrap();
    assert_eq!(read(&reopened, "run"), winner);
    assert_eq!(read(&reopened, "profile"), 100 - winner);
    assert_eq!(reopened.commit(1, vec![put("run", retry)]).unwrap(), 2);
    assert_eq!(read(&reopened, "run"), retry);
    assert_eq!(read(&reopened, "profile"), 100 - winner);
}

#[test]
fn stale_writer_cannot_overwrite_newer_progress() {
    let store = SaveStore::in_memory().unwrap();
    store.commit(0, vec![put("endless", 8)]).unwrap();
    assert!(matches!(
        store.commit(0, vec![put("endless", 2)]),
        Err(SaveError::Conflict { .. })
    ));
    assert_eq!(read(&store, "endless"), 8);
}

#[test]
fn damaged_payload_recovers_previous_but_future_version_never_rolls_back() {
    let store = SaveStore::in_memory().unwrap();
    store.commit(0, vec![put("endless", 8)]).unwrap();
    store.commit(1, vec![put("endless", 9)]).unwrap();
    store
        .lock()
        .unwrap()
        .execute("UPDATE documents SET payload=x'00' WHERE revision=2", [])
        .unwrap();
    let loaded = store.load::<Progress>("endless").unwrap().unwrap();
    assert!(loaded.recovered);
    assert_eq!(loaded.value.value, 8);
    store
        .lock()
        .unwrap()
        .execute("UPDATE documents SET version=99 WHERE revision=2", [])
        .unwrap();
    assert!(matches!(
        store.load::<Progress>("endless"),
        Err(SaveError::FutureVersion { .. })
    ));
    assert!(matches!(
        store.commit(2, vec![put("profile", 3), put("endless", 10)]),
        Err(SaveError::FutureVersion { .. })
    ));
    assert!(store.load::<Progress>("profile").unwrap().is_none());
}

#[test]
fn tombstone_does_not_resurrect_a_finished_run() {
    let store = SaveStore::in_memory().unwrap();
    store.commit(0, vec![put("endless", 8)]).unwrap();
    store
        .commit(1, vec![Change::remove::<Progress>("endless").unwrap()])
        .unwrap();
    assert!(store.load::<Progress>("endless").unwrap().is_none());
    store
        .lock()
        .unwrap()
        .execute("UPDATE documents SET digest=x'00' WHERE revision=2", [])
        .unwrap();
    assert!(
        store.load::<Progress>("endless").is_err(),
        "损坏的删除标记必须保留错误，不能作为空档或复活旧局"
    );
    store
        .commit(2, vec![Change::remove::<Progress>("endless").unwrap()])
        .unwrap();
    store.commit(3, vec![put("endless", 9)]).unwrap();
    store
        .lock()
        .unwrap()
        .execute("UPDATE documents SET payload=x'00' WHERE revision=4", [])
        .unwrap();
    assert!(
        store.load::<Progress>("endless").is_err(),
        "上一代为空不能掩盖最新一局的损坏"
    );
}

#[test]
fn prepared_load_recovers_semantic_failure_without_rewriting_the_save() {
    let store = SaveStore::in_memory().unwrap();
    store.commit(0, vec![put("endless", 8)]).unwrap();
    store.commit(1, vec![put("endless", 9)]).unwrap();
    let calls = std::cell::RefCell::new(Vec::new());
    let loaded = store
        .load_with("endless", |value: Progress| {
            value.validate()?;
            calls.borrow_mut().push(value.value);
            if value.value == 9 {
                return Err(SaveError::Invalid("当前内容不能恢复这一代".into()));
            }
            Ok(format!("prepared:{}", value.value))
        })
        .unwrap()
        .unwrap();
    assert!(loaded.recovered);
    assert_eq!(loaded.value, "prepared:8");
    assert_eq!(*calls.borrow(), [9, 8], "每个候选只执行一次准备");
    assert_eq!(store.revision().unwrap(), 2);
    assert_eq!(read(&store, "endless"), 9, "准备和回退不能改写原档");
    assert!(
        store
            .load_with::<Progress, ()>("endless", |_| {
                Err(SaveError::Invalid("两代都不能恢复".into()))
            })
            .is_err()
    );
}

#[test]
fn discarding_a_prefix_drops_every_generation_without_reading_it() {
    let store = SaveStore::in_memory().unwrap();
    store
        .commit(
            0,
            vec![
                put("profile", 3),
                put("profile/endless", 8),
                put("profile/football", 2),
            ],
        )
        .unwrap();
    store.commit(1, vec![put("profile/endless", 9)]).unwrap();
    {
        let connection = store.lock().unwrap();
        connection
            .execute(
                "UPDATE documents SET version=99 WHERE scope='profile/endless'",
                [],
            )
            .unwrap();
        connection
            .execute(
                "UPDATE documents SET payload=x'00' WHERE scope='profile/football'",
                [],
            )
            .unwrap();
    }
    assert!(
        store
            .commit(
                2,
                vec![
                    Change::discard_prefix("profile/").unwrap(),
                    put("profile/endless", 1),
                ],
            )
            .is_err(),
        "同一批次不能写入正在丢弃的前缀"
    );
    store
        .commit(
            2,
            vec![
                Change::discard_prefix("profile/").unwrap(),
                put("profile", 4),
            ],
        )
        .unwrap();
    for scope in ["profile/endless", "profile/football"] {
        assert!(
            store.load::<Progress>(scope).unwrap().is_none(),
            "未来版本或损坏的文档也要连同上一代一起丢弃"
        );
    }
    assert_eq!(read(&store, "profile"), 4, "前缀之外的文档不受影响");
    store.commit(3, vec![put("profile/endless", 1)]).unwrap();
    assert_eq!(read(&store, "profile/endless"), 1);
}

#[test]
fn migration_is_validated_and_does_not_rewrite_original() {
    let store = SaveStore::in_memory().unwrap();
    let payload = br#"{"old_value":7}"#.to_vec();
    store
        .commit(
            0,
            vec![Change {
                scope: "profile".into(),
                target: Target::Document {
                    key: "progress",
                    version: 1,
                    payload: Some(payload.clone()),
                },
            }],
        )
        .unwrap();
    assert_eq!(read(&store, "profile"), 7);
    let original: Vec<u8> = store
        .lock()
        .unwrap()
        .query_row("SELECT payload FROM documents", [], |r| r.get(0))
        .unwrap();
    assert_eq!(original, payload);
    assert!(Change::put("profile", &Progress { value: 101 }).is_err());
}

#[test]
fn reopening_a_real_sqlite_file_preserves_data_and_rejects_foreign_files() {
    let db = TestDb::new();
    let path = db.path();
    {
        let store = SaveStore::open(&path).unwrap();
        store.commit(0, vec![put("endless", 8)]).unwrap();
    }
    assert_eq!(&std::fs::read(&path).unwrap()[..16], b"SQLite format 3\0");
    {
        let store = SaveStore::open(&path).unwrap();
        assert_eq!(read(&store, "endless"), 8);
        store
            .lock()
            .unwrap()
            .pragma_update(None, "user_version", 99)
            .unwrap();
    }
    assert!(matches!(
        SaveStore::open(&path),
        Err(SaveError::FutureVersion { .. })
    ));
    assert_eq!(
        Connection::open(&path)
            .unwrap()
            .pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap(),
        99
    );
    std::fs::remove_file(&path).unwrap();
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch("CREATE TABLE unrelated(value TEXT);")
        .unwrap();
    drop(connection);
    assert!(SaveStore::open(&path).is_err());
    std::fs::remove_file(path).unwrap();
}
