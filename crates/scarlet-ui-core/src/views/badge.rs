//! Small marks that say that something is new, or how much of it.

use crate::color::{AdaptiveColor, Color, SystemColor};
use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{EdgeInsets, Point, Rect, Size};
use crate::graphics::measure_text_sized;
use crate::renderer::PaintContext;
use crate::state::Listenable;
use crate::view::View;
use crate::views::style;
use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::any::Any;

const FONT_SIZE: f32 = 11.0;
const HEIGHT: f32 = 16.0;
const PADDING: f32 = 4.5;
const DOT: f32 = 8.0;
/// More than the width of `99+`.
const LARGEST: f32 = 34.0;
/// Between a label and the badge after it.
pub(crate) const GAP: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    None,
    Dot,
    Count(u64),
}

/// A count or a dot on a tab, a navigation link or any other view.
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let unread = 3;
/// let inbox = IconView::new(Icon::Home).badge(unread);
/// let inbox = IconView::new(Icon::Home)
///     .badge(Badge::count(unread).label(format!("{unread} unread messages")));
/// let has_update = true;
/// let settings = TabItem::new("Settings", || Text::new("Settings")).badge(has_update);
/// ```
///
/// A count of zero is not shown, and more than 99 is shown as `99+`. A number
/// and a `bool` can be used in place of a badge. `true` is a dot.
#[derive(Clone, Debug, PartialEq)]
pub struct Badge {
    mark: Mark,
    label: String,
    color: AdaptiveColor,
}

impl Badge {
    fn new(mark: Mark) -> Self {
        Self {
            mark,
            label: String::new(),
            color: SystemColor::Error.into(),
        }
    }

    pub fn count(count: u64) -> Self {
        Self::new(if count == 0 {
            Mark::None
        } else {
            Mark::Count(count)
        })
    }

    pub fn dot() -> Self {
        Self::new(Mark::Dot)
    }

    /// What it means, such as "3 unread messages". Assistive technology says
    /// this instead of the count, or of "New" for a dot.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// Another color than red. The count is white, so this should be dark
    /// enough.
    pub fn color(mut self, color: impl Into<AdaptiveColor>) -> Self {
        self.color = color.into();
        self
    }

    pub(crate) fn is_shown(&self) -> bool {
        self.mark != Mark::None
    }

    fn text(&self) -> String {
        match self.mark {
            Mark::Count(count @ ..=99) => count.to_string(),
            Mark::Count(_) => "99+".into(),
            Mark::None | Mark::Dot => String::new(),
        }
    }

    /// What assistive technology says.
    pub(crate) fn spoken(&self) -> String {
        match self.mark {
            Mark::None => String::new(),
            _ if !self.label.is_empty() => self.label.clone(),
            Mark::Dot => "New".into(),
            Mark::Count(count) => count.to_string(),
        }
    }

    pub(crate) fn size(&self) -> Size {
        match self.mark {
            Mark::None => Size::ZERO,
            Mark::Dot => Size::new(DOT, DOT),
            Mark::Count(_) => {
                let width = measure_text_sized(&self.text(), FONT_SIZE).0 as f32;
                Size::new((width + 2.0 * PADDING).max(HEIGHT), HEIGHT)
            }
        }
    }

    /// Paint it from `left` on, with its middle at a height.
    pub(crate) fn paint(&self, ctx: &mut PaintContext<'_>, left: f32, center_y: f32) {
        if !self.is_shown() {
            return;
        }
        let size = self.size();
        let bounds = Rect::new(Point::new(left, center_y - size.height / 2.0), size);
        ctx.fill_rounded_rect(bounds, size.height / 2.0, self.color.current());
        if matches!(self.mark, Mark::Count(_)) {
            let text = self.text();
            let width = measure_text_sized(&text, FONT_SIZE).0 as f32;
            let y = bounds.top() + style::control_text_y(HEIGHT, FONT_SIZE);
            let x = left + (size.width - width) / 2.0;
            ctx.draw_text(Point::new(x, y), text, Color::WHITE, FONT_SIZE);
        }
    }

    /// Paint it on the top right corner of something that is this wide.
    pub(crate) fn paint_on_corner(&self, ctx: &mut PaintContext<'_>, corner: Point, width: f32) {
        let place = self.place_on_corner(width);
        self.paint(ctx, corner.x + place.left(), corner.y + place.center().y);
    }

    /// Where it is, from the corner. A longer count grows away from the view.
    fn place_on_corner(&self, width: f32) -> Rect {
        let size = self.size();
        // Less of something small, such as an icon, is covered.
        let further = if width > 24.0 { 4.0 } else { 0.0 };
        let (left, top) = if self.mark == Mark::Dot {
            (-4.0 - further, -3.0)
        } else {
            (-6.0 - further, -5.0)
        };
        Rect::new(Point::new(left, top), size)
    }
}

impl From<bool> for Badge {
    fn from(is_new: bool) -> Self {
        Self::new(if is_new { Mark::Dot } else { Mark::None })
    }
}

/// Numbers below zero are not shown either.
macro_rules! from_number {
    ($($number:ty)*) => {$(
        impl From<$number> for Badge {
            fn from(count: $number) -> Self {
                Self::count(u64::try_from(count).unwrap_or(0))
            }
        }
    )*};
}
from_number!(u8 u16 u32 u64 usize i32 i64);

/// A view with a [`Badge`] on its top right corner. Made by
/// [`ViewExt::badge`](crate::ViewExt::badge).
#[derive(Clone)]
pub struct BadgeView<V> {
    inner: V,
    badge: Badge,
}

impl<V> BadgeView<V> {
    pub(crate) fn new(inner: V, badge: Badge) -> Self {
        Self { inner, badge }
    }
}

impl<V: View + Clone> View for BadgeView<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| BadgeRenderObject {
                color: view.badge.color.current(),
                badge: view.badge.clone(),
                size: Size::ZERO,
            },
            |object, view| {
                let color = view.badge.color.current();
                if object.badge == view.badge && object.color == color {
                    return UpdateResult::NoChange;
                }
                object.badge = view.badge.clone();
                object.color = color;
                UpdateResult::Updated
            },
            |view| &view.inner,
        ))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        self.inner.listenables()
    }

    fn is_unchanged_from(&self, previous: &dyn View) -> bool {
        (previous.as_any().downcast_ref::<Self>()).is_some_and(|previous| {
            self.badge == previous.badge && self.inner.is_unchanged_from(&previous.inner)
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(crate) struct BadgeRenderObject {
    pub(crate) badge: Badge,
    /// The color that it was drawn with.
    color: Color,
    size: Size,
}

impl ElementRenderObject for BadgeRenderObject {
    fn depends_only_on_children(&self) -> bool {
        true
    }

    fn has_plain_layout(&self) -> bool {
        true
    }

    fn takes_layout_of_child(&self) -> bool {
        true
    }

    fn update_needs_layout(&self) -> bool {
        false
    }

    fn update_needs_subtree_paint(&self) -> bool {
        false
    }

    fn layout(&mut self, constraints: LayoutConstraints) -> Size {
        self.size = Size::new(constraints.min_width, constraints.min_height);
        self.size
    }

    fn layout_with_children(
        &mut self,
        constraints: LayoutConstraints,
        children: &mut [Box<dyn Element>],
    ) -> Size {
        self.size = (children.first_mut()).map_or(Size::ZERO, |child| {
            child.set_position(Point::ZERO);
            child.layout(constraints)
        });
        self.size
    }

    fn size(&self) -> Size {
        self.size
    }

    fn hit_test(&self, point: Point) -> bool {
        Rect::new(Point::ZERO, self.size).contains(point)
    }

    fn paint_outsets(&self) -> EdgeInsets {
        // As for the largest badge, since the one before has to be drawn over.
        // With a pixel for soft edges.
        let place = Rect::from_xywh(-10.0, -5.0, LARGEST, HEIGHT);
        EdgeInsets::new(
            (-place.left() - self.size.width).max(0.0) + 1.0,
            -place.top() + 1.0,
            LARGEST - 6.0 + 1.0,
            (place.bottom() - self.size.height).max(0.0) + 1.0,
        )
    }

    fn paint_overlay(&self, ctx: &mut PaintContext<'_>, origin: Point) -> bool {
        let corner = Point::new(origin.x + self.size.width, origin.y);
        self.badge.paint_on_corner(ctx, corner, self.size.width);
        self.badge.is_shown()
    }

    fn render(&mut self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accessibility::{AccessibilityNode, AccessibilityRole};
    use crate::event::MouseEvent;
    use crate::icon::Icon;
    use crate::state::{State, generate_state_id};
    use crate::view::ViewExt;
    use crate::views::controls::tests::Host;
    use crate::views::navigation::{
        NavigationLink, NavigationPresentation, NavigationSidebarStyle, NavigationView,
    };
    use crate::views::rebuilt::Rebuilt;
    use crate::views::{Button, IconView, TabItem, TabView, Text, VStack};
    use alloc::rc::Rc;
    use alloc::vec;
    use core::cell::Cell;

    #[test]
    fn counts_are_short_but_are_said_in_full() {
        let shown = |badge: Badge| (badge.text(), badge.spoken());
        let texts = |shown: &str, spoken: &str| (String::from(shown), String::from(spoken));
        assert_eq!(shown(99_u8.into()), texts("99", "99"));
        assert_eq!(shown(Badge::count(1234)), texts("99+", "1234"));
        assert!(Badge::count(100).size().width < LARGEST);
        assert_eq!(shown(true.into()), texts("", "New"));
        let labeled = Badge::count(3).label("3 unread messages");
        assert_eq!(shown(labeled), texts("3", "3 unread messages"));
        for hidden in [Badge::count(0).label("None"), (-3_i32).into(), false.into()] {
            assert!(!hidden.is_shown());
            assert_eq!(hidden.spoken(), "");
            assert_eq!(hidden.size(), Size::ZERO);
        }
    }

    #[test]
    fn a_badge_takes_no_room_and_leaves_nothing_behind() {
        let count = State::new(generate_state_id(), 0_u32);
        let presses = Rc::new(Cell::new(0));
        let pressed = presses.clone();
        let mut host = Host::new(Rebuilt::new(count.clone(), move |count| {
            let pressed = pressed.clone();
            let button = Button::new("Inbox").on_click(move || pressed.set(pressed.get() + 1));
            VStack::new((button.badge(count), IconView::new(Icon::Home).badge(count)))
        }));
        let blank = host.screen.clone();
        let button = host.find(AccessibilityRole::Button, "Inbox");
        assert_eq!(button.properties.value, "");
        let mut before = blank.clone();
        for shown in [3, 120, 7] {
            count.set(shown);
            assert!(host.frame());
            assert!(host.screen != before);
            before = host.screen.clone();
            let node = host.find(AccessibilityRole::Button, "Inbox");
            assert_eq!(node.properties.value, alloc::format!("{shown}"));
            assert_eq!(node.bounds, button.bounds);
            // The icon has no name of its own.
            host.find(AccessibilityRole::Text, &alloc::format!("{shown}"));
        }
        host.click(AccessibilityRole::Button, "Inbox");
        assert_eq!(presses.get(), 1);
        count.set(0);
        host.mouse(MouseEvent::Moved { x: 1, y: 1 });
        host.tick(1000);
        host.tick(1000);
        let mut other = Host::new(VStack::new((
            Button::new("Inbox"),
            IconView::new(Icon::Home),
        )));
        other.click(AccessibilityRole::Button, "Inbox");
        other.mouse(MouseEvent::Moved { x: 1, y: 1 });
        other.tick(1000);
        other.tick(1000);
        assert!(host.screen == other.screen);
    }

    fn tab(host: &Host, label: &str) -> AccessibilityNode {
        host.find(AccessibilityRole::Tab, label)
    }

    #[test]
    fn tabs_make_room_for_their_badges() {
        let count = State::new(generate_state_id(), 0_u32);
        let selected = State::new(generate_state_id(), 0);
        let chosen = selected.clone();
        let mut host = Host::new(Rebuilt::new(count.clone(), move |count| {
            let item = |label: &str| TabItem::new(label, || Text::new("Page"));
            let tabs = vec![item("Mail").badge(count), item("News").badge(count > 5)];
            TabView::with_selected_index(tabs, chosen.clone())
        }));
        let width = tab(&host, "Mail").bounds.size.width;
        count.set(9);
        host.frame();
        let mail = tab(&host, "Mail");
        assert!(mail.bounds.size.width >= width + HEIGHT);
        assert_eq!(mail.properties.value, "9");
        let news = tab(&host, "News");
        assert_eq!(news.properties.value, "New");
        assert_eq!(news.bounds.left(), mail.bounds.right());
        // The badge is a part of the tab.
        host.click_at(Point::new(
            news.bounds.right() - 14.0,
            news.bounds.center().y,
        ));
        assert_eq!(selected.get(), 1);
        count.set(0);
        host.frame();
        assert_eq!(tab(&host, "Mail").bounds.size.width, width);
    }

    #[test]
    fn navigation_links_have_badges_in_every_style() {
        use NavigationPresentation::{BottomBar, Sidebar};
        use NavigationSidebarStyle::{Floating, Simple};
        for (style, presentation, icons) in [
            (Floating, Sidebar, true),
            (Simple, Sidebar, false),
            (Floating, BottomBar, true),
            (Floating, BottomBar, false),
            (Simple, BottomBar, true),
            (Simple, BottomBar, false),
        ] {
            let count = State::new(generate_state_id(), 0_u32);
            let mut host = Host::new(Rebuilt::new(count.clone(), move |count| {
                let link = |label: &str| NavigationLink::new(label, || Text::new("Page"));
                NavigationView::new((
                    link("Mail").icon(Icon::Home).badge(count),
                    link("Files").icon(Icon::Folder),
                ))
                .sidebar_style(style)
                .presentation(presentation)
                .shows_icons(icons)
            }));
            let blank = host.screen.clone();
            assert_eq!(tab(&host, "Mail").properties.value, "");
            count.set(100);
            assert!(host.frame(), "{style:?} {presentation:?}");
            assert_eq!(tab(&host, "Mail").properties.value, "100");
            assert_eq!(tab(&host, "Files").properties.value, "");
            count.set(0);
            host.frame();
            assert!(host.screen == blank);
        }
    }

    #[test]
    fn a_badge_on_a_group_leaves_what_is_inside() {
        let row = VStack::new((Text::new("Inbox"), Text::new("Today")));
        let host = Host::new(row.badge(3));
        host.find(AccessibilityRole::Text, "Inbox");
        host.find(AccessibilityRole::Text, "Today");
        let badge = host.find(AccessibilityRole::Group, "3");
        assert_eq!(badge.children.len(), 2);
    }

    #[test]
    fn a_long_name_ends_before_the_badge() {
        for style in [
            NavigationSidebarStyle::Floating,
            NavigationSidebarStyle::Simple,
        ] {
            let link = |label: &str| NavigationLink::new(label, || Text::new("Page")).badge(100);
            let screen = |label: &str| {
                let view = NavigationView::new((link(label), link("Files")))
                    .sidebar_style(style)
                    .sidebar_width(140.0)
                    .presentation(NavigationPresentation::Sidebar);
                let host = Host::new(view);
                (host.screen.clone(), tab(&host, label).bounds)
            };
            let long = "Messages from everybody in the house";
            let ((short, bounds), (long, _)) = (screen("M"), screen(long));
            let from = bounds.right() as usize - 12 - Badge::count(100).size().width as usize - 1;
            for y in bounds.top() as usize..bounds.bottom() as usize {
                let row = y * 360 + from..y * 360 + bounds.right() as usize;
                assert!(short[row.clone()] == long[row], "{style:?} at {y}");
            }
        }
    }
}
