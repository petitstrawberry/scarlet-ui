use super::*;
use alloc::vec;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Contents that a platform holds in its own way.
struct Held(&'static [u8]);

impl FileContents for Held {
    fn read(&self, limit: u64, done: FileReadCallback) {
        done(if self.0.len() as u64 > limit {
            Err(FileReadError::TooLarge)
        } else {
            Ok(self.0.to_vec())
        });
    }
}

/// Read as an application does, whose runner gives the result to `then`.
fn read(file: &DroppedFile, limit: u64) -> Result<Vec<u8>, FileReadError> {
    let (sender, receiver) = mpsc::channel();
    file.read_up_to(limit, move |result| sender.send(result).unwrap());
    assert!(receiver.try_recv().is_err(), "never before `read` returns");
    let started = Instant::now();
    loop {
        crate::schedule::run_due();
        if let Ok(result) = receiver.try_recv() {
            return result;
        }
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_file_is_read_in_the_same_way_with_and_without_a_path() {
    let folder = std::env::temp_dir().join(format!("scarlet-drop-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("notes ü.TXT");
    std::fs::write(&path, b"hello").unwrap();

    let native = DroppedFile::from_path(&path);
    assert_eq!(native.path(), Some(path.as_path()));
    let held = DroppedFile::new("notes ü.TXT", "text/plain", Arc::new(Held(b"hello")));
    assert_eq!(held.path(), None);
    for file in [&native, &held] {
        assert_eq!(file.name(), Some("notes ü.TXT"));
        assert_eq!(read(file, 5), Ok(b"hello".to_vec()));
        assert_eq!(read(file, 4), Err(FileReadError::TooLarge));
    }

    assert_eq!(
        read(&DroppedFile::from_path(&folder), u64::MAX),
        Err(FileReadError::NotAFile)
    );
    assert!(matches!(
        read(&DroppedFile::from_path(folder.join("gone")), u64::MAX),
        Err(FileReadError::Failed(_))
    ));
    assert_eq!(
        read(&DroppedFile::unnamed("text/plain"), u64::MAX),
        Err(FileReadError::NotDropped)
    );
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn many_files_are_all_read() {
    let folder = std::env::temp_dir().join(format!("scarlet-drops-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let (sender, receiver) = mpsc::channel();
    for index in 0..50_u8 {
        let path = folder.join(index.to_string());
        std::fs::write(&path, [index]).unwrap();
        let sender = sender.clone();
        DroppedFile::from_path(path).read(move |result| sender.send(result.unwrap()).unwrap());
    }
    let mut read = Vec::new();
    let started = Instant::now();
    while read.len() < 50 {
        crate::schedule::run_due();
        read.extend(receiver.try_iter().map(|contents| contents[0]));
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(1));
    }
    read.sort();
    assert_eq!(read, (0..50).collect::<Vec<_>>());
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn extensions_are_compared_as_far_as_names_are_known() {
    let named = |name: &str| DroppedFile::new(name, "", Arc::new(Held(b"")));
    let ends =
        |files: Vec<DroppedFile>| DroppedFiles::new(files).may_have_extension(&["png", "jpg"]);
    assert!(ends(vec![named("a.png"), named("b.c.JPG")]));
    assert!(!ends(vec![named("a.png"), named("b.txt")]));
    assert!(!ends(vec![named("png")]));
    assert!(ends(vec![DroppedFile::unnamed("")]));
    assert!(ends(vec![]));
}
