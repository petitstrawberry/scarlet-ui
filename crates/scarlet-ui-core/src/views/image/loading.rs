//! Pictures that are read on other threads.

use super::*;
use crate::element::ComponentElement;
use crate::state::{Listenable, State, generate_state_id};
use alloc::collections::{BTreeMap, VecDeque};
use alloc::rc::Rc;
use alloc::sync::Weak;

/// Threads that read pictures at the same time. Each holds the pixels of one.
const WORKERS: usize = 4;

/// Pictures with a longer side are halved down to it while they are read.
/// Drawing a photo as a thumbnail then finds the pixels it needs.
const PREPARED_SIDE: u32 = 512;

/// How far an [`Image`] has come that is read in the background.
#[derive(Clone)]
pub enum ImagePhase {
    /// The picture is still being read.
    Loading,
    /// The picture, with the fit mode and tint of the image it is for.
    Ready(Image),
    /// The picture could not be read.
    Failed(ImageError),
}

#[derive(Clone)]
enum Progress {
    Loading,
    Ready(ImageSource),
    Failed(ImageError),
}

/// Files and the pictures of an application do not share names.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    File(String),
    Custom(String),
}

type Read = Box<dyn FnOnce() -> Result<ImageSource, ImageError> + Send>;

/// One picture, shared by every image that shows it.
pub(super) struct Load {
    key: Key,
    progress: State<Progress>,
    read: Mutex<Option<Read>>,
    ui: crate::schedule::UiThread,
}

/// Every picture that an image shows or waits for. A view that is built again
/// finds the picture here that its predecessor still holds.
static LOADS: Mutex<BTreeMap<Key, Weak<Load>>> = Mutex::new(BTreeMap::new());

struct Queue {
    waiting: VecDeque<Weak<Load>>,
    workers: usize,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    waiting: VecDeque::new(),
    workers: 0,
});

impl Load {
    fn start(key: Key, read: Read) -> Arc<Self> {
        let load = {
            let mut loads = LOADS.lock();
            if let Some(load) = loads.get(&key).and_then(Weak::upgrade) {
                return load;
            }
            let load = Arc::new(Self {
                key: key.clone(),
                progress: State::new(generate_state_id(), Progress::Loading),
                read: Mutex::new(Some(read)),
                ui: crate::schedule::UiThread::current(),
            });
            loads.insert(key, Arc::downgrade(&load));
            load
        };
        let start_worker = {
            let mut queue = QUEUE.lock();
            queue.waiting.push_back(Arc::downgrade(&load));
            let start = queue.workers < WORKERS;
            queue.workers += usize::from(start);
            start
        };
        if start_worker {
            start_worker_thread();
        }
        load
    }

    pub(super) fn source(&self) -> Option<ImageSource> {
        self.progress.with(|progress| match progress {
            Progress::Ready(source) => Some(source.clone()),
            _ => None,
        })
    }

    pub(super) fn listenable(&self) -> &dyn Listenable {
        &self.progress
    }

    /// Read the picture on this thread and hand it to the one of the views.
    fn run(this: &Weak<Self>) {
        // Nobody waits for it any more, such as in a row that has scrolled by.
        let Some(load) = this.upgrade() else {
            return;
        };
        let Some(read) = load.read.lock().take() else {
            return;
        };
        let ui = load.ui;
        // Whoever shows the picture may go away while it is read.
        drop(load);
        // Reading runs code of the application, which may panic.
        let mut report = Report {
            load: this.clone(),
            ui,
            progress: Some(Progress::Failed(ImageError(
                "reading the picture panicked".to_string(),
            ))),
        };
        report.progress = Some(match read() {
            Ok(source) => {
                if let ImageSource::Bitmap(bitmap) = &source {
                    bitmap.prepare(PREPARED_SIDE);
                }
                Progress::Ready(source)
            }
            Err(error) => Progress::Failed(error),
        });
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        let mut loads = LOADS.lock();
        // Another load of the same picture may have taken the place.
        if loads
            .get(&self.key)
            .is_some_and(|load| load.strong_count() == 0)
        {
            loads.remove(&self.key);
        }
    }
}

struct Report {
    load: Weak<Load>,
    ui: crate::schedule::UiThread,
    progress: Option<Progress>,
}

impl Drop for Report {
    fn drop(&mut self) {
        let (load, progress) = (self.load.clone(), self.progress.take());
        self.ui.run(move || {
            if let (Some(load), Some(progress)) = (load.upgrade(), progress) {
                load.progress.set(progress);
            }
        });
    }
}

/// A place among the workers, given back also when reading panics.
struct Worker;

impl Worker {
    fn next(&self) -> Option<Weak<Load>> {
        QUEUE.lock().waiting.pop_front()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let go_on = {
            let mut queue = QUEUE.lock();
            // Also when a picture was queued since the last look.
            let go_on = !queue.waiting.is_empty();
            queue.workers -= usize::from(!go_on);
            go_on
        };
        if go_on {
            start_worker_thread();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn start_worker_thread() {
    crate::os::spawn_detached(|| {
        let worker = Worker;
        while let Some(load) = worker.next() {
            Load::run(&load);
        }
    });
}

/// Browsers have no threads for this. Read one picture between two frames.
#[cfg(target_arch = "wasm32")]
fn start_worker_thread() {
    crate::schedule::run_on_ui_thread(|| {
        let worker = Worker;
        if let Some(load) = worker.next() {
            Load::run(&load);
        }
    });
}

impl Image {
    /// Show a JPEG, PNG or SVG file as soon as it has been read on another
    /// thread, and a placeholder until then.
    ///
    /// This can be called in every build. The file is read once for all images
    /// that show it, and again only after the last of them, clones included,
    /// is gone. A file that is not shown any more before its turn is not read.
    ///
    /// Give the image a [`frame`](crate::ViewExt::frame), because its size is
    /// not known before. See [`Self::phases`] for showing something else than
    /// the placeholder, and [`Self::load_with`] for other places than files.
    ///
    /// ```
    /// use scarlet_ui_core::{Image, ImageFit, View, ViewExt};
    ///
    /// fn thumbnail(path: &str) -> impl View + Clone + use<> {
    ///     Image::load(path).fit_mode(ImageFit::Cover).frame(96.0, 96.0)
    /// }
    /// ```
    pub fn load(path: impl Into<String>) -> Self {
        let path = path.into();
        let file = path.clone();
        Self::loading(
            Key::File(path),
            Box::new(move || Self::try_from_path(&file).map(|image| image.source)),
        )
    }

    /// Like [`Self::load`], with the bytes of the file that `read` returns.
    ///
    /// `read` runs on another thread and may wait, such as for a download. In a
    /// browser it runs between two frames instead. Images with the same `key`
    /// show the same picture, so `read` is called only for the first of them.
    ///
    /// ```
    /// use scarlet_ui_core::Image;
    ///
    /// # fn download(address: &str) -> Result<Vec<u8>, std::io::Error> { Ok(Vec::new()) }
    /// fn avatar(address: String) -> Image {
    ///     Image::load_with(address.clone(), move || download(&address))
    /// }
    /// ```
    pub fn load_with<B, E>(
        key: impl Into<String>,
        read: impl FnOnce() -> Result<B, E> + Send + 'static,
    ) -> Self
    where
        B: AsRef<[u8]>,
        E: fmt::Display,
    {
        Self::loading(
            Key::Custom(key.into()),
            Box::new(move || {
                let bytes = read().map_err(|error| ImageError(error.to_string()))?;
                Self::try_from_bytes(bytes.as_ref()).map(|image| image.source)
            }),
        )
    }

    fn loading(key: Key, read: Read) -> Self {
        Self {
            load: Some(Load::start(key, read)),
            ..Self::placeholder(1, 1)
        }
    }

    /// How far reading the picture has come. An image that is not read in the
    /// background is always ready.
    pub fn phase(&self) -> ImagePhase {
        let Some(load) = &self.load else {
            return ImagePhase::Ready(self.clone());
        };
        match load.progress.get() {
            Progress::Loading => ImagePhase::Loading,
            Progress::Ready(_) => ImagePhase::Ready(self.clone()),
            Progress::Failed(error) => ImagePhase::Failed(error),
        }
    }

    /// Decide what to show while the picture is read, and if that fails.
    ///
    /// ```
    /// use scarlet_ui_core::views::Either;
    /// use scarlet_ui_core::{Image, ImagePhase, Text, View};
    ///
    /// fn photo(path: &str) -> impl View + Clone + use<> {
    ///     Image::load(path).phases(|phase| match phase {
    ///         ImagePhase::Ready(image) => Either::A(image),
    ///         ImagePhase::Loading => Either::B(Text::new("Loading…")),
    ///         ImagePhase::Failed(error) => Either::B(Text::new(error.to_string())),
    ///     })
    /// }
    /// ```
    pub fn phases<V: View>(self, content: impl Fn(ImagePhase) -> V + 'static) -> ImagePhases {
        ImagePhases {
            image: self,
            content: Rc::new(move |phase| Box::new(content(phase))),
        }
    }
}

/// Shows a view for each [`ImagePhase`] of an image. Made by [`Image::phases`].
#[derive(Clone)]
pub struct ImagePhases {
    image: Image,
    content: Rc<dyn Fn(ImagePhase) -> Box<dyn View>>,
}

impl View for ImagePhases {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            (view.content)(view.image.phase())
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.image.listenables()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "loading_tests.rs"]
mod tests;
