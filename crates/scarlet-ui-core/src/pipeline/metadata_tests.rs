//! Invalidation regressions on the production frame path, without a GPU.
use super::*;
use crate::element::{
    ComponentElement, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::event::{Event, MouseButton, MouseEvent};
use crate::prelude::*;
use crate::state::{State, generate_state_id};
use core::any::Any;

struct Commands;
impl PaintBackend for Commands {
    fn supports_retained_display_lists(&self) -> bool {
        true
    }
    fn resize(&mut self, _: Size, _: u32) {}
    fn render<'a>(
        &'a mut self,
        _: &PaintContext<'_>,
        _: Color,
        _: Option<&[Rect]>,
        _: Option<&[crate::compositor::DamageRect]>,
    ) -> crate::error::Result<BackendFrame<'a>> {
        Ok(BackendFrame::External)
    }
}
fn pipeline(view: impl View + Clone + 'static) -> RenderingPipeline {
    let mut p = RenderingPipeline::new();
    p.set_root(
        Window::new("Metadata", view)
            .decorated(false)
            .shadow(false)
            .size(Size::new(240., 160.))
            .create_element(),
    );
    p.set_paint_backend(Box::new(Commands));
    p.layout_initial();
    p.render_for_present().unwrap();
    p
}
fn find_id(element: &dyn Element, matches: &dyn Fn(&dyn Element) -> bool) -> Option<ElementId> {
    if matches(element) {
        return Some(element.id());
    }
    element
        .children()
        .iter()
        .find_map(|child| find_id(child.as_ref(), matches))
}
#[test]
fn slider_motion_and_noop_rebuild_do_not_rescan_focus_popups_or_sibling_metadata() {
    let value = State::new(generate_state_id(), 0.5);
    // The broad component subscription deliberately rebuilds the declaration
    // too, like WidgetFactory. Only the slider's actual paint work is dirty.
    let mut p = RenderingPipeline::new();
    p.set_root(Box::new(ComponentElement::new_with_builder(
        Slider::new(value.clone()),
        |slider| {
            let tile = Divider::new().frame(200., 2.);
            let row = VStack::new((
                tile.clone(),
                tile.clone(),
                tile.clone(),
                tile.clone(),
                tile.clone(),
                tile.clone(),
                tile.clone(),
                tile,
            ));
            Box::new(
                Window::new(
                    "Broad subscription",
                    VStack::new((
                        slider.clone().frame(200., 20.),
                        VStack::new((
                            row.clone(),
                            row.clone(),
                            row.clone(),
                            row.clone(),
                            row.clone(),
                        )),
                    )),
                )
                .decorated(false)
                .shadow(false)
                .size(Size::new(240., 160.)),
            )
        },
    )));
    p.set_paint_backend(Box::new(Commands));
    p.layout_initial();
    p.render_for_present().unwrap();
    let slider = find_id(p.element_tree.root().unwrap(), &|e| {
        e.render_object()
            .is_some_and(|r| r.as_any().is::<crate::views::SliderRenderObject>())
    })
    .unwrap();
    let path = p.element_tree.find_path_ids(slider).unwrap();
    let (_, origin) = p
        .element_tree
        .element_and_absolute_origin_for_path(&path)
        .unwrap();
    let mouse = |x| {
        Event::Mouse(MouseEvent::Moved {
            x: origin.x + x,
            y: origin.y + 10.0,
        })
    };
    p.handle_event(&Event::Mouse(MouseEvent::ButtonPressed {
        button: MouseButton::Left,
        x: origin.x + 60.0,
        y: origin.y + 10.0,
        click_count: 1,
    }));
    p.render_for_present().unwrap();
    // Reconcile the newly acquired focus once, then every motion is pure paint.
    for x in [70.0, 90.0, 110.0, 130.0] {
        p.reset_paint_test_counters();
        p.retained_paint.sync_visits = 0;
        p.retained_paint.indexed_syncs = 0;
        p.handle_event(&mouse(x));
        p.render_for_present().unwrap();
        assert_eq!(p.paint_test_counters.focus_reconciliations, 0);
        assert_eq!(p.paint_test_counters.popup_viewport_syncs, 0);
        assert_eq!(p.retained_paint.indexed_syncs, 0);
        assert!(p.retained_paint.sync_visits <= path.len());
        assert!(
            p.scene_metadata.visits <= 2,
            "paint must query only the slider, not its 40 siblings: {}",
            p.scene_metadata.visits
        );
    }
    p.reset_paint_test_counters();
    value.set(value.get());
    assert!(matches!(
        p.render_for_present().unwrap(),
        PresentedFrame::Idle
    ));
    assert_eq!(p.paint_test_counters.focus_reconciliations, 0);
    assert_eq!(p.paint_test_counters.popup_viewport_syncs, 0);
    assert_eq!(p.scene_metadata.visits, 0);
    // The dense-paint fallback may refresh every cached fact, but that does
    // not make unchanged topology/focus/popup state dirty.
    fn collect(element: &dyn Element, ids: &mut Vec<ElementId>) {
        ids.push(element.id());
        for child in element.children() {
            collect(child.as_ref(), ids);
        }
    }
    let mut ids = Vec::new();
    collect(p.element_tree.root().unwrap(), &mut ids);
    assert!(ids.len() > 64);
    for id in ids {
        p.pipeline_owner.mark_needs_paint(id);
    }
    p.reset_paint_test_counters();
    p.render_for_present().unwrap();
    assert_eq!(p.paint_test_counters.focus_reconciliations, 0);
    assert_eq!(p.paint_test_counters.popup_viewport_syncs, 0);
    p.teardown();
}

#[test]
fn only_a_request_for_the_focus_looks_for_its_control() {
    let focus = FocusState::new();
    let text = State::new(generate_state_id(), String::new());
    let field = || TextField::new(text.clone()).frame(200., 30.);
    let other = Rectangle::new()
        .frame(200., 30.)
        .focusable(State::new(generate_state_id(), false));
    let press = |p: &mut RenderingPipeline, y| {
        for event in [
            MouseEvent::ButtonPressed {
                button: MouseButton::Left,
                x: 120.,
                y,
                click_count: 1,
            },
            MouseEvent::ButtonReleased {
                button: MouseButton::Left,
                x: 120.,
                y,
                click_count: 1,
            },
        ] {
            p.handle_event(&Event::Mouse(event));
            p.render_for_present().unwrap();
        }
    };
    let touch = |p: &mut RenderingPipeline, phase| {
        use crate::event::{TouchChange, TouchFrame};
        let change = TouchChange::new(0, 1, 1, 1, phase, 120., 45., None, None);
        p.handle_event(&Event::TouchFrame(TouchFrame::new(0, 1, 1, vec![change])));
    };
    use crate::event::TouchPhase::{Down, Up};

    // Without `focused`, nothing new runs and nothing is allocated.
    let mut p = pipeline(VStack::new((field(), other.clone())).spacing(0.));
    let mut idle = 0;
    for _ in 0..2 {
        press(&mut p, 15.);
        p.handle_event(&Event::Keyboard(crate::event::KeyEvent::Char { c: 'x' }));
        p.render_for_present().unwrap();
        press(&mut p, 45.);
        touch(&mut p, Down);
        touch(&mut p, Up);
        idle = crate::testing::alloc_counter::measure_allocations(|| {
            p.render_for_present().unwrap();
        })
        .allocations;
    }
    assert_eq!(p.event_dispatcher.mark_walks(), 0);
    assert_eq!(p.scene_metadata.focus_marks().total, 0);
    p.teardown();

    // With it, a request is dealt with once, and one that stays leaves no trace.
    let once = other.initial_focus();
    let marked = field().focused(focus.on(1));
    let mut p = pipeline(VStack::new((marked, once)).spacing(0.));
    assert_eq!(p.event_dispatcher.mark_walks(), 1);
    assert_eq!(p.scene_metadata.focus_marks().total, 2);
    assert_eq!(p.scene_metadata.focus_marks().requests, 0);
    focus.set(1);
    for _ in 0..3 {
        p.render_for_present().unwrap();
    }
    assert!(p.focused_text_input_state().is_some());
    assert_eq!(p.event_dispatcher.mark_walks(), 2);
    assert_eq!(p.scene_metadata.focus_marks().requests, 0);
    press(&mut p, 45.);
    p.render_for_present().unwrap();
    assert_eq!(focus.get(), None);
    assert_eq!(p.event_dispatcher.mark_walks(), 2);
    let work = crate::testing::alloc_counter::measure_allocations(|| {
        p.render_for_present().unwrap();
    });
    assert_eq!(work.allocations, idle);
    p.teardown();
}

#[derive(Clone)]
struct Material(State<[bool; 3]>);
impl View for Material {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::new(
            self.clone(),
            MaterialObject(self.0.clone()),
        ))
    }
    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        (previous.as_any().downcast_ref::<Self>())
            .is_some_and(|previous| self.0.id() == previous.0.id())
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}
struct MaterialObject(State<[bool; 3]>);
impl ElementRenderObject for MaterialObject {
    fn layout(&mut self, _: LayoutConstraints) -> Size {
        Size::new(40., 40.)
    }
    fn size(&self) -> Size {
        Size::new(40., 40.)
    }
    fn render(&mut self) {}
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn depends_only_on_children(&self) -> bool {
        true
    }
    fn reads_backdrop(&self) -> bool {
        self.0.get()[0]
    }
    fn emits_paint_extension(&self) -> bool {
        self.0.get()[1]
    }
    fn has_opacity_scope(&self) -> bool {
        self.0.get()[2]
    }
    fn subtree_opacity(&self) -> f32 {
        if self.0.get()[2] { 0.5 } else { 1. }
    }
    fn update(&mut self, _: &dyn View) -> UpdateResult {
        UpdateResult::NoChange
    }
    fn paint(&self, ctx: &mut PaintContext, origin: Point) -> bool {
        let rect = Rect::new(origin, self.size());
        ctx.fill_rect(rect, Color::RED);
        if self.reads_backdrop() {
            ctx.backdrop_filter_rounded_rect(rect, 4., 2., Color::CLEAR);
        }
        if self.emits_paint_extension() {
            ctx.draw_extension(rect, alloc::sync::Arc::new(1u32));
        }
        true
    }
}
#[test]
fn paint_only_dependency_changes_keep_other_readers_and_remove_the_last_reader() {
    let a = State::new(generate_state_id(), [false; 3]);
    let b = State::new(generate_state_id(), [false; 3]);
    let mut p = pipeline(HStack::new((Material(a.clone()), Material(b.clone()))));
    let a_id = find_id(p.element_tree.root().unwrap(), &|e| {
        e.render_object()
            .and_then(|r| r.as_any().downcast_ref::<MaterialObject>())
            .is_some_and(|r| r.0.id() == a.id())
    })
    .unwrap();
    let b_id = find_id(p.element_tree.root().unwrap(), &|e| {
        e.render_object()
            .and_then(|r| r.as_any().downcast_ref::<MaterialObject>())
            .is_some_and(|r| r.0.id() == b.id())
    })
    .unwrap();
    for flags in [
        [true, false, false],
        [false, true, false],
        [false, false, true],
        [true; 3],
        [false; 3],
    ] {
        a.set(flags);
        p.pipeline_owner.mark_needs_self_paint(a_id);
        p.render_for_present().unwrap();
        assert_eq!(
            (
                p.scene_reads_backdrop,
                p.scene_has_extensions,
                p.scene_has_opacity
            ),
            (flags[0], flags[1], flags[2])
        );
    }
    a.set([true; 3]);
    b.set([true; 3]);
    p.pipeline_owner.mark_needs_self_paint(a_id);
    p.pipeline_owner.mark_needs_self_paint(b_id);
    p.render_for_present().unwrap();
    a.set([false; 3]);
    p.pipeline_owner.mark_needs_self_paint(a_id);
    p.render_for_present().unwrap();
    assert_eq!(
        p.scene_metadata.dependencies(),
        (true, true, true),
        "the unchanged sibling still contributes all three flags"
    );
    b.set([true, true, false]);
    // Opacity/presentation changes may notify composition without a paint ID.
    p.pipeline_owner.mark_needs_composite(b_id);
    p.render_for_present().unwrap();
    assert_eq!(p.scene_metadata.dependencies(), (true, true, false));
    b.set([false; 3]);
    p.pipeline_owner.mark_needs_self_paint(b_id);
    p.render_for_present().unwrap();
    assert_eq!(p.scene_metadata.dependencies(), (false, false, false));
    p.teardown();
}

#[derive(Clone)]
struct Page {
    show: State<bool>,
    flags: State<[bool; 3]>,
    text: State<String>,
}
impl View for Page {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |v| {
            if v.show.get() {
                Box::new(VStack::new((
                    Material(v.flags.clone()),
                    TextField::new(v.text.clone()).autofocus(true),
                )))
            } else {
                Box::new(Rectangle::new())
            }
        }))
    }
    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        vec![&self.show]
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}
#[test]
fn structural_rebuild_adopts_autofocus_and_removes_retired_dependency_flags() {
    let show = State::new(generate_state_id(), false);
    let mut p = pipeline(Page {
        show: show.clone(),
        flags: State::new(generate_state_id(), [true; 3]),
        text: State::new(generate_state_id(), String::from("focus")),
    });
    assert!(p.focused_text_input_state().is_none());
    show.set(true);
    p.render_for_present().unwrap();
    assert!(p.focused_text_input_state().is_some());
    assert_eq!(p.scene_metadata.dependencies(), (true, true, true));
    show.set(false);
    p.render_for_present().unwrap();
    assert!(p.focused_text_input_state().is_none());
    assert_eq!(p.scene_metadata.dependencies(), (false, false, false));
    p.teardown();
}

/// Counts how often its paint is prepared.
#[derive(Clone)]
struct Prepared(alloc::rc::Rc<core::cell::Cell<u32>>);
impl View for Prepared {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::new(
            self.clone(),
            PreparedObject(self.0.clone()),
        ))
    }
    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        (previous.as_any().downcast_ref::<Self>())
            .is_some_and(|previous| alloc::rc::Rc::ptr_eq(&self.0, &previous.0))
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}
struct PreparedObject(alloc::rc::Rc<core::cell::Cell<u32>>);
impl ElementRenderObject for PreparedObject {
    fn layout(&mut self, _: LayoutConstraints) -> Size {
        Size::new(10., 10.)
    }
    fn size(&self) -> Size {
        Size::new(10., 10.)
    }
    fn render(&mut self) {}
    fn depends_only_on_children(&self) -> bool {
        true
    }
    fn prepare_paint(&mut self) {
        self.0.set(self.0.get() + 1);
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[derive(Clone)]
struct Lines {
    shown: State<Vec<usize>>,
    prepared: Vec<Prepared>,
}
impl View for Lines {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            let lines = view.shown.get().into_iter();
            Box::new(VStack::new(
                lines
                    .map(|line| view.prepared[line].clone().key(line))
                    .collect::<Vec<_>>(),
            ))
        }))
    }
    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        vec![&self.shown]
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[test]
fn a_layout_prepares_only_what_it_reached_and_what_asked_for_paint() {
    let shown = State::new(generate_state_id(), vec![1, 2, 3]);
    let prepared: Vec<_> = (0..4).map(|_| Prepared(Default::default())).collect();
    let mut p = pipeline(ScrollView::new(Lines {
        shown: shown.clone(),
        prepared: prepared.clone(),
    }));
    p.render_for_present().unwrap();
    let asking = find_id(p.element_tree.root().unwrap(), &|element| {
        element
            .render_object()
            .and_then(|object| object.as_any().downcast_ref::<PreparedObject>())
            .is_some_and(|object| alloc::rc::Rc::ptr_eq(&object.0, &prepared[2].0))
    })
    .unwrap();
    let counts = |p: &mut RenderingPipeline| {
        prepared.iter().for_each(|line| line.0.set(0));
        p.render_for_present().unwrap();
        prepared.iter().map(|line| line.0.get()).collect::<Vec<_>>()
    };
    // Only a layout after the first one can be passed over.
    for lines in [vec![0, 1, 2, 3], vec![1, 2, 3]] {
        shown.set(lines);
        p.render_for_present().unwrap();
    }
    shown.set(vec![0, 1, 2, 3]);
    p.pipeline_owner.mark_needs_self_paint(asking);
    assert_eq!(counts(&mut p), [1, 0, 1, 0]);
    // Asked for as a whole, all of it is prepared again.
    shown.set(vec![1, 2, 3]);
    let root = p.element_tree.root().unwrap().id();
    p.pipeline_owner.mark_needs_paint(root);
    assert_eq!(counts(&mut p), [0, 1, 1, 1]);
    p.teardown();
}

#[derive(Clone)]
struct Choice {
    show: State<bool>,
    index: State<usize>,
}
impl View for Choice {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            if view.show.get() {
                let options = vec!["one".into(), "two".into()];
                Box::new(Select::new(options, view.index.clone()))
            } else {
                Box::new(Rectangle::new())
            }
        }))
    }
    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        vec![&self.show]
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[test]
fn a_select_that_appears_later_learns_where_its_popup_fits() {
    let show = State::new(generate_state_id(), false);
    let mut p = pipeline(Choice {
        show: show.clone(),
        index: State::new(generate_state_id(), 0),
    });
    p.render_for_present().unwrap();
    show.set(true);
    p.render_for_present().unwrap();
    let is_select = |element: &dyn Element| {
        element
            .render_object()
            .and_then(|object| object.as_any().downcast_ref())
            .is_some_and(|select: &crate::views::SelectRenderObject| {
                select.popup_viewport().is_some()
            })
    };
    assert!(find_id(p.element_tree.root().unwrap(), &is_select).is_some());
    p.teardown();
}

#[derive(Clone)]
struct Materials {
    shown: State<Vec<usize>>,
    materials: Vec<State<[bool; 3]>>,
}
impl View for Materials {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            let shown = view.shown.get().into_iter();
            Box::new(VStack::new(
                shown
                    .map(|index| Material(view.materials[index].clone()).key(index))
                    .collect::<Vec<_>>(),
            ))
        }))
    }
    fn listenables(&self) -> Vec<&dyn crate::state::Listenable> {
        vec![&self.shown]
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[test]
fn a_child_that_repaints_is_looked_at_while_its_siblings_change() {
    let shown = State::new(generate_state_id(), vec![1, 2]);
    let materials: Vec<_> = (0..3)
        .map(|_| State::new(generate_state_id(), [false; 3]))
        .collect();
    let mut p = pipeline(Materials {
        shown: shown.clone(),
        materials: materials.clone(),
    });
    let asking = find_id(p.element_tree.root().unwrap(), &|element| {
        element
            .render_object()
            .and_then(|object| object.as_any().downcast_ref::<MaterialObject>())
            .is_some_and(|object| object.0.id() == materials[2].id())
    })
    .unwrap();
    for (lines, flags) in [
        (vec![0, 1, 2], [false; 3]),
        (vec![1, 2], [true, false, true]),
        (vec![0, 1, 2], [false, true, false]),
        (vec![1], [false; 3]),
    ] {
        materials[2].set(flags);
        p.pipeline_owner.mark_needs_self_paint(asking);
        shown.set(lines);
        p.render_for_present().unwrap();
        assert_eq!(p.scene_metadata.dependencies(), flags.into());
    }
    p.teardown();
}
