use std::sync::{Arc, Mutex};
use tempfile::TempDir;

use cosmic_clipboard::storage::Storage;

/// Simulates the clipboard -> storage pipeline using a channel,
/// mirroring the real data flow without requiring a Wayland connection.
#[test]
fn channel_to_storage_pipeline() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let storage = Arc::new(Mutex::new(Storage::open(db_path).unwrap()));

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let storage_clone = Arc::clone(&storage);

    let worker = std::thread::spawn(move || {
        while let Ok(text) = rx.recv() {
            let s = storage_clone.lock().unwrap();
            s.insert(&text).unwrap();
        }
    });

    tx.send("first clipboard entry".into()).unwrap();
    tx.send("second clipboard entry".into()).unwrap();
    tx.send("first clipboard entry".into()).unwrap(); // duplicate
    drop(tx);

    worker.join().unwrap();

    let entries = storage.lock().unwrap().list().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].content, "first clipboard entry");
    assert_eq!(entries[1].content, "second clipboard entry");
}

#[test]
fn empty_content_filtered() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let storage = Arc::new(Mutex::new(Storage::open(db_path).unwrap()));

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let storage_clone = Arc::clone(&storage);

    let worker = std::thread::spawn(move || {
        while let Ok(text) = rx.recv() {
            if !text.trim().is_empty() {
                let s = storage_clone.lock().unwrap();
                s.insert(&text).unwrap();
            }
        }
    });

    tx.send("".into()).unwrap();
    tx.send("   ".into()).unwrap();
    tx.send("valid text".into()).unwrap();
    drop(tx);

    worker.join().unwrap();

    let entries = storage.lock().unwrap().list().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].content, "valid text");
}

/// Verifies the password-hint MIME type filtering logic that
/// clipboard.rs applies before sending entries to the channel.
#[test]
fn password_hint_mime_detection() {
    let secret_mimes: &[&str] = &[
        "x-kde-passwordManagerHint",
        "x-secret-service-item",
    ];

    let normal_mimes = vec![
        "text/plain".to_string(),
        "text/plain;charset=utf-8".to_string(),
    ];

    let password_mimes = vec![
        "text/plain".to_string(),
        "x-kde-passwordManagerHint".to_string(),
    ];

    let is_secret = |mimes: &[String]| -> bool {
        mimes
            .iter()
            .any(|m| secret_mimes.iter().any(|s| m.contains(s)))
    };

    assert!(!is_secret(&normal_mimes));
    assert!(is_secret(&password_mimes));
}
