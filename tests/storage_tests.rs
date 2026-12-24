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

fn png(width: u32, height: u32, shade: u8) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(width, height, image::Rgb([shade; 3]))
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn image_clip(bytes: Vec<u8>) -> cosmic_clipboard::content::Clip {
    let (label, data) = cosmic_clipboard::image_clip::read_image("image/png", bytes).unwrap();
    cosmic_clipboard::content::Clip::image(label, data)
}

#[test]
fn image_round_trip() {
    use cosmic_clipboard::content::Kind;
    let (storage, _dir) = test_storage();
    let bytes = png(300, 200, 7);
    let clip = image_clip(bytes.clone());
    storage.insert_clip(&clip).unwrap();

    let entries = storage.list().unwrap();
    assert_eq!(entries[0].kind, Kind::Image);
    assert_eq!(entries[0].label(80), "Image 300×200 PNG");
    assert!(entries[0].thumb.is_some());

    let restored = storage.clip(entries[0].id).unwrap().unwrap();
    assert_eq!(restored, clip);
    assert_eq!(restored.offers(), vec![("image/png", bytes)]);
    assert_eq!(storage.search("300×200").unwrap().len(), 1);
    assert!(storage.clip(9999).unwrap().is_none());
}

#[test]
fn images_deduplicate_by_pixels_not_by_label() {
    let (storage, _dir) = test_storage();
    let (a, b) = (image_clip(png(20, 20, 1)), image_clip(png(20, 20, 2)));
    assert_eq!(a.content, b.content);
    storage.insert_clip(&a).unwrap();
    storage.insert_clip(&b).unwrap();
    storage.insert_clip(&a).unwrap();

    let entries = storage.list().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(storage.clip(entries[0].id).unwrap().unwrap(), a);
    assert_eq!(storage.clip(entries[1].id).unwrap().unwrap(), b);
}

#[test]
fn old_images_are_pruned_but_text_stays() {
    use cosmic_clipboard::content::Kind;
    let (storage, _dir) = test_storage();
    storage.insert("oldest text").unwrap();
    for shade in 0..35 {
        storage.insert_clip(&image_clip(png(20, 20, shade))).unwrap();
    }
    let entries = storage.list().unwrap();
    assert_eq!(entries.iter().filter(|e| e.kind == Kind::Image).count(), 30);
    assert!(entries.iter().any(|e| e.content == "oldest text"));
    assert_eq!(storage.clip(entries[0].id).unwrap().unwrap(), image_clip(png(20, 20, 34)));
}

#[test]
fn text_with_an_image_label_is_a_separate_entry() {
    let (storage, _dir) = test_storage();
    storage.insert_clip(&image_clip(png(20, 20, 1))).unwrap();
    storage.insert("Image 20×20 PNG").unwrap();
    storage.insert("Image 20×20 PNG").unwrap();
    assert_eq!(storage.list().unwrap().len(), 2);
    storage.clear_all().unwrap();
    assert!(storage.list().unwrap().is_empty());
}
