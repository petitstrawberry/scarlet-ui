//! The first example of the README.
use scarlet_ui::{prelude::*, vstack};
use scarlet_ui_macros::View;

#[derive(View, Clone, Default)]
#[view(body = content)]
struct TeaTimer {
    minutes: State<f32>,
}

impl TeaTimer {
    fn content(&self) -> impl View + Clone + use<> {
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

impl Application for TeaTimer {
    fn scenes(&self) -> impl Scene {
        let window = Window::new("Tea", self.content()).size(Size::new(360.0, 240.0));
        WindowGroup::new("main", window)
    }
}

fn main() -> scarlet_ui::Result<()> {
    TeaTimer::default().run()
}
