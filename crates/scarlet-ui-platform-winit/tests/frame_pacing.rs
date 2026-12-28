//! Opens a window of the operating system that changes with every frame.
//!
//! The frames are granted by the display on macOS, which nothing but a real
//! event loop can show to work. AppKit wants the main thread, so this has no
//! test harness.
use scarlet_ui_core::element::Element;
use scarlet_ui_core::geometry::Size;
use scarlet_ui_core::prelude::*;
use scarlet_ui_core::state::Listenable;
use scarlet_ui_core::{ApplicationRunner, StateId, WindowContext, dismiss_window};
use scarlet_ui_platform_winit::WinitBackend;
use std::time::{Duration, Instant};

#[derive(Clone)]
struct Busy {
    frame: State<u32>,
    times: Vec<Instant>,
}

impl View for Busy {
    fn create_element(&self) -> Box<dyn Element> {
        Text::new(format!("Frame {}", self.frame.get())).create_element()
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.frame]
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl Application for Busy {
    fn scenes(&self) -> impl Scene {
        let content = Text::new(format!("Frame {}", self.frame.get()));
        let window = Window::new("Frame pacing", content).size(Size::new(300.0, 200.0));
        WindowGroup::new("main", window)
    }

    fn on_frame_presented(&mut self, _: &WindowContext) {
        let now = Instant::now();
        self.times.push(now);
        // From the first frame: opening the window can take seconds.
        if now - self.times[0] < Duration::from_secs(4) {
            self.frame.set(self.times.len() as u32);
        } else {
            dismiss_window("main");
        }
    }
}

fn main() {
    // Respect the filter of `cargo test`, as a harness would.
    let mut filters = std::env::args()
        .skip(1)
        .filter(|word| !word.starts_with('-'));
    let chosen = filters
        .next()
        .is_none_or(|word| "frame_pacing".contains(&word));
    if !chosen || !cfg!(target_os = "macos") {
        println!("skipped");
        return;
    }
    // Should no frame ever be granted, nothing else would end this.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(60));
        eprintln!("the window did not draw for a minute");
        std::process::exit(1);
    });
    let mut app = Busy {
        frame: State::new(StateId::new(1), 0),
        times: Vec::new(),
    };
    ApplicationRunner::new(Box::new(WinitBackend::new()))
        .run(&mut app)
        .unwrap();
    let mut gaps: Vec<_> = app.times.windows(2).map(|pair| pair[1] - pair[0]).collect();
    gaps.sort();
    println!(
        "{} frames, {:?} apart, at most {:?}",
        app.times.len(),
        gaps.get(gaps.len() / 2),
        gaps.last()
    );
    // Whether the display only starts late or stops in between.
    for pair in app.times.windows(2) {
        let gap = pair[1] - pair[0];
        if gap > Duration::from_millis(50) {
            println!("{gap:?} without a frame after {:?}", pair[0] - app.times[0]);
        }
    }
    // Two in a second is what a window gets that cannot be seen, and a machine
    // without a screen may show none.
    assert!(app.times.len() >= 4);
}
