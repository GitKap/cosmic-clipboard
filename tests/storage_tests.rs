use cosmic_clipboard::storage::Storage;
use tempfile::TempDir;

fn test_storage() -> (Storage, TempDir) {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let storage = Storage::open(db_path).unwrap();
    (storage, dir)
}

#[test]
fn insert_and_retrieve() {
    let (storage, _dir) = test_storage();

    storage.insert("hello world").unwrap();
    storage.insert("second entry").unwrap();

    let entries = storage.list().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].content, "second entry");
    assert_eq!(entries[1].content, "hello world");
}

#[test]
fn deduplication_moves_to_top() {
    let (storage, _dir) = test_storage();

    storage.insert("first").unwrap();
    storage.insert("second").unwrap();
    storage.insert("first").unwrap();

    let entries = storage.list().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].content, "first");
    assert_eq!(entries[1].content, "second");
}

#[test]
fn max_entries_pruning() {
    let (storage, _dir) = test_storage();

    for i in 0..=200 {
        storage.insert(&format!("entry {i}")).unwrap();
    }

    let entries = storage.list().unwrap();
    assert_eq!(entries.len(), 200);
    assert_eq!(entries[0].content, "entry 200");
    // The oldest entry ("entry 0") should have been pruned
    assert!(entries.iter().all(|e| e.content != "entry 0"));
}

#[test]
fn search_case_insensitive() {
    let (storage, _dir) = test_storage();

    storage.insert("Hello World").unwrap();
    storage.insert("foo bar baz").unwrap();
    storage.insert("HELLO again").unwrap();

    let results = storage.search("hello").unwrap();
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|e| e.content.to_lowercase().contains("hello")));
}

#[test]
fn search_no_results() {
    let (storage, _dir) = test_storage();

    storage.insert("hello world").unwrap();

    let results = storage.search("xyz_not_found").unwrap();
    assert!(results.is_empty());
}

#[test]
fn delete_entry() {
    let (storage, _dir) = test_storage();

    storage.insert("to keep").unwrap();
    storage.insert("to delete").unwrap();

    let entries = storage.list().unwrap();
    let delete_id = entries
        .iter()
        .find(|e| e.content == "to delete")
        .unwrap()
        .id;

    storage.delete(delete_id).unwrap();

    let entries = storage.list().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].content, "to keep");
}

#[test]
fn clear_all() {
    let (storage, _dir) = test_storage();

    storage.insert("one").unwrap();
    storage.insert("two").unwrap();
    storage.insert("three").unwrap();

    storage.clear_all().unwrap();

    let entries = storage.list().unwrap();
    assert!(entries.is_empty());
}

#[test]
fn empty_and_whitespace_ignored() {
    let (storage, _dir) = test_storage();

    storage.insert("").unwrap();
    storage.insert("   ").unwrap();
    storage.insert("\n\t").unwrap();

    let entries = storage.list().unwrap();
    assert!(entries.is_empty());
}

#[test]
fn file_entries_keep_their_kind() {
    use cosmic_clipboard::content::{Clip, Kind};
    let (storage, _dir) = test_storage();

    storage.insert("/tmp/a.pdf").unwrap();
    storage.insert_clip(&Clip::files(&["/tmp/a.pdf".into()])).unwrap();

    let entries = storage.list().unwrap();
    assert_eq!(entries.len(), 2, "same path as text and as file are different entries");
    assert_eq!(entries[0].kind, Kind::Files);
    assert_eq!(entries[1].kind, Kind::Text);

    storage.insert_clip(&Clip::files(&["/tmp/a.pdf".into()])).unwrap();
    assert_eq!(storage.list().unwrap().len(), 2);
}

#[test]
fn old_database_is_migrated() {
    use cosmic_clipboard::content::Kind;
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("old.db");
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE history (id INTEGER PRIMARY KEY AUTOINCREMENT, content TEXT NOT NULL,
             copied_at DATETIME DEFAULT CURRENT_TIMESTAMP);
             INSERT INTO history (content) VALUES ('legacy');",
        )
        .unwrap();
    }
    let storage = Storage::open(db_path.clone()).unwrap();
    let entries = storage.list().unwrap();
    assert_eq!(entries[0].content, "legacy");
    assert_eq!(entries[0].kind, Kind::Text);
    drop(storage);
    Storage::open(db_path).unwrap(); // reopening a migrated DB works
}
