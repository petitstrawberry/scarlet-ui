//! The first example of the README.
use scarlet_ui::{prelude::*, vstack};
use scarlet_ui_macros::{ApplicationState, View};

#[derive(View, Clone, Default)]
struct TeaTimer {
    minutes: State<f32>,
}

impl TeaTimer {
    fn body(&self) -> impl View + Clone {
        let minutes = self.minutes.clone();
        vstack! {
            Text::new(format!("{:.0} min", minutes.get())).font_size(40.0),
            Slider::new(minutes.clone()).min(0.0).max(15.0),
            Button::new("Green tea").on_click(move || minutes.set(3.0)),
        }
        .spacing(16.0)
        .padding(24.0)
    }
}

#[derive(ApplicationState, Clone, Default)]
struct TeaApp {
    timer: TeaTimer,
}

impl Application for TeaApp {
    fn scenes(&self) -> impl Scene {
        let window = Window::new("Tea", self.timer.clone()).size(Size::new(360.0, 240.0));
        WindowGroup::new("main", window)
    }
}

fn main() -> scarlet_ui::Result<()> {
    TeaApp::default().run()
}
