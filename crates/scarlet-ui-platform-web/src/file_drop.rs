//! Files dragged onto the canvas from outside of the page.
//!
//! A page only learns their names once they are dropped. Their contents then
//! come from the browser without the page waiting for them.
use scarlet_ui_core::file_drop::{
    DroppedFile, DroppedFiles, FileContents, FileDrag, FileReadCallback, FileReadError,
};
use scarlet_ui_core::geometry::Point;
use std::{cell::RefCell, collections::VecDeque, rc::Rc, sync::Arc};
use wasm_bindgen::JsCast;
use web_sys::{DataTransfer, DragEvent, Element, HtmlCanvasElement};

pub(crate) type FileDrops = Rc<RefCell<VecDeque<FileDrag>>>;

/// The events of the canvas that belong to a drag.
pub(crate) const EVENTS: [&str; 4] = ["dragenter", "dragover", "dragleave", "drop"];

pub(crate) fn handle(
    drops: &FileDrops,
    canvas: &HtmlCanvasElement,
    kind: &str,
    event: &web_sys::Event,
) {
    let Some((event, data)) = with_files(event) else {
        return;
    };
    let mut drops = drops.borrow_mut();
    if kind == "dragleave" {
        drops.push_back(FileDrag::Left);
        return;
    }
    // This makes the canvas a place to drop on, and keeps the browser from
    // opening the file instead of the page.
    event.prevent_default();
    let rect = canvas.get_bounding_client_rect();
    let at = Point::new(
        ((event.client_x() as f64 - rect.left()) * canvas.client_width() as f64
            / rect.width().max(1.0)) as f32,
        ((event.client_y() as f64 - rect.top()) * canvas.client_height() as f64
            / rect.height().max(1.0)) as f32,
    );
    if kind == "drop" {
        let files = data.files();
        let files = (0..files.as_ref().map_or(0, |files| files.length()))
            .filter_map(|index| files.as_ref()?.get(index))
            .map(|file| DroppedFile::new(file.name(), file.type_(), Arc::new(Contents(file))));
        let files = DroppedFiles::new(files);
        drops.push_back(FileDrag::Dropped { files, at });
        return;
    }
    data.set_drop_effect("copy");
    let items = data.items();
    let files = (0..items.length())
        .filter_map(|index| items.get(index))
        .filter(|item| item.kind() == "file")
        .map(|item| DroppedFile::unnamed(item.type_()));
    let moved = FileDrag::Moved {
        files: DroppedFiles::new(files),
        at,
    };
    // The browser also repeats this while the pointer rests.
    if let Some(last @ FileDrag::Moved { .. }) = drops.back_mut() {
        *last = moved;
    } else {
        drops.push_back(moved);
    }
}

/// A file dropped beside the canvas would replace the page. Leave alone what
/// the page itself handles.
pub(crate) fn keep_page(event: &web_sys::Event) {
    if event.default_prevented() {
        return;
    }
    let Some((event, data)) = with_files(event) else {
        return;
    };
    let takes_files = event
        .target()
        .and_then(|target| target.dyn_into::<Element>().ok())
        .and_then(|element| element.closest("input[type=file]").ok().flatten())
        .is_some();
    if !takes_files {
        event.prevent_default();
        data.set_drop_effect("none");
    }
}

fn with_files(event: &web_sys::Event) -> Option<(&DragEvent, DataTransfer)> {
    let event = event.dyn_ref::<DragEvent>()?;
    let data = event.data_transfer()?;
    data.types()
        .includes(&"Files".into(), 0)
        .then_some((event, data))
}

struct Contents(web_sys::File);

impl FileContents for Contents {
    fn read(&self, limit: u64, done: FileReadCallback) {
        if self.0.size() > limit as f64 {
            return done(Err(FileReadError::TooLarge));
        }
        let contents = self.0.array_buffer();
        wasm_bindgen_futures::spawn_local(async move {
            done(match wasm_bindgen_futures::JsFuture::from(contents).await {
                Ok(contents) => Ok(js_sys::Uint8Array::new(&contents).to_vec()),
                // Among them folders, which look like files until here.
                Err(error) => Err(FileReadError::Failed(crate::describe(&error))),
            });
        });
    }
}
