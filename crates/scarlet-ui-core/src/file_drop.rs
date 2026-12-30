//! Files that are dragged onto a window from another application.
//!
//! The platform reports them with [`FileDrag`], and views take them with
//! [`ViewExt::drop_destination`](crate::ViewExt::drop_destination) for
//! [`DroppedFiles`].

use crate::geometry::Point;
use crate::schedule::UiThread;
use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
#[cfg(feature = "std")]
use std::path::{Path, PathBuf};

/// Files dragged onto a view from the file manager or another application.
///
/// Take them with a destination for this type:
///
/// ```no_run
/// use scarlet_ui_core::prelude::*;
/// use scarlet_ui_core::DroppedFiles;
///
/// # fn example(text: State<String>) -> impl View + Clone {
/// Text::new("Drop a text file here").drop_destination(move |files: DroppedFiles, _| {
///     let text = text.clone();
///     if let Some(file) = files.files().first() {
///         file.read(move |contents| {
///             if let Ok(contents) = contents {
///                 text.set(String::from_utf8_lossy(&contents).into_owned());
///             }
///         });
///     }
/// })
/// # }
/// ```
#[derive(Clone, Debug, Default)]
pub struct DroppedFiles {
    files: Arc<[DroppedFile]>,
}

impl DroppedFiles {
    /// Put files together, for a platform or a test.
    pub fn new(files: impl IntoIterator<Item = DroppedFile>) -> Self {
        Self {
            files: files.into_iter().collect(),
        }
    }

    /// The files, in the order the other application gave them.
    ///
    /// While they are only above the window, a browser may tell less than
    /// after the drop: their number and kinds, or not even those.
    pub fn files(&self) -> &[DroppedFile] {
        &self.files
    }

    /// Whether every file whose name is known ends in one of `extensions`,
    /// which are given without the dot. Upper and lower case are the same.
    ///
    /// This is meant for `accepts`. In a browser, where names are not known
    /// before the drop, it is `true` until then and asked again at the drop.
    pub fn may_have_extension(&self, extensions: &[&str]) -> bool {
        self.files.iter().all(|file| {
            file.name().is_none_or(|name| {
                name.rsplit_once('.').is_some_and(|(_, extension)| {
                    extensions
                        .iter()
                        .any(|known| known.eq_ignore_ascii_case(extension))
                })
            })
        })
    }
}

/// One of the [`DroppedFiles`].
#[derive(Clone)]
pub struct DroppedFile {
    name: Option<Arc<str>>,
    media_type: Arc<str>,
    #[cfg(feature = "std")]
    path: Option<Arc<Path>>,
    contents: Option<Arc<dyn FileContents>>,
}

impl DroppedFile {
    /// A file with contents that a platform gets in its own way.
    ///
    /// `media_type` can be empty.
    pub fn new(
        name: impl Into<String>,
        media_type: impl Into<String>,
        contents: Arc<dyn FileContents>,
    ) -> Self {
        Self {
            name: Some(name.into().into()),
            media_type: media_type.into().into(),
            #[cfg(feature = "std")]
            path: None,
            contents: Some(contents),
        }
    }

    /// A file of which only the kind is known, because it was not dropped yet.
    pub fn unnamed(media_type: impl Into<String>) -> Self {
        Self {
            name: None,
            media_type: media_type.into().into(),
            #[cfg(feature = "std")]
            path: None,
            contents: None,
        }
    }

    /// A file or folder in the file system.
    #[cfg(feature = "std")]
    pub fn from_path(path: impl Into<PathBuf>) -> Self {
        let path: Arc<Path> = path.into().into();
        let name = path.file_name().unwrap_or(path.as_os_str());
        Self {
            name: Some(name.to_string_lossy().into()),
            media_type: "".into(),
            contents: Some(Arc::new(native::PathContents(path.clone()))),
            path: Some(path),
        }
    }

    /// The name without folders. `None` in a browser until the file is dropped.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// The kind of the file, such as `image/png`, as far as a browser tells it.
    /// Empty if it is not known, which is always so outside of browsers.
    pub fn media_type(&self) -> &str {
        &self.media_type
    }

    /// Where the file is. `None` in a browser, which does not tell it.
    #[cfg(feature = "std")]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Read the whole file without holding up the user interface.
    ///
    /// `then` runs on the UI thread in a later cycle of the application. This
    /// works in the same way everywhere, also where there is no path. It does
    /// not run if the application ends first.
    pub fn read(&self, then: impl FnOnce(Result<Vec<u8>, FileReadError>) + Send + 'static) {
        self.read_up_to(u64::MAX, then);
    }

    /// Like [`read`](Self::read), but refuse a file of more than `limit` bytes.
    pub fn read_up_to(
        &self,
        limit: u64,
        then: impl FnOnce(Result<Vec<u8>, FileReadError>) + Send + 'static,
    ) {
        let ui = UiThread::current();
        match &self.contents {
            Some(contents) => {
                contents.read(limit, Box::new(move |result| ui.run(move || then(result))))
            }
            None => ui.run(move || then(Err(FileReadError::NotDropped))),
        }
    }
}

impl core::fmt::Debug for DroppedFile {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DroppedFile")
            .field("name", &self.name)
            .field("media_type", &self.media_type)
            .finish_non_exhaustive()
    }
}

/// Why a dropped file could not be read.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileReadError {
    /// The file is still being dragged.
    NotDropped,
    /// It is a folder or something else without contents of its own.
    NotAFile,
    /// It is larger than the given limit.
    TooLarge,
    /// The system could not read it.
    Failed(String),
}

impl core::fmt::Display for FileReadError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NotDropped => f.write_str("the file was not dropped yet"),
            Self::NotAFile => f.write_str("not a file"),
            Self::TooLarge => f.write_str("the file is too large"),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for FileReadError {}

/// Takes the outcome of reading a file, on any thread.
pub type FileReadCallback = Box<dyn FnOnce(Result<Vec<u8>, FileReadError>) + Send>;

/// How a platform reads a dropped file that has no path.
pub trait FileContents: Send + Sync {
    /// Start reading, and call `done` once with the outcome. This must not
    /// block. More than `limit` bytes are [`FileReadError::TooLarge`].
    fn read(&self, limit: u64, done: FileReadCallback);
}

/// What another application's drag of files does above a window.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub enum FileDrag {
    /// The files are at this place, in logical pixels of the window.
    Moved { files: DroppedFiles, at: Point },
    /// The files were dropped there.
    Dropped { files: DroppedFiles, at: Point },
    /// The drag left the window or ended without a drop.
    Left,
}

#[cfg(feature = "std")]
mod native {
    use super::*;
    use crate::os::{Mutex, spawn_detached};
    use alloc::collections::VecDeque;
    use alloc::string::ToString;
    use std::io::Read;

    /// How many files are read at the same time.
    const WORKERS: usize = 4;

    pub(super) struct PathContents(pub Arc<Path>);

    struct Job {
        path: Arc<Path>,
        limit: u64,
        done: FileReadCallback,
    }

    struct Reading {
        waiting: VecDeque<Job>,
        workers: usize,
    }

    static READING: Mutex<Reading> = Mutex::new(Reading {
        waiting: VecDeque::new(),
        workers: 0,
    });

    impl FileContents for PathContents {
        fn read(&self, limit: u64, done: FileReadCallback) {
            let mut reading = READING.lock();
            reading.waiting.push_back(Job {
                path: self.0.clone(),
                limit,
                done,
            });
            if reading.workers < WORKERS {
                reading.workers += 1;
                drop(reading);
                spawn_detached(work);
            }
        }
    }

    fn work() {
        loop {
            let job = {
                let mut reading = READING.lock();
                let Some(job) = reading.waiting.pop_front() else {
                    reading.workers -= 1;
                    return;
                };
                job
            };
            (job.done)(read(&job.path, job.limit));
        }
    }

    pub(super) fn read(path: &Path, limit: u64) -> Result<Vec<u8>, FileReadError> {
        let failed = |error: std::io::Error| FileReadError::Failed(error.to_string());
        // Opening a pipe would wait for another program.
        let metadata = std::fs::metadata(path).map_err(failed)?;
        if !metadata.is_file() {
            return Err(FileReadError::NotAFile);
        }
        if metadata.len() > limit {
            return Err(FileReadError::TooLarge);
        }
        let mut contents = Vec::new();
        let file = std::fs::File::open(path).map_err(failed)?;
        // It may grow in the meantime.
        file.take(limit.saturating_add(1))
            .read_to_end(&mut contents)
            .map_err(failed)?;
        if contents.len() as u64 > limit {
            return Err(FileReadError::TooLarge);
        }
        Ok(contents)
    }
}

#[cfg(test)]
#[path = "file_drop_tests.rs"]
mod tests;
