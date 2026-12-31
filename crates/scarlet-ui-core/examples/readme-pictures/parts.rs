//! Small views that more than one picture uses.
use scarlet_ui_core::{element::ComponentElement, element::Element, prelude::*, state::Listenable};
use std::{any::Any, ops::RangeInclusive, rc::Rc};

/// Something at a place of the picture.
pub fn at(x: f32, y: f32, view: impl View + Clone + 'static) -> Box<dyn View> {
    Box::new(view.offset(x, y))
}

/// Text in the usual sizes of the pictures.
pub fn text(content: &str, size: f32) -> Text {
    Text::new(content).font_size(size)
}

pub fn quiet(content: &str, size: f32) -> Text {
    text(content, size).color(SystemColor::TextSecondary)
}

type Describe<T, V> = Rc<dyn Fn(&State<T>) -> V>;

/// A view that is described anew when a state changes.
#[derive(Clone)]
pub struct Watch<T: Clone + 'static, V> {
    state: State<T>,
    describe: Describe<T, V>,
}

impl<T: Clone, V> Watch<T, V> {
    pub fn new(state: &State<T>, describe: impl Fn(&State<T>) -> V + 'static) -> Self {
        Self {
            state: state.clone(),
            describe: Rc::new(describe),
        }
    }
}

impl<T: Clone + Send + 'static, V: View + Clone + 'static> View for Watch<T, V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            Box::new((view.describe)(&view.state))
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.state]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A ring to turn by dragging up or down.
pub fn dial(
    value: impl Into<Binding<f32>>,
    range: RangeInclusive<f32>,
    side: f32,
    width: f32,
    color: Color,
) -> impl View + Clone {
    let control = ValueControl::new(value, range).content(move |state| {
        Drawing::of(state.fraction as f32, move |ctx, size, &fraction| {
            let center = Point::new(size.width / 2.0, size.height / 2.0);
            let radius = (size.width - width) / 2.0;
            let (start, sweep) = (135.0_f32.to_radians(), 270.0_f32.to_radians());
            let track = ColorPalette::current().text_primary().with_opacity(0.14);
            ctx.stroke_arc(center, radius, start, sweep, width, track);
            ctx.stroke_arc(center, radius, start, sweep * fraction, width, color);
            let end = start + sweep * fraction;
            let knob = Point::new(center.x + end.cos() * radius, center.y + end.sin() * radius);
            ctx.fill_circle(knob, width * 0.30, Color::WHITE);
        })
    });
    control.frame(side, side)
}

/// The shadow of a window or a tile. It is made of many faint shapes, as the steps
/// of one wide shadow of the renderer could be seen on a light ground.
pub fn shadow(size: Size, radius: f32, down: f32, reach: f32, opacity: f32) -> impl View + Clone {
    Drawing::of(
        (radius, reach, opacity),
        |ctx, size, &(radius, reach, opacity)| {
            let count = (reach * 0.9) as usize;
            let whole: f32 = (0..count).map(|step| (step + 1) as f32).sum();
            for step in 0..count {
                // From the outside, where it is weak, to the edge.
                let out = reach * (1.0 - 1.35 * step as f32 / count as f32);
                let color =
                    crate::silk::hex(0x2A0412).with_opacity(opacity * (step + 1) as f32 / whole);
                let (width, height) = (size.width + 2.0 * out, size.height + 2.0 * out);
                let rect = Rect::from_xywh(-out, -out, width, height);
                ctx.fill_rounded_rect(rect, (radius + out).max(4.0), color);
            }
        },
    )
    .paint_outsets(EdgeInsets::all(reach + 2.0))
    .frame(size.width, size.height)
    .offset(0.0, down)
}
