//! Isolated interactive AppKit smoke test. No document or filesystem writes.
//! Run with `cargo run -p scarlet-ui --example file-dialog-smoke --features platform-winit`.
use scarlet_ui::{PlatformWindow, WindowContext, WindowId, file_dialog::*, prelude::*};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const PAUSE: Duration = Duration::from_secs(2);
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Default)]
struct Probe {
    inner: Arc<Mutex<Model>>,
}
#[derive(Default)]
struct Model {
    owner: Option<WindowId>,
    receipt: Option<FileDialogHandle>,
    stage: usize,
    timer: Option<TimerHandle>,
}
impl Application for Probe {
    fn scenes(&self) -> impl Scene {
        Window::new(
            "ScarletUI file dialog verification",
            Text::new("Isolated dialog probe — no files are written"),
        )
        .scene_key("probe")
        .size(Size::new(520., 180.))
    }
    fn on_window_created(&mut self, ctx: &WindowContext, _: &mut dyn PlatformWindow) {
        self.inner.lock().unwrap().owner = Some(ctx.window_id);
        self.show_after_pause();
    }
}
impl Probe {
    fn show_after_pause(&self) {
        let probe = self.clone();
        self.inner.lock().unwrap().timer = Some(after(PAUSE, move || probe.show()));
    }
    fn show(&self) {
        let mut m = self.inner.lock().unwrap();
        let mode = [
            FileDialogMode::Open,
            FileDialogMode::OpenMultiple,
            FileDialogMode::Save,
            FileDialogMode::Open,
        ][m.stage];
        let mut options = FileDialog::new(mode);
        options.title = format!("ScarletUI isolated probe: {mode:?}");
        options.initial_directory =
            Some(std::path::PathBuf::from("/tmp/scarlet-dialog-fixtures").into());
        options.default_name = Some(
            if m.stage == 2 {
                "検証.wav"
            } else {
                "alpha.wav"
            }
            .into(),
        );
        options.filters = vec![FileDialogFilter {
            name: "WAV".into(),
            extensions: vec!["wav".into()],
        }];
        println!("opening stage {}: {mode:?}", m.stage);
        let receipt = options.show(m.owner.unwrap());
        let probe = self.clone();
        receipt.on_complete(move |result| probe.finish_stage(result));
        m.timer = Some(if m.stage == 3 {
            // Close the owner while its dialog is open.
            after(PAUSE, || scarlet_ui::dismiss_window("probe"))
        } else {
            let receipt = receipt.clone();
            after(TIMEOUT, move || receipt.cancel())
        });
        m.receipt = Some(receipt);
    }
    fn finish_stage(&self, result: FileDialogResult) {
        let stage = {
            let mut m = self.inner.lock().unwrap();
            println!("dialog stage {}: {result:?}", m.stage);
            m.receipt = None;
            m.stage += 1;
            m.stage
        };
        if stage < 4 {
            self.show_after_pause();
        } else {
            self.inner.lock().unwrap().timer =
                Some(after(PAUSE, || scarlet_ui::dismiss_window("probe")));
        }
    }
}
impl View for Probe {
    fn create_element(&self) -> Box<dyn Element> {
        Text::new("Dialog probe").create_element()
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
fn main() {
    let mut app = Probe::default();
    app.run().unwrap();
    if let Some(receipt) = &app.inner.lock().unwrap().receipt {
        println!("owner closed: {}", receipt.is_finished());
    }
    println!("file-dialog smoke finished");
}
