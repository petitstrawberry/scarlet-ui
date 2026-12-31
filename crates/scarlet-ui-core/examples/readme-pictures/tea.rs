//! The window of the first example in the README, `tea-timer` of the crate
//! `scarlet-ui`: the same views with the same sizes.
use crate::{Studio, parts::Watch, state};
use scarlet_ui_core::prelude::*;

pub fn picture(scheme: ColorScheme) -> Studio {
    let content = Watch::new(&state(3.0_f32), |minutes| {
        let minutes = minutes.clone();
        VStack::new((
            Text::new(format!("{:.0} min", minutes.get())).font_size(40.0),
            Slider::new(minutes.clone()).min(0.0).max(15.0),
            Button::new("Green tea").on_click(move || minutes.set(3.0)),
        ))
        .spacing(16.0)
        .padding(24.0)
    });
    let window = Window::new("Tea", content).size(Size::new(360.0, 240.0));
    Studio::of(window.color_scheme(scheme))
}
