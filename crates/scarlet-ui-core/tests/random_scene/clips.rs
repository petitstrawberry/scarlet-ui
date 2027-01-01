//! Views that are clipped to shapes: in each other, scrolled, turned, with
//! glass, as pictures of their own, and while their size moves.
use super::*;
use scarlet_ui_core::drawing::Outline;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Circle,
    Capsule,
    Rounded(f32),
}

impl Shape for Kind {
    fn outline(&self, bounds: Rect) -> Outline {
        match self {
            Self::Circle => Circle.outline(bounds),
            Self::Capsule => Capsule.outline(bounds),
            Self::Rounded(radius) => RoundedRectangle::new(*radius).outline(bounds),
        }
    }
}

#[derive(Clone)]
pub struct Clips {
    shape: State<Kind>,
    size: State<(f32, f32)>,
    by: State<f32>,
    turned: State<(f32, f32)>,
    leaf: Leaf,
    pictures: bool,
}

impl Clips {
    /// `pictures` leaves out what a frame made of kept pictures does not have.
    pub fn new(pictures: bool) -> Self {
        Self {
            shape: state(Kind::Circle),
            size: state((44.0, 30.0)),
            by: state(0.0),
            turned: state((20.0, 1.25)),
            leaf: Leaf::new(3, 60.0, 40.0),
            pictures,
        }
    }

    pub fn view(&self) -> AnyView {
        let fill = |color| Rectangle::new().fill(color);
        let (leaf, shape) = (self.leaf.clone(), self.shape.clone());
        // Another shape and another size, over something that shows around it.
        let sized = described(&self.size, move |(width, height)| {
            let leaf = leaf.clone();
            let clipped = described(&shape, move |shape| leaf.clone().clip_shape(shape));
            clipped.frame(width, height).background(Color::GREEN)
        });
        // Three clips around content that scrolls, each of which cuts the others.
        let leaf = self.leaf.clone();
        let nested = described(&self.by, move |by| {
            let rows: Vec<_> = (0..9).map(|_| leaf.clone().rigid()).collect();
            let inside = ScrollView::new(VStack::new(rows).spacing(3.0).repaint_boundary());
            let inside = inside.frame(60.0, 40.0).offset(by - 6.0, -4.0);
            let inside = inside.frame(60.0, 40.0).clip_shape(Capsule);
            let inside = inside.offset(9.0, 3.0).frame(60.0, 40.0);
            inside.clip_shape(Circle)
        });
        let leaf = self.leaf.clone();
        let scrolled = ScrollView::new(
            VStack::new((
                sized,
                leaf.clone().frame(50.0, 24.0).clip_shape(Capsule),
                fill(Color::RED).frame(36.0, 36.0).clip_shape(Circle),
                leaf.clone().frame(70.0, 50.0).clip_shape(Capsule),
            ))
            .spacing(4.0),
        );
        let mut views = vec![
            AnyView::new(scrolled.frame(90.0, 84.0).clip_shape(Capsule)),
            AnyView::new(nested.offset(100.0, 4.0)),
        ];
        if !self.pictures {
            views.push(described(&self.turned, move |(degrees, scale)| {
                let round = leaf.clone().frame(40.0, 24.0).clip_shape(Capsule);
                let round = round.rotation_effect(degrees).scale_effect(scale);
                round.offset(110.0, 60.0)
            }));
            let stripes: Vec<_> = (0..6)
                .map(|at| fill(color(at * 5)).frame(14.0, 50.0))
                .collect();
            let glass = self.leaf.clone().frame(20.0, 10.0).padding(14.0);
            let glass = glass.glass(GlassMaterial::regular()).clip_shape(Circle);
            let layers = (HStack::new(stripes).spacing(0.0), glass.offset(20.0, 6.0));
            views.push(AnyView::new(
                ZStack::new(layers)
                    .alignment(Alignment::TopLeading)
                    .offset(10.0, 100.0),
            ));
        }
        AnyView::new(ZStack::new(views).alignment(Alignment::TopLeading))
    }
}

/// How many frames [`change`] has.
pub const FRAMES: usize = 14;

/// Make the changes before a frame.
pub fn change(host: &mut Host, clips: &Clips, frame: usize) {
    let animation = Animation::linear(Duration::from_millis(80));
    match frame {
        0 => {}
        1 => clips.shape.set(Kind::Rounded(5.0)),
        2 => clips.leaf.color.set(color(50)),
        3 => clips.size.set((30.0, 44.0)),
        4 => clips.shape.set(Kind::Capsule),
        5 => clips.by.set(17.0),
        6 => clips.turned.set((75.0, 0.8)),
        7 => host.change(Change::Scroll(40.0, 40.0, 0.0, -23.0)),
        8 => with_animation(animation, || clips.size.set((61.0, 20.0))),
        9 => host.change(Change::Advance(35)),
        10 => host.change(Change::Advance(35)),
        11 => clips.shape.set(Kind::Circle),
        // The second time, only kept pictures move.
        12 | 13 => host.change(Change::Scroll(130.0, 24.0, 0.0, -9.0)),
        _ => unreachable!(),
    }
}
