//! Layouts that an application defines, with nothing but the public API.

use scarlet_ui::ComponentElement;
use scarlet_ui::backend::text::TextViewLayout;
use scarlet_ui::pipeline::RenderingPipeline;
use scarlet_ui::prelude::*;
use std::any::Any;
use std::cell::RefCell;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;

/// The example of `docs/LAYOUT.md`: items on a circle.
#[derive(Clone, PartialEq)]
struct Ring {
    radius: f32,
}

struct Angle;

impl LayoutValueKey for Angle {
    type Value = Option<f32>;

    fn default_value() -> Option<f32> {
        None
    }
}

impl Layout for Ring {
    type Cache = Size;

    fn size(
        &self,
        proposal: LayoutConstraints,
        children: &mut LayoutChildren<'_>,
        largest: &mut Size,
    ) -> Size {
        let offer = LayoutConstraints::loose(proposal.max_width, proposal.max_height);
        for mut child in children.iter_mut() {
            let size = child.measure(offer);
            largest.width = largest.width.max(size.width);
            largest.height = largest.height.max(size.height);
        }
        let across = 2.0 * self.radius;
        Size::new(across + largest.width, across + largest.height)
    }

    fn place(&self, bounds: Rect, children: &mut LayoutChildren<'_>, _: &mut Size) {
        let count = children.len() as f32;
        for (index, mut child) in children.iter_mut().enumerate() {
            let angle = (child.value::<Angle>()).unwrap_or(index as f32 / count * TAU);
            let size = child.size();
            child.place(Point::new(
                (bounds.size.width - size.width) / 2.0 + angle.cos() * self.radius,
                (bounds.size.height - size.height) / 2.0 + angle.sin() * self.radius,
            ));
        }
    }

    fn is_same_as(&self, other: &Self) -> bool {
        self == other
    }
}

#[test]
fn a_ring_places_its_items_by_angle_or_order() {
    let item = || Rectangle::new().frame(20.0, 10.0);
    let ring = Ring { radius: 60.0 }.children((
        item().layout_value::<Angle>(Some(-FRAC_PI_2)).padding(2.0),
        item(),
        item(),
        item(),
    ));
    let mut element = ring.create_element();
    let size = element.layout(LayoutConstraints::loose(500.0, 500.0));
    assert_eq!(size, Size::new(144.0, 134.0));
    let centers = element.children().iter().map(|child| {
        let bounds = child.bounds();
        let x = bounds.left() + bounds.size.width / 2.0;
        let y = bounds.top() + bounds.size.height / 2.0;
        ((x - 72.0).round(), (y - 67.0).round())
    });
    let expected = [(0.0, -60.0), (0.0, 60.0), (-60.0, 0.0), (0.0, -60.0)];
    assert_eq!(centers.collect::<Vec<_>>(), expected);
}

/// The first byte of each line that the editor shows.
type Lines = Rc<RefCell<Vec<usize>>>;

/// An editor with an overview of its wrapped lines at the right. The overview
/// draws what the layout of the editor found.
#[derive(Clone)]
struct Overview {
    lines: Lines,
    width: f32,
}

impl Overview {
    fn of(lines: &Lines, width: f32, editor: impl View + Clone) -> impl View + Clone {
        let shown = lines.clone();
        let map = Drawing::new(move |ctx, size| {
            for line in 0..shown.borrow().len() {
                let row = Rect::from_xywh(0.0, line as f32 * 2.0, size.width, 1.0);
                ctx.fill_rect(row, Color::BLUE);
            }
        });
        let lines = lines.clone();
        Self { lines, width }.children((editor, map))
    }

    fn read(layout: &TextViewLayout) -> Vec<usize> {
        let lines = layout.visual_lines.iter();
        lines.map(|line| line.text_range.start).collect()
    }
}

impl Layout for Overview {
    type Cache = ();

    fn size(&self, proposal: LayoutConstraints, _: &mut LayoutChildren<'_>, _: &mut ()) -> Size {
        Size::new(proposal.max_width, proposal.max_height)
    }

    fn place(&self, bounds: Rect, children: &mut LayoutChildren<'_>, _: &mut ()) {
        let Size { width, height } = bounds.size;
        let left = width - self.width;
        let Some(mut editor) = children.get(0) else {
            return;
        };
        editor.place_in(Rect::from_xywh(0.0, 0.0, left, height));
        let text = editor.render_object::<TextViewRenderObject>().unwrap();
        *self.lines.borrow_mut() = Self::read(text.text_layout());
        if let Some(mut map) = children.get(1) {
            map.refresh();
            map.place_in(Rect::from_xywh(left, 0.0, self.width, height));
        }
    }

    fn fills(&self) -> (bool, bool) {
        (true, true)
    }
}

/// Describes the editor again when its text or margin changes. The editor has no
/// other size then.
#[derive(Clone)]
struct Page {
    text: State<String>,
    selection: State<TextSelection>,
    margin: State<f32>,
    lines: Lines,
}

impl View for Page {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |page| {
            let editor = TextView::new(page.text.clone(), page.selection.clone())
                .wrap_mode(WrapMode::Code)
                .font_size(14.0)
                .padding(page.margin.get());
            Box::new(Overview::of(&page.lines, 40.0, editor).frame(300.0, 200.0))
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.text, &self.margin]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn editor(element: &dyn Element) -> Option<&TextViewRenderObject> {
    (element.render_object())
        .and_then(|object| object.as_any().downcast_ref())
        .or_else(|| (element.children().iter()).find_map(|child| editor(child.as_ref())))
}

#[test]
fn an_overview_follows_the_wrapped_lines_of_an_editor() {
    let page = Page {
        text: State::new(StateId::new(9001), "some words ".repeat(40)),
        selection: State::new(StateId::new(9002), TextSelection::default()),
        margin: State::new(StateId::new(9003), 0.0),
        lines: Lines::default(),
    };
    let size = Size::new(300.0, 200.0);
    let mut pipeline = RenderingPipeline::new();
    let window = Window::new("Test", page.clone()).decorated(false);
    pipeline.set_root(window.size(size).create_element());
    pipeline.resize(size);
    pipeline.layout_initial();
    let mut lines = || {
        pipeline.render().unwrap();
        let root = pipeline.element_tree().root().unwrap();
        let editor = editor(root).unwrap();
        assert_eq!(editor.size().width, 260.0);
        let lines = page.lines.borrow().clone();
        assert_eq!(lines, Overview::read(editor.text_layout()));
        lines.len()
    };
    let wide = lines();
    assert!(wide > 1);
    page.margin.set(70.0);
    assert!(lines() > wide);
    page.text.set("one\ntwo".into());
    assert_eq!(lines(), 2);
}
