//! Values that views give to the views around them, with nothing but the public
//! API. Most tests put a mark on each spot of a tree and look whether the marks
//! are where the spots are, in the same frame and with the same pixels as a
//! frame that is drawn from nothing.

use scarlet_ui_core::platform::DamageRect;
use scarlet_ui_core::element::{ComponentElement, Element, UpdateResult};
use scarlet_ui_core::event::{Event, MouseEvent, ScrollSource, WheelPhase};
use scarlet_ui_core::pipeline::RenderingPipeline;
use scarlet_ui_core::prelude::*;
use scarlet_ui_core::backend::{BackendFrame, CpuPaintRenderer, PaintBackend};
use scarlet_ui_core::{RenderObject, RenderElement};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

const SIZE: Size = Size {
    width: 200.0,
    height: 160.0,
};

type Count = Rc<Cell<usize>>;

fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(value)
}

/// Where the spots are.
struct Spots;

impl PreferenceKey for Spots {
    type Value = Vec<(u32, Rect)>;

    fn default_value() -> Self::Value {
        Vec::new()
    }

    fn reduce(all: &mut Self::Value, next: Self::Value) {
        all.extend(next);
    }
}

/// Shows a color, has a size from a state, and counts its layouts.
#[derive(Clone)]
struct Leaf {
    id: u32,
    color: Color,
    size: State<Size>,
    layouts: Count,
}

impl Leaf {
    fn new(id: u32, width: f32, height: f32) -> Self {
        Self {
            id,
            color: Color::rgb(0, 0, 200),
            size: state(Size::new(width, height)),
            layouts: Count::default(),
        }
    }

    /// The same, telling where it is.
    fn spot(&self) -> impl View + Clone + use<> {
        let id = self.id;
        let tell = move |rect| vec![(id, rect)];
        (self.clone()).anchor_preference::<Spots>(Anchor::bounds(), tell)
    }
}

fn spot(id: u32, width: f32, height: f32) -> impl View + Clone {
    Leaf::new(id, width, height).spot()
}

impl View for Leaf {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_children_and_updater(
            self.clone(),
            |leaf| LeafObject {
                leaf: leaf.clone(),
                wish: leaf.size.get(),
                size: Size::ZERO,
            },
            |object, leaf| {
                let old = std::mem::replace(&mut object.wish, leaf.size.get());
                object.leaf = leaf.clone();
                if old == object.wish {
                    UpdateResult::NoChange
                } else {
                    UpdateResult::Updated
                }
            },
            |_| Vec::new(),
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.size]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

struct LeafObject {
    leaf: Leaf,
    wish: Size,
    size: Size,
}

impl RenderObject for LeafObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn update_needs_layout(&self) -> bool {
        true
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.leaf.layouts.set(self.leaf.layouts.get() + 1);
        self.size = constraints.constrain(self.wish);
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, _: Point) -> bool {
        false
    }

    fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) {
        ctx.fill_rect(Rect::new(origin, self.size), self.leaf.color);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Marks have the numbers of their spots plus this.
const MARK: u32 = 1000;

/// Puts children into rectangles. Unlike a stack, it takes no input itself.
#[derive(Clone, PartialEq)]
struct Into(Vec<Rect>);

impl Layout for Into {
    type Cache = ();

    fn size(&self, offer: LayoutConstraints, _: &mut LayoutChildren<'_>, _: &mut ()) -> Size {
        Size::new(offer.max_width, offer.max_height)
    }

    fn place(&self, _: Rect, children: &mut LayoutChildren<'_>, _: &mut ()) {
        for (mut child, rect) in children.iter_mut().zip(&self.0) {
            child.place_in(*rect);
        }
    }

    fn is_same_as(&self, other: &Self) -> bool {
        self == other
    }
}

/// Something red over each rectangle.
fn marks(spots: &[(u32, Rect)]) -> impl View + Clone + use<> {
    let marks = spots.iter().map(|(id, rect)| {
        let mut mark = Leaf::new(id + MARK, rect.size.width, rect.size.height);
        mark.color = Color::rgba(255, 0, 0, 120);
        mark.key(*id)
    });
    let places = spots.iter().map(|(_, rect)| *rect).collect();
    Into(places).children(marks.collect::<Vec<_>>())
}

/// The values for which something was described.
#[derive(Clone, Default)]
struct Calls(Rc<RefCell<Vec<Vec<(u32, Rect)>>>>);

impl Calls {
    /// Mark the spots in a view.
    fn mark(&self, content: impl View + Clone) -> impl View + Clone {
        let calls = self.0.clone();
        content.overlay_preference::<Spots, _>(move |spots, _| {
            calls.borrow_mut().push(spots.clone());
            marks(spots)
        })
    }

    /// The number since the last time.
    fn take(&self) -> usize {
        self.0.take().len()
    }

    fn last_ids(&self) -> Vec<u32> {
        let calls = self.0.borrow();
        calls.last().unwrap().iter().map(|(id, _)| *id).collect()
    }
}

/// A part of the tree that is described from a state.
#[derive(Clone)]
struct Described<T: Clone + 'static> {
    state: State<T>,
    body: Rc<dyn Fn(T) -> Box<dyn View>>,
}

fn described<T: Clone + 'static, V: View>(
    state: &State<T>,
    body: impl Fn(T) -> V + 'static,
) -> Described<T> {
    Described {
        state: state.clone(),
        body: Rc::new(move |value| Box::new(body(value))),
    }
}

impl<T: Clone + 'static> View for Described<T> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            (view.body)(view.state.get())
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.state]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Keeps its pixels between frames and replaces only what is damaged.
struct Pixels {
    renderer: Rc<RefCell<CpuPaintRenderer>>,
    retained: bool,
}

impl PaintBackend for Pixels {
    fn supports_retained_display_lists(&self) -> bool {
        self.retained
    }

    fn resize(&mut self, size: Size, scale: u32) {
        self.renderer.borrow_mut().resize(size, scale);
    }

    fn render<'a>(
        &'a mut self,
        context: &PaintContext<'_>,
        _: Color,
        damage: Option<&[Rect]>,
        _: Option<&[DamageRect]>,
    ) -> Result<BackendFrame<'a>> {
        (self.renderer.borrow_mut()).execute_with_damage(context, damage);
        Ok(BackendFrame::External)
    }
}

struct Host {
    pipeline: RenderingPipeline,
    pixels: Rc<RefCell<CpuPaintRenderer>>,
}

impl Host {
    fn new(content: impl View + Clone) -> Self {
        Self::with_retained(content, true)
    }

    /// Show a view in a window. The first frame has to be right.
    fn with_retained(content: impl View + Clone, retained: bool) -> Self {
        let renderer = Rc::new(RefCell::new(CpuPaintRenderer::new(
            SIZE,
            1000,
            Color::WHITE,
        )));
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_paint_backend(Box::new(Pixels {
            renderer: renderer.clone(),
            retained,
        }));
        let content = content.alignment(Alignment::TopLeading);
        let window = Window::new("Test", content).decorated(false);
        let window = window.size(SIZE).background_color(Color::WHITE);
        let window = window.content_safe_area(SafeAreaEdges::NONE);
        pipeline.set_root(window.create_element());
        pipeline.resize(SIZE);
        pipeline.layout_initial();
        let mut host = Self {
            pipeline,
            pixels: renderer,
        };
        host.frame();
        host
    }

    /// One frame, and whether another is due although nothing moves.
    #[track_caller]
    fn frame(&mut self) -> Vec<u32> {
        self.pipeline.render_for_present().unwrap();
        assert!(!self.pipeline.has_dirty(), "a frame asked for another one");
        self.pixels.borrow().buffer().as_slice().to_vec()
    }

    /// One frame, which has to be as if everything was drawn anew.
    #[track_caller]
    fn right_frame(&mut self) {
        let frame = self.frame();
        self.expect_marks();
        self.pipeline.request_redraw();
        assert!(frame == self.frame(), "stale pixels");
    }

    /// Where each leaf is drawn, without those that are leaving.
    fn leaves(&self) -> BTreeMap<u32, Rect> {
        fn walk(
            element: &dyn Element,
            to_window: &dyn Fn(Rect) -> Rect,
            leaves: &mut BTreeMap<u32, Rect>,
        ) {
            if element.is_leaving() || !element.occupies_layout() {
                return;
            }
            let bounds = element.bounds();
            let object = element.render_object();
            let transform = object.and_then(|object| object.subtree_transform());
            if let Some(leaf) =
                object.and_then(|object| object.as_any().downcast_ref::<LeafObject>())
            {
                let old = leaves.insert(leaf.leaf.id, to_window(bounds));
                assert!(old.is_none(), "two leaves of the same number");
            }
            let to_window = move |rect: Rect| {
                let rect = transform.map_or(rect, |transform| transform.map_rect(rect));
                let origin =
                    Point::new(rect.left() + bounds.origin.x, rect.top() + bounds.origin.y);
                to_window(Rect::new(origin, rect.size))
            };
            for child in element.children() {
                walk(child.as_ref(), &to_window, leaves);
            }
        }
        let mut leaves = BTreeMap::new();
        let root = self.pipeline.element_tree().root().unwrap();
        walk(root, &|rect| rect, &mut leaves);
        leaves
    }

    /// Each spot has a mark at its place, and there are no others.
    #[track_caller]
    fn expect_marks(&self) {
        let mut leaves = self.leaves();
        let marks = leaves.split_off(&MARK);
        let ids: Vec<_> = marks.keys().map(|id| id - MARK).collect();
        assert_eq!(ids, leaves.keys().copied().collect::<Vec<_>>());
        for ((id, spot), mark) in leaves.iter().zip(marks.values()) {
            let edges = |rect: &Rect| [rect.left(), rect.top(), rect.right(), rect.bottom()];
            let off = (edges(spot).into_iter().zip(edges(mark))).map(|(a, b)| (a - b).abs());
            assert!(
                off.fold(0.0, f32::max) < 0.01,
                "spot {id} is at {spot:?}, its mark at {mark:?}"
            );
        }
    }

    fn advance(&mut self, milliseconds: u64) {
        (self.pipeline).advance_visual_animations(Duration::from_millis(milliseconds));
    }

    fn scroll(&mut self, delta_y: f32) {
        assert!(self.pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
            x: 20.0,
            y: 20.0,
            delta_x: 0.0,
            delta_y,
            phase: WheelPhase::Moved,
            source: ScrollSource::Trackpad,
        })));
    }

    fn pixel(&self, x: u32, y: u32) -> u32 {
        self.pixels.borrow().buffer().get_pixel(x, y).unwrap()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.pipeline.teardown();
    }
}

fn column(content: Vec<Box<dyn View>>) -> VStack<Vec<Box<dyn View>>> {
    VStack::new(content).alignment(Alignment::TopLeading)
}

#[test]
fn marks_are_in_the_first_frame() {
    for retained in [true, false] {
        let calls = Calls::default();
        let content = HStack::new((spot(1, 30.0, 20.0), spot(2, 50.0, 40.0))).padding(8.0);
        let mut host = Host::with_retained(calls.mark(content), retained);
        assert_eq!(calls.take(), 1);
        host.expect_marks();
        assert_eq!(host.leaves()[&2], Rect::from_xywh(38.0, 8.0, 50.0, 40.0));
        let shown = host.pixel(40, 10);
        assert_ne!(shown, Color::rgb(0, 0, 200).to_bgra());
        assert_ne!(shown, Color::WHITE.to_bgra());
        host.right_frame();
        assert_eq!(calls.take(), 0);
    }
}

#[test]
fn a_layout_below_the_reader_moves_the_marks_in_the_same_frame() {
    for retained in [true, false] {
        let calls = Calls::default();
        let (first, second) = (Leaf::new(1, 30.0, 20.0), Leaf::new(2, 50.0, 10.0));
        // The change settles at the frame, below the reader.
        let inside = VStack::new((first.spot(), second.spot())).frame(80.0, 90.0);
        let other = Leaf::new(3, 10.0, 10.0);
        let content = HStack::new((inside, other.spot()));
        let mut host = Host::with_retained(calls.mark(content), retained);
        host.frame();
        calls.take();
        let layouts = (second.layouts.get(), other.layouts.get());
        first.size.set(Size::new(40.0, 50.0));
        host.right_frame();
        assert_eq!(calls.take(), 1);
        assert_eq!((second.layouts.get(), other.layouts.get()), layouts);
        // Two changes in one frame.
        first.size.set(Size::new(20.0, 10.0));
        other.size.set(Size::new(12.0, 14.0));
        host.right_frame();
        assert_eq!(calls.take(), 1);
        // One that moves nothing.
        first.size.set(Size::new(20.0, 10.0));
        host.frame();
        assert_eq!(calls.take(), 0);
    }
}

#[test]
fn marks_follow_scrolling() {
    for retained in [true, false] {
        let calls = Calls::default();
        let rows = (0..12).map(|id| Box::new(spot(id, 60.0, 30.0)) as Box<dyn View>);
        let rows = ScrollView::new(column(rows.collect())).frame(180.0, 120.0);
        let mut host = Host::with_retained(calls.mark(rows.padding(5.0)), retained);
        host.frame();
        calls.take();
        for delta in [-7.0, -20.0, 12.0, -90.0] {
            let before = host.leaves()[&0];
            host.scroll(delta);
            host.right_frame();
            assert_eq!(host.leaves()[&0].top(), before.top() + delta);
            assert_eq!(calls.take(), 1);
        }
    }
}

#[test]
fn marks_follow_offsets_scales_and_turns_in_each_step() {
    for retained in [true, false] {
        let calls = Calls::default();
        let moved = state(0.0_f32);
        let content = described(&moved, move |by| {
            let animation = Animation::linear(Duration::from_millis(100));
            VStack::new((
                spot(1, 30.0, 20.0)
                    .offset(by, by / 2.0)
                    .animation(animation, by as i32),
                spot(2, 30.0, 20.0)
                    .scale_effect(1.0 + by / 40.0)
                    .animation(animation, by as i32),
                spot(3, 30.0, 20.0).rotation_effect(by),
            ))
            .padding(20.0)
        });
        let mut host = Host::with_retained(calls.mark(content), retained);
        host.frame();
        calls.take();
        moved.set(30.0);
        host.right_frame();
        let mut last = host.leaves()[&1].left();
        for _ in 0..5 {
            calls.take();
            host.advance(20);
            host.right_frame();
            assert_eq!(calls.take(), 1);
            let now = host.leaves()[&1].left();
            assert!(now > last);
            last = now;
        }
        assert_eq!(last, host.leaves()[&2].left() + 30.0 + 11.25);
        host.advance(20);
        host.right_frame();
        assert_eq!(calls.take(), 0);
    }
}

#[test]
fn marks_follow_views_that_glide_come_and_leave() {
    for retained in [true, false] {
        let calls = Calls::default();
        let order = state(vec![1_u32, 2, 3]);
        let content = described(&order, |order| {
            let rows = order.into_iter().map(|id| {
                spot(id, 40.0 + id as f32 * 10.0, 24.0)
                    .transition(Transition::opacity())
                    .key(id)
            });
            VStack::new(rows.collect::<Vec<_>>())
        });
        let mut host = Host::with_retained(calls.mark(content), retained);
        host.frame();
        calls.take();
        let animation = Animation::linear(Duration::from_millis(100));
        with_animation(animation, || order.set(vec![3, 1, 2]));
        host.right_frame();
        assert_eq!(host.leaves()[&3].top(), 48.0);
        for step in 1..=5 {
            host.advance(20);
            host.right_frame();
            assert!((host.leaves()[&3].top() - (48.0 - step as f32 * 9.6)).abs() < 0.01);
            assert!(calls.take() <= 2);
        }
        // One comes and one leaves.
        with_animation(animation, || order.set(vec![4, 3, 2]));
        host.right_frame();
        assert_eq!(calls.last_ids(), [4, 3, 2]);
        for _ in 0..6 {
            calls.take();
            host.advance(20);
            host.right_frame();
            assert!(calls.take() <= 1);
        }
        assert_eq!(host.leaves().len(), 6);
    }
}

#[test]
fn the_safe_area_and_the_size_of_the_window_count() {
    let seen: Rc<RefCell<Vec<GeometryProxy>>> = Rc::default();
    let calls = seen.clone();
    let leaf = Leaf::new(1, 30.0, 20.0);
    let content = leaf
        .spot()
        .safe_area_padding(SafeAreaEdges::ALL)
        .frame(f32::INFINITY, f32::INFINITY)
        .overlay_preference::<Spots, _>(move |spots, geometry| {
            calls.borrow_mut().push(geometry);
            marks(spots)
        });
    let mut host = Host::new(content);
    seen.take();
    let insets = EdgeInsets::new(10.0, 20.0, 0.0, 0.0);
    assert!(host.pipeline.set_safe_area_insets(insets));
    host.right_frame();
    let calls = seen.take();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].safe_area_insets(), insets);
    assert_eq!(calls[0].size(), SIZE);
    host.pipeline.resize(Size::new(150.0, 90.0));
    host.frame();
    host.expect_marks();
    assert_eq!(seen.take().last().unwrap().size(), Size::new(150.0, 90.0));
}

#[test]
fn what_is_shown_can_give_the_same_key() {
    // The marks of the inner reader give values as well. It does not get them,
    // and the one around it does.
    let (inner, outer) = (Calls::default(), Calls::default());
    let seen = inner.0.clone();
    let leaf = Leaf::new(1, 30.0, 20.0);
    let content = leaf.spot().overlay_preference::<Spots, _>(move |spots, _| {
        seen.borrow_mut().push(spots.clone());
        let rect = spots[0].1;
        spot(2, rect.size.width / 2.0, 10.0).offset(rect.left() + 5.0, 0.0)
    });
    let around = VStack::new((spot(3, 80.0, 10.0), content));
    let mut host = Host::new(outer.mark(around));
    host.expect_marks();
    assert_eq!((inner.take(), outer.last_ids()), (1, vec![3, 1, 2]));
    outer.take();
    leaf.size.set(Size::new(60.0, 40.0));
    host.right_frame();
    assert_eq!((inner.take(), outer.take()), (1, 1));
    assert_eq!(host.leaves()[&2].size.width, 30.0);
}

#[test]
fn a_change_in_what_is_shown_leaves_the_content_alone() {
    let leaf = Leaf::new(1, 100.0, 80.0);
    let shown = Leaf::new(7, 20.0, 20.0);
    let calls = Count::default();
    let (counted, inside) = (calls.clone(), shown.clone());
    let content = leaf.spot().overlay_preference::<Spots, _>(move |spots, _| {
        counted.set(counted.get() + 1);
        VStack::new((inside.clone(), Leaf::new(8, 10.0, 10.0))).offset(spots[0].1.left(), 0.0)
    });
    let mut host = Host::new(content);
    host.frame();
    let before = (leaf.layouts.get(), calls.get());
    shown.size.set(Size::new(50.0, 30.0));
    let frame = host.frame();
    assert_eq!(host.leaves()[&7].size, Size::new(50.0, 30.0));
    assert_eq!(host.leaves()[&8].top(), 30.0);
    assert_eq!((leaf.layouts.get(), calls.get()), before);
    host.pipeline.request_redraw();
    assert!(frame == host.frame(), "stale pixels");
}

#[test]
fn something_deep_inside_what_is_shown_is_laid_out_and_drawn() {
    for retained in [true, false] {
        // The outer views of the overlay stay as they are. Only a leaf changes.
        let leaf = Leaf::new(1, 60.0, 20.0);
        let around = Leaf::new(9, 10.0, 10.0);
        let content = VStack::new((leaf.spot(),)).frame(150.0, 100.0);
        let content = content.overlay_preference::<Spots, _>(|spots, _| {
            let mark = Leaf::new(8, 10.0, 6.0);
            let width = spots[0].1.size.width;
            let bar = Rectangle::new().fill(Color::RED).frame(width, 6.0);
            VStack::new((HStack::new((mark, bar)).spacing(0.0).padding(3.0),))
                .frame(140.0, 90.0)
                .content_alignment(Alignment::TopLeading)
        });
        let mut host = Host::with_retained(VStack::new((content, around)), retained);
        let bar = |host: &Host, x| host.pixel(x, 5) == Color::RED.to_bgra();
        let before = (host.leaves()[&8].right() + 58.0) as u32;
        assert!(bar(&host, before) && !bar(&host, before + 5));
        leaf.size.set(Size::new(90.0, 20.0));
        let frame = host.frame();
        assert!(bar(&host, before + 5));
        host.pipeline.request_redraw();
        assert!(frame == host.frame(), "stale pixels");
    }
}

#[test]
fn lazy_rows_come_and_go() {
    for retained in [true, false] {
        let calls = Calls::default();
        let rows = LazyVStack::new(100, 30.0, |index| {
            spot(index as u32, 50.0, 30.0).padding(0.0)
        })
        .cache_extent(0.0);
        let content = ScrollView::new(rows).frame(100.0, 90.0);
        let mut host = Host::with_retained(calls.mark(content), retained);
        host.expect_marks();
        assert_eq!(calls.last_ids()[0], 0);
        for _ in 0..12 {
            host.scroll(-33.0);
            host.right_frame();
        }
        // 396 pixels were scrolled.
        let ids = calls.last_ids();
        assert!(ids.contains(&13) && !ids.contains(&0) && !ids.contains(&30));
        assert!(ids.windows(2).all(|ids| ids[0] < ids[1]));
    }
}

#[test]
fn the_first_row_with_a_value_counts_when_only_scrolling_made_it() {
    let calls = Calls::default();
    let rows = LazyVStack::new(100, 30.0, |index| {
        (index == 20).then(|| spot(20, 50.0, 30.0))
    })
    .cache_extent(0.0);
    let content = ScrollView::new(rows).frame(100.0, 90.0);
    let mut host = Host::new(calls.mark(content));
    // Everything knows by now that there is no value.
    host.scroll(-1.0);
    host.frame();
    for _ in 0..11 {
        assert!(calls.last_ids().is_empty());
        host.scroll(-45.0);
        host.right_frame();
    }
    host.scroll(-45.0);
    host.right_frame();
    assert_eq!(calls.last_ids(), [20]);
}

#[test]
fn a_reader_in_a_row_that_scrolling_made_works_in_that_frame() {
    let rows = LazyVStack::new(100, 30.0, |index| {
        let row = HStack::new((
            Leaf::new(500 + index as u32, 10.0 + index as f32, 30.0),
            spot(index as u32, 20.0, 30.0),
        ));
        row.overlay_preference::<Spots, _>(|spots, _| marks(spots))
    })
    .cache_extent(0.0);
    let mut host = Host::new(ScrollView::new(rows).frame(180.0, 90.0));
    for _ in 0..8 {
        host.scroll(-47.0);
        host.frame();
        let leaves = host.leaves();
        let spots: Vec<_> = leaves.range(..500).collect();
        assert!(spots.len() >= 3);
        for (id, spot) in spots {
            assert_eq!(leaves[&(id + MARK)], *spot);
        }
    }
}

#[test]
fn the_nearest_value_replaces_and_places_are_added_in_order() {
    struct Name;
    impl PreferenceKey for Name {
        type Value = String;

        fn default_value() -> String {
            "none".into()
        }

        fn reduce(name: &mut String, next: String) {
            name.push('+');
            name.push_str(&next);
        }
    }
    fn read(content: impl View + Clone) -> String {
        let seen: Rc<RefCell<Vec<String>>> = Rc::default();
        let calls = seen.clone();
        let mut element = scarlet_ui_core::backend::ElementTree::new();
        let reader = content.on_preference_change::<Name>(move |name| {
            calls.borrow_mut().push(name.clone());
        });
        element.set_root(reader.create_element());
        element.layout(LayoutConstraints::loose(100.0, 100.0));
        element.layout(LayoutConstraints::loose(100.0, 100.0));
        assert_eq!(seen.borrow().len(), 1);
        seen.take().remove(0)
    }
    let named = |name: &str| Rectangle::new().preference::<Name>(name.into());
    let placed = |name: &'static str, content: AnyView| {
        content.anchor_preference::<Name>(Anchor::bounds(), move |_| name.into())
    };
    assert_eq!(read(Rectangle::new()), "none");
    assert_eq!(read(named("a")), "a");
    assert_eq!(read(HStack::new((named("a"), named("b")))), "a+b");
    let group = VStack::new((named("a"), named("b")));
    assert_eq!(read(group.clone().preference::<Name>("c".into())), "c");
    let nested = HStack::new((placed("c", AnyView::new(group)), named("d")));
    assert_eq!(read(nested), "c+a+b+d");
    // What another key gives is not in the way.
    assert_eq!(read(named("a").preference::<Spots>(Vec::new())), "a");
}

#[test]
fn a_place_can_be_a_part_of_a_view() {
    let seen = Calls::default();
    let half = Anchor::rect(|size| Rect::from_xywh(size.width / 2.0, 0.0, 4.0, size.height));
    let leaf = Leaf::new(1, 40.0, 10.0);
    let part = (leaf.clone()).anchor_preference::<Spots>(half, |rect| vec![(1, rect)]);
    let host = Host::new(seen.mark(part.padding(5.0)));
    let expected = Rect::from_xywh(25.0, 5.0, 4.0, 10.0);
    assert_eq!(host.leaves()[&(MARK + 1)], expected);
}

#[test]
fn what_disappears_leaves_nothing_behind() {
    for retained in [true, false] {
        let shown = state(true);
        let spot = described(&shown, |shown| shown.then(|| spot(1, 40.0, 20.0)));
        let content = spot.frame(100.0, 60.0);
        let content = content.overlay_preference::<Spots, _>(|spots, _| {
            let mut mark = Leaf::new(MARK + 1, 60.0, 30.0);
            mark.color = Color::RED;
            spots.first().map(|_| mark)
        });
        let mut host = Host::with_retained(content, retained);
        assert_eq!(host.pixel(50, 25), Color::RED.to_bgra());
        shown.set(false);
        let frame = host.frame();
        assert!(frame.iter().all(|pixel| *pixel == Color::WHITE.to_bgra()));
        shown.set(true);
        host.frame();
        assert_eq!(host.pixel(50, 25), Color::RED.to_bgra());
    }
}

#[test]
fn what_is_shown_has_the_environment_of_the_reader() {
    struct Shade;
    impl EnvironmentKey for Shade {
        type Value = u32;

        fn default_value() -> u32 {
            0
        }
    }
    let seen: Rc<RefCell<Vec<(u32, u32)>>> = Rc::default();
    let shade = state(3_u32);
    let calls = seen.clone();
    let content = described(&shade, move |shade| {
        let calls = calls.clone();
        let spot = Leaf::new(1, 10.0, 10.0);
        spot.anchor_preference::<Spots>(Anchor::bounds(), |rect| vec![(Shade::current(), rect)])
            .environment::<Shade>(9)
            .overlay_preference::<Spots, _>(move |spots, _| {
                calls.borrow_mut().push((Shade::current(), spots[0].0));
                Spacer::new()
            })
            .environment::<Shade>(shade)
    });
    let mut host = Host::new(content);
    shade.set(4);
    host.frame();
    assert_eq!(seen.take(), [(3, 9), (4, 9)]);
}

#[test]
fn an_action_runs_at_first_and_for_other_values() {
    let leaf = Leaf::new(1, 30.0, 20.0);
    let seen: Rc<RefCell<Vec<f32>>> = Rc::default();
    let width = state(0.0_f32);
    let (calls, set) = (seen.clone(), width.clone());
    let content = VStack::new((leaf.spot(), Leaf::new(2, 5.0, 5.0)));
    let content = content.on_preference_change::<Spots>(move |spots| {
        let new = spots[0].1.size.width;
        calls.borrow_mut().push(new);
        set.set(new);
    });
    let shown = described(&width, |width| Leaf::new(3, width, 5.0).key(width as u32));
    let content = VStack::new((content, shown));
    let mut host = Host {
        pixels: Host::new(Rectangle::new()).pixels.clone(),
        pipeline: RenderingPipeline::new(),
    };
    host.pipeline.set_root(
        Window::new("Test", content)
            .decorated(false)
            .size(SIZE)
            .create_element(),
    );
    host.pipeline.layout_initial();
    assert!(seen.borrow().is_empty());
    host.pipeline.render_for_present().unwrap();
    assert_eq!(seen.take(), [30.0]);
    // What it set is in the next frame, and then nothing is left to do.
    assert!(host.pipeline.has_dirty());
    host.frame();
    assert_eq!(host.leaves()[&3].size.width, 30.0);
    leaf.size.set(Size::new(50.0, 20.0));
    host.pipeline.render_for_present().unwrap();
    host.frame();
    assert_eq!(host.leaves()[&3].size.width, 50.0);
    host.pipeline.request_redraw();
    host.frame();
    assert_eq!(seen.take(), [50.0]);
}

#[test]
fn a_reader_in_something_new_is_right_at_once() {
    let on = state(false);
    let shown = described(&on, |on| {
        let content = Leaf::new(5, 80.0, 60.0);
        let content = content.anchor_preference::<Spots>(Anchor::bounds(), |rect| vec![(5, rect)]);
        content.overlay_preference::<Spots, _>(move |outer, _| {
            let rect = outer[0].1;
            on.then(|| {
                let row = HStack::new((Leaf::new(6, 11.0, 10.0), spot(7, 13.0, 10.0)));
                row.overlay_preference::<Spots, _>(|spots, _| marks(spots))
                    .offset(rect.left() + 3.0, 0.0)
            })
        })
    });
    let mut host = Host::new(shown);
    on.set(true);
    host.frame();
    let leaves = host.leaves();
    assert_eq!(leaves[&7], Rect::from_xywh(14.0, 0.0, 13.0, 10.0));
    assert_eq!(leaves[&(MARK + 7)], leaves[&7]);
}

#[test]
fn a_view_that_comes_in_has_its_mark_in_each_step() {
    let calls = Calls::default();
    let more = state(false);
    let content = described(&more, |more| {
        let extra = more.then(|| spot(1, 60.0, 30.0).transition(Transition::offset(0.0, -30.0)));
        VStack::new((extra, spot(2, 40.0, 20.0)))
    });
    let mut host = Host::new(calls.mark(content));
    calls.take();
    let animation = Animation::linear(Duration::from_millis(100));
    with_animation(animation, || more.set(true));
    host.right_frame();
    assert_eq!(host.leaves()[&2].top(), 0.0);
    for _ in 0..5 {
        host.advance(20);
        host.right_frame();
    }
    assert_eq!(host.leaves()[&2].top(), 30.0);
}

#[test]
fn what_is_shown_can_move_by_an_animation_of_its_own() {
    let leaf = Leaf::new(1, 20.0, 10.0);
    let content = HStack::new((leaf.clone(), spot(2, 20.0, 10.0)));
    let content = content.background_preference::<Spots, _>(|spots, _| {
        let left = spots[0].1.left();
        let animation = Animation::linear(Duration::from_millis(100));
        Leaf::new(9, 20.0, 10.0)
            .offset(left, 0.0)
            .animation(animation, left as i32)
    });
    let mut host = Host::new(content);
    assert_eq!(host.leaves()[&9].left(), 20.0);
    leaf.size.set(Size::new(60.0, 10.0));
    host.frame();
    assert_eq!(host.leaves()[&9].left(), 20.0);
    host.advance(50);
    host.frame();
    assert_eq!(host.leaves()[&9].left(), 40.0);
    host.advance(60);
    host.frame();
    assert_eq!(host.leaves()[&9].left(), 60.0);
}

#[test]
fn what_is_shown_is_laid_out_twice_at_most() {
    let leaf = Leaf::new(1, 60.0, 20.0);
    let around = state(());
    let probe = Leaf::new(8, 10.0, 6.0);
    let shown = probe.clone();
    let content = leaf
        .spot()
        .overlay_preference::<Spots, _>(move |spots, geometry| {
            let bar = Rectangle::new().frame(spots[0].1.size.width, 3.0);
            VStack::new((shown.clone().frame(geometry.size().width, 9.0), bar))
        });
    let mut host = Host::new(described(&around, move |()| content.clone()));
    host.frame();
    let count = |host: &mut Host| {
        let before = (leaf.layouts.get(), probe.layouts.get());
        host.frame();
        (
            leaf.layouts.get() - before.0,
            probe.layouts.get() - before.1,
        )
    };
    // The size of the reader and the value change together.
    leaf.size.set(Size::new(80.0, 30.0));
    let (content, shown) = count(&mut host);
    assert!(content <= 1 && shown <= 2, "{content} and {shown} layouts");
    // Described again with the same outcome.
    around.set(());
    assert_eq!(count(&mut host), (0, 0));
    host.pipeline.request_redraw();
    assert_eq!(count(&mut host), (0, 0));
}

#[test]
fn a_reader_takes_the_place_of_its_content() {
    struct Weight;
    impl LayoutValueKey for Weight {
        type Value = f32;

        fn default_value() -> f32 {
            0.0
        }
    }
    #[derive(Clone)]
    struct ByWeight;
    impl Layout for ByWeight {
        type Cache = ();

        fn size(&self, _: LayoutConstraints, _: &mut LayoutChildren<'_>, _: &mut ()) -> Size {
            Size::new(150.0, 40.0)
        }

        fn place(&self, _: Rect, children: &mut LayoutChildren<'_>, _: &mut ()) {
            for mut child in children.iter_mut() {
                let x = child.value::<Weight>();
                child.measure(LayoutConstraints::loose(50.0, 40.0));
                child.place(Point::new(x, 0.0));
            }
        }
    }
    let again = state(());
    let weighed = Leaf::new(1, 20.0, 10.0);
    let row = described(&again, move |()| {
        let read = |content: AnyView| {
            let above = content.overlay_preference::<Spots, _>(|spots, _| marks(spots));
            above.background_preference::<Spots, _>(|_, _| Leaf::new(4, 1.0, 1.0))
        };
        let spacer = read(AnyView::new(Spacer::new()));
        VStack::new((
            ByWeight.children((read(AnyView::new(
                weighed.spot().layout_value::<Weight>(70.0),
            )),)),
            HStack::new((spacer, Leaf::new(2, 30.0, 10.0))).frame(150.0, 20.0),
        ))
    });
    // The same with what is shown there and before.
    let mut host = Host::new(row);
    for _ in 0..2 {
        let leaves = host.leaves_of([1, 2]);
        assert_eq!((leaves[0].left(), leaves[1].left()), (70.0, 120.0));
        again.set(());
        host.frame();
        host.pipeline.resize(SIZE);
    }
}

impl Host {
    /// The first of each, where others can have the same number.
    fn leaves_of<const N: usize>(&self, ids: [u32; N]) -> [Rect; N] {
        fn find(element: &dyn Element, around: Point, id: u32) -> Option<Rect> {
            let bounds = element.bounds();
            let at = Point::new(around.x + bounds.origin.x, around.y + bounds.origin.y);
            let leaf = element
                .render_object()
                .and_then(|it| it.as_any().downcast_ref());
            if leaf.is_some_and(|it: &LeafObject| it.leaf.id == id) {
                return Some(Rect::new(at, bounds.size));
            }
            let mut children = element.children().iter();
            children.find_map(|child| find(child.as_ref(), at, id))
        }
        let root = self.pipeline.element_tree().root().unwrap();
        ids.map(|id| find(root, Point::ZERO, id).unwrap())
    }
}

#[test]
fn only_what_is_shown_takes_input_and_not_the_reader() {
    let clicks: Rc<RefCell<Vec<&str>>> = Rc::default();
    let click = |name: &'static str| {
        let clicks = clicks.clone();
        move || clicks.borrow_mut().push(name)
    };
    let (below, above) = (click("below"), click("above"));
    let content = Rectangle::new().frame(100.0, 80.0).on_click(below);
    let content = content
        .anchor_preference::<Spots>(Anchor::bounds(), |rect| vec![(1, rect)])
        .overlay_preference::<Spots, _>(move |spots, _| {
            let button = Rectangle::new().fill(Color::RED).frame(20.0, 20.0);
            button
                .on_click(above.clone())
                .offset(spots[0].1.right() - 20.0, 0.0)
        });
    let mut host = Host::new(content);
    for (x, y, expected) in [
        (90.0, 10.0, "above"),
        (90.0, 40.0, "below"),
        (5.0, 5.0, "below"),
    ] {
        for pressed in [true, false] {
            let button = MouseButton::Left;
            let event = if pressed {
                MouseEvent::ButtonPressed {
                    button,
                    x,
                    y,
                    click_count: 1,
                }
            } else {
                MouseEvent::ButtonReleased {
                    button,
                    x,
                    y,
                    click_count: 1,
                }
            };
            host.pipeline.handle_event(&Event::Mouse(event));
        }
        assert_eq!(clicks.take(), [expected]);
    }
}

/// Changes of many kinds in turn. Each frame has the marks at their places.
#[test]
fn many_changes_in_a_row_leave_nothing_out_of_place() {
    for seed in 1..=6_u32 {
        let mut random = seed.wrapping_mul(0x9E37_79B9);
        let mut next = move |below: u32| {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            random % below
        };
        let calls = Calls::default();
        let order = state((0..8_u32).collect::<Vec<_>>());
        let sizes: Vec<_> = (0..12).map(|id| Leaf::new(id, 40.0, 14.0)).collect();
        let moved = state(0.0_f32);
        let (rows, moving) = (sizes.clone(), moved.clone());
        let content = described(&order, move |order| {
            let rows = order.iter().map(|&id| {
                let spot = rows[id as usize].spot();
                let row = described(&moving, move |moved| {
                    let by = if id % 3 == 0 { moved } else { 0.0 };
                    spot.clone().offset(by, by / 4.0)
                });
                row.transition(Transition::opacity()).key(id)
            });
            VStack::new(rows.collect::<Vec<_>>()).spacing(3.0)
        });
        let content = ScrollView::new(content).frame(150.0, 100.0).padding(6.0);
        let mut host = Host::new(calls.mark(content));
        for _ in 0..60 {
            calls.take();
            let animation = Animation::linear(Duration::from_millis(60));
            for _ in 0..=next(2) {
                match next(6) {
                    0 => {
                        let size = Size::new(10.0 + next(80) as f32, 6.0 + next(20) as f32);
                        sizes[next(12) as usize].size.set(size);
                    }
                    1 => {
                        let mut new = order.get();
                        let id = next(12);
                        match new.iter().position(|it| *it == id) {
                            Some(at) => drop(new.remove(at)),
                            None => new.insert(next(new.len() as u32 + 1) as usize, id),
                        }
                        if next(2) == 0 {
                            with_animation(animation, || order.set(new));
                        } else {
                            order.set(new);
                        }
                    }
                    2 => {
                        let mut new = order.get();
                        new.reverse();
                        with_animation(animation, || order.set(new));
                    }
                    3 => {
                        let delta = next(50) as f32 - 25.0;
                        host.pipeline.handle_event(&Event::Mouse(MouseEvent::Wheel {
                            x: 20.0,
                            y: 20.0,
                            delta_x: 0.0,
                            delta_y: delta,
                            phase: WheelPhase::Moved,
                            source: ScrollSource::Trackpad,
                        }));
                    }
                    4 => moved.set(next(40) as f32),
                    _ => host.advance(16),
                }
            }
            host.frame();
            host.expect_marks();
            assert!(calls.take() <= 1);
        }
    }
}

#[test]
fn scrolling_stays_with_the_content_when_marks_have_keys() {
    let keyed_rows = |first: Leaf| {
        let first = AnyView::new(first.key(0_u32));
        let rows = (1..12).map(|id| AnyView::new(spot(id, 60.0, 30.0).key(id)));
        AnyView::new(VStack::new(
            std::iter::once(first).chain(rows).collect::<Vec<_>>(),
        ))
    };
    let below = |content: AnyView| {
        AnyView::new(content.background_preference::<Spots, _>(|spots, _| marks(spots)))
    };
    // A reader around all rows, or one around the key of each.
    let around_all = |first: Leaf| below(keyed_rows(first));
    let around_each = |first: Leaf| {
        let first = below(AnyView::new(first.key(0_u32)));
        let rows = (1..12).map(|id| below(AnyView::new(spot(id, 60.0, 30.0).key(id))));
        AnyView::new(VStack::new(
            std::iter::once(first).chain(rows).collect::<Vec<_>>(),
        ))
    };
    let contents: [&dyn Fn(Leaf) -> AnyView; 3] = [&keyed_rows, &around_all, &around_each];
    for content in contents {
        let first = Leaf::new(100, 50.0, 60.0);
        let content = content(first.clone());
        let mut host = Host::new(ScrollView::new(content).frame(180.0, 100.0));
        host.scroll(-95.0);
        host.frame();
        let before = host.leaves()[&2];
        assert_eq!(before.top(), -5.0);
        // Something above what is seen grows.
        first.size.set(Size::new(50.0, 100.0));
        host.frame();
        assert_eq!(host.leaves()[&2], before);
    }
}

#[test]
fn views_that_are_made_in_a_layout_count_at_once() {
    for retained in [true, false] {
        let count = state(0_u32);
        let inner = count.clone();
        let content = GeometryReader::new(move |_| {
            described(&inner, |count| {
                let spot = (count > 0).then(|| spot(1, 40.0, 20.0));
                VStack::new((Leaf::new(50, 10.0, 5.0 + count as f32), spot))
            })
        });
        let content = VStack::new((content,)).frame(150.0, 100.0);
        let content = content.overlay_preference::<Spots, _>(|spots, _| {
            let spots = spots.clone();
            GeometryReader::new(move |_| marks(&spots))
        });
        let mut host = Host::with_retained(content, retained);
        for new in [1, 2, 0, 5] {
            count.set(new);
            host.pipeline.render_for_present().unwrap();
            let leaves = host.leaves();
            assert_eq!(leaves.contains_key(&1), new > 0);
            assert_eq!(leaves.get(&1), leaves.get(&(MARK + 1)));
            // A geometry reader asks for one more frame, also without this.
            let frame = host.frame();
            host.pipeline.request_redraw();
            assert!(frame == host.frame(), "stale pixels");
        }
    }
}

#[test]
fn a_reader_in_a_sheet_works_and_the_window_does_not_get_its_values() {
    let open = state(false);
    let leaf = Leaf::new(1, 30.0, 20.0);
    let (inside, outside) = (Calls::default(), Calls::default());
    let (calls, shown) = (inside.clone(), leaf.clone());
    let content = Leaf::new(5, 60.0, 60.0).sheet(open.clone(), move || {
        AnyView::new(calls.mark(shown.spot().padding(10.0)))
    });
    let mut host = Host::new(outside.mark(content));
    open.set(true);
    for _ in 0..40 {
        host.frame();
        let leaves = host.leaves();
        assert!(leaves.contains_key(&1));
        assert_eq!(leaves.get(&1), leaves.get(&(MARK + 1)));
        host.advance(20);
    }
    leaf.size.set(Size::new(50.0, 40.0));
    host.frame();
    let leaves = host.leaves();
    assert_eq!(leaves[&1].size, Size::new(50.0, 40.0));
    assert_eq!(leaves[&1], leaves[&(MARK + 1)]);
    assert!(outside.last_ids().is_empty());
}

#[test]
fn marks_follow_headers_that_stay_in_view() {
    for retained in [true, false] {
        let calls = Calls::default();
        let rows = LazyVStack::new(40, 30.0, |index| spot(index as u32, 50.0, 30.0))
            .section_headers([0, 4, 9], 20.0, |section| {
                spot(100 + section as u32, 80.0, 20.0)
            });
        let content = ScrollView::new(rows).frame(120.0, 90.0);
        let mut host = Host::with_retained(calls.mark(content), retained);
        host.expect_marks();
        for delta in [-15.0, -70.0, -40.0, 25.0, -120.0] {
            host.scroll(delta);
            host.right_frame();
        }
    }
}

#[test]
fn a_transition_around_a_reader_takes_what_is_shown_along() {
    let shown = state(true);
    let content = described(&shown, |shown| {
        let read = spot(1, 50.0, 30.0).overlay_preference::<Spots, _>(|spots, _| {
            let mut mark = Leaf::new(MARK + 1, 50.0, 30.0);
            mark.color = Color::RED;
            spots.first().map(|_| mark)
        });
        VStack::new((shown.then(|| read.transition(Transition::opacity())),))
    });
    let mut host = Host::new(content);
    assert_eq!(host.pixel(25, 15), Color::RED.to_bgra());
    let animation = Animation::linear(Duration::from_millis(100));
    with_animation(animation, || shown.set(false));
    host.frame();
    host.advance(50);
    let half = {
        host.frame();
        host.pixel(25, 15)
    };
    assert_ne!(half, Color::RED.to_bgra());
    assert_ne!(half, Color::WHITE.to_bgra());
    host.advance(60);
    let frame = host.frame();
    assert!(frame.iter().all(|pixel| *pixel == Color::WHITE.to_bgra()));
}

/// Where a part of the view is for the one around it, whenever that changes.
fn place_of(content: impl View + Clone, anchor: Anchor) -> (Host, Rc<Cell<Option<Rect>>>) {
    struct Place;
    impl PreferenceKey for Place {
        type Value = Option<Rect>;
        fn default_value() -> Self::Value {
            None
        }
        fn reduce(place: &mut Self::Value, next: Self::Value) {
            *place = place.or(next);
        }
    }
    let seen = Rc::new(Cell::new(None));
    let tell = seen.clone();
    let content = (content.anchor_preference::<Place>(anchor, Some).padding(5.0))
        .on_preference_change::<Place>(move |place| tell.set(*place));
    (Host::new(content), seen)
}

fn press(host: &mut Host, x: f32, y: f32) {
    let button = MouseButton::Left;
    let click_count = 1;
    for event in [
        MouseEvent::ButtonPressed { button, x, y, click_count },
        MouseEvent::ButtonReleased { button, x, y, click_count },
    ] {
        host.pipeline.handle_event(&Event::Mouse(event));
    }
    host.frame();
    host.frame();
}

fn width(text: &str) -> f32 {
    scarlet_ui_core::graphics::measure_text_sized(text, 16.0).0 as f32
}

#[track_caller]
fn expect_near(actual: f32, expected: f32) {
    assert!((actual - expected).abs() < 1.5, "{actual} instead of {expected}");
}

#[test]
fn a_place_can_be_some_letters_of_a_text() {
    let text = "one two\nthree";
    let of = |bytes| {
        // The text is not the view itself, and something else comes first.
        let view = HStack::new((Rectangle::new().frame(7.0, 3.0), Text::new(text).font_size(16.0)));
        let view = view.spacing(0.0).alignment(Alignment::TopLeading);
        place_of(view, Anchor::text(bytes)).1.get().unwrap()
    };
    let two = of(4..7);
    expect_near(two.left(), 12.0 + width("one "));
    expect_near(two.size.width, width("two"));
    expect_near(two.top(), 5.0);
    let three = of(8..13);
    expect_near(three.left(), 12.0);
    expect_near(three.size.width, width("three"));
    expect_near(three.top(), two.bottom());
    // Several lines are one rectangle. The line break alone is not a part.
    let both = of(4..10);
    expect_near(both.left(), 12.0);
    expect_near(both.right(), two.right());
    expect_near(both.bottom(), three.bottom());
    assert_eq!(of(7..13), three);
    // A place between letters, and one that is behind the text.
    assert_eq!((of(4..4).left(), of(4..4).size.width), (two.left(), 0.0));
    assert_eq!((of(90..99).left(), of(90..99).size.width), (three.right(), 0.0));
}

#[test]
fn letters_have_a_place_in_every_kind_of_text() {
    let text = || state(String::from("one two"));
    let rich = place_of(RichText::new("one two").font_size(16.0), Anchor::text(4..7));
    expect_near(rich.1.get().unwrap().left(), 5.0 + width("one "));
    let all = |view: AnyView, bytes| place_of(view, Anchor::text(bytes)).1.get().unwrap();
    let field = || TextField::new(text()).font_size(16.0).frame_width(150.0);
    let start = all(AnyView::new(field()), 0..0).left();
    let two = all(AnyView::new(field()), 4..7);
    expect_near(two.left() - start, width("one "));
    expect_near(two.size.width, width("two"));
    let view = || TextView::new(text(), state(TextSelection::default())).font_size(16.0).frame(150.0, 80.0);
    let start = all(AnyView::new(view()), 0..0).left();
    let two = all(AnyView::new(view()), 4..7);
    expect_near(two.left() - start, width("one "));
    // The dots of a secure field stand for letters, not for bytes.
    let secure = |bytes| {
        let field = TextField::new(state(String::from("ééé"))).secure(true);
        all(AnyView::new(field.frame_width(150.0)), bytes)
    };
    expect_near(secure(0..2).size.width, secure(0..6).size.width / 3.0);
}

#[test]
fn a_mark_follows_the_caret_while_there_is_one() {
    let text = state(String::from("one two"));
    let field = TextField::new(text.clone()).font_size(16.0).frame_width(150.0);
    let (mut host, caret) = place_of(field, Anchor::caret());
    assert_eq!(caret.get(), None, "nothing has the focus");
    press(&mut host, 140.0, 15.0);
    let end = caret.get().unwrap();
    press(&mut host, 7.0, 15.0);
    let start = caret.get().unwrap();
    expect_near(end.left() - start.left(), width("one two"));
    assert_eq!(start.top(), end.top());
}
