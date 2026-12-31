//! Small marks that say that something is new, or how much of it.

use crate::color::{AdaptiveColor, Color, SystemColor};
use crate::element::{
    Element, ElementRenderObject, LayoutConstraints, RenderElement, UpdateResult,
};
use crate::geometry::{EdgeInsets, Point, Rect, Size};
use crate::icon::IconStyle;
use crate::renderer::PaintContext;
use crate::state::Listenable;
use crate::view::View;
use crate::views::button::ButtonRenderObject;
use crate::views::button_style::ButtonFace;
use crate::views::controls::steady;
use crate::views::preference::content_of;
use crate::views::{IconView, style};
use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::any::Any;

const FONT_SIZE: f32 = 11.0;
const HEIGHT: f32 = 16.0;
const PADDING: f32 = 4.5;
const DOT: f32 = 8.0;
/// How much of an icon is below a mark.
const ON_ICON: f32 = 4.0;
/// How much of any other view is, where a letter can be.
const ON_VIEW: f32 = 1.0;
/// How far a count reaches beyond the top and the right of a button.
const BEYOND_BUTTON: f32 = 7.0;
/// How much higher a count of three signs is, to keep off the title.
const HIGHER: f32 = 2.0;
/// Between a mark and what is left of the icon below it.
const ICON_GAP: f32 = 1.5;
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

    /// The height alone, for which no text has to be measured.
    pub(crate) fn height(&self) -> f32 {
        match self.mark {
            Mark::None => 0.0,
            Mark::Dot => DOT,
            Mark::Count(_) => HEIGHT,
        }
    }

    pub(crate) fn size(&self) -> Size {
        let height = self.height();
        let width = if matches!(self.mark, Mark::Count(_)) {
            let text = steady::width(&self.text(), FONT_SIZE);
            (text + 2.0 * PADDING).max(height)
        } else {
            height
        };
        Size::new(width, height)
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
            let width = steady::width(&text, FONT_SIZE);
            let y = bounds.top() + style::control_text_y(HEIGHT, FONT_SIZE);
            let x = left + (size.width - width) / 2.0;
            steady::draw(ctx, Point::new(x, y), &text, Color::WHITE, FONT_SIZE);
        }
    }

    /// Paint it on the top right corner of an icon that is drawn with
    /// [`beside_badge`].
    pub(crate) fn paint_on_icon(&self, ctx: &mut PaintContext<'_>, icon: Point, size: f32) {
        let at = corner_of_icon(size);
        self.paint(ctx, icon.x + at.x, icon.y + at.y);
    }
}

/// Where a mark on an icon of this size begins, and its middle. A longer count
/// grows away from the icon.
fn corner_of_icon(size: f32) -> Point {
    // Icons have an empty edge. Whole pixels keep the mark sharp.
    let edge = libm::roundf(size * 2.25 / 24.0);
    Point::new(size - edge - ON_ICON, edge + 1.0)
}

/// The style of an icon with a gap around a mark of this height.
pub(crate) fn beside_badge(style: IconStyle, height: f32, size: f32) -> IconStyle {
    if height <= 0.0 || size <= 0.0 {
        return style;
    }
    let at = corner_of_icon(size);
    let radius = height / 2.0 + ICON_GAP;
    style.with_notch((at.x - ICON_GAP) / size, at.y / size, radius / size)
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
    is_on_icon: bool,
}

impl<V: 'static> BadgeView<V> {
    pub(crate) fn new(mut inner: V, badge: Badge) -> Self {
        let icon = (&mut inner as &mut dyn Any).downcast_mut::<IconView>();
        let is_on_icon = icon.map(|icon| icon.make_room_for(&badge)).is_some();
        Self {
            inner,
            badge,
            is_on_icon,
        }
    }
}

impl<V: View + Clone> View for BadgeView<V> {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(RenderElement::with_view_content(
            self.clone(),
            |view| BadgeRenderObject {
                color: view.badge.color.current(),
                badge: view.badge.clone(),
                is_on_icon: view.is_on_icon,
                radius: 0.0,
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
    is_on_icon: bool,
    /// Of the corner that the mark is on. Zero for what is not a button.
    radius: f32,
    size: Size,
}

/// The radius of the corners of a button, also within other modifiers.
fn corner_radius(mut view: &dyn Element) -> f32 {
    let size = view.bounds().size;
    loop {
        let object = view.render_object();
        if object.is_some_and(|object| {
            let object = object.as_any();
            object.is::<ButtonRenderObject>() || object.is::<ButtonFace>()
        }) {
            let bounds = Rect::new(Point::ZERO, size);
            return style::radius_for(bounds, style::metrics().control_radius);
        }
        if let Some(content) = content_of(view) {
            view = content;
            continue;
        }
        match view.children() {
            [child] if child.bounds().size == size => view = child.as_ref(),
            _ => return 0.0,
        }
    }
}

impl BadgeRenderObject {
    /// Where the mark begins, and its middle.
    fn corner(&self) -> Point {
        if self.is_on_icon {
            // It is in the middle of its room.
            let side = self.size.width.min(self.size.height);
            let at = corner_of_icon(side);
            let (x, y) = (self.size.width - side, self.size.height - side);
            Point::new(x / 2.0 + at.x, y / 2.0 + at.y)
        } else if self.radius > 0.0 {
            // A longer count grows to the left, over the button.
            let size = self.badge.size();
            if self.badge.mark == Mark::Dot {
                // Its middle is on the curve of the corner.
                let inset = self.radius * (1.0 - core::f32::consts::FRAC_1_SQRT_2);
                let inset = libm::roundf(inset);
                Point::new(self.size.width - inset - size.width / 2.0, inset)
            } else {
                let middle = HEIGHT / 2.0 - BEYOND_BUTTON;
                let is_long = self.badge.text().len() > 2;
                let higher = if is_long { HIGHER } else { 0.0 };
                let right = self.size.width + BEYOND_BUTTON;
                Point::new(right - size.width, middle - higher)
            }
        } else {
            Point::new(self.size.width - ON_VIEW, 3.0)
        }
    }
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
            let size = child.layout(constraints);
            self.radius = corner_radius(child.as_ref());
            size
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
        // With a pixel for soft edges, and some for where the others begin.
        let beyond = |room: f32| room.max(0.0) + 3.0;
        if self.radius > 0.0 {
            return EdgeInsets::new(
                beyond(LARGEST - BEYOND_BUTTON - self.size.width),
                beyond(BEYOND_BUTTON + HIGHER),
                beyond(BEYOND_BUTTON),
                beyond(HEIGHT - BEYOND_BUTTON - self.size.height),
            );
        }
        let at = self.corner();
        EdgeInsets::new(
            beyond(-at.x),
            beyond(HEIGHT / 2.0 - at.y),
            beyond(at.x + LARGEST - self.size.width),
            beyond(at.y + HEIGHT / 2.0 - self.size.height),
        )
    }

    fn paint_overlay(&self, ctx: &mut PaintContext<'_>, origin: Point) -> bool {
        let at = self.corner();
        self.badge.paint(ctx, origin.x + at.x, origin.y + at.y);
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
    use crate::icon::{Icon, IconSize};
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
        host.mouse(MouseEvent::Moved { x: 1.0, y: 1.0 });
        host.tick(1000);
        host.tick(1000);
        let mut other = Host::new(VStack::new((
            Button::new("Inbox"),
            IconView::new(Icon::Home),
        )));
        other.click(AccessibilityRole::Button, "Inbox");
        other.mouse(MouseEvent::Moved { x: 1.0, y: 1.0 });
        other.tick(1000);
        other.tick(1000);
        assert!(host.screen == other.screen);
    }

    #[test]
    fn a_changed_badge_looks_like_a_new_one() {
        fn check<V: View + Clone + 'static>(build: impl Fn(Badge) -> V + Clone + 'static) {
            let badge = State::new(generate_state_id(), Badge::count(0));
            let rebuilt = Rebuilt::new(badge.clone(), build.clone());
            let mut host = Host::new(rebuilt);
            for next in [
                Badge::count(1),
                Badge::dot(),
                Badge::count(100),
                Badge::dot(),
                Badge::count(42),
                Badge::count(0),
                Badge::dot(),
                Badge::count(0),
            ] {
                badge.set(next.clone());
                assert!(host.frame());
                assert!(
                    host.screen == Host::new(build(next.clone())).screen,
                    "{next:?}"
                );
            }
        }
        check(|badge| {
            VStack::new((
                IconView::new(Icon::Home).badge(badge.clone()),
                IconView::new(Icon::Bell)
                    .size(IconSize::ExtraLarge)
                    .badge(badge.clone()),
                Button::new("Inbox").badge(badge.clone()),
                Text::new("Inbox").badge(badge),
            ))
        });
        for style in [
            NavigationSidebarStyle::Floating,
            NavigationSidebarStyle::Simple,
        ] {
            check(move |badge| {
                let link = |label: &str| NavigationLink::new(label, || Text::new("Page"));
                NavigationView::new((
                    link("Mail").icon(Icon::Home).badge(badge),
                    link("Files").icon(Icon::Folder),
                ))
                .sidebar_style(style)
                .presentation(NavigationPresentation::BottomBar)
            });
        }
    }

    const WIDTH: usize = 360;

    #[test]
    fn a_long_count_covers_no_more_than_a_digit() {
        fn check(view: impl View + Clone + 'static) {
            let screen = |count: u32| {
                Host::new(VStack::new((view.clone().badge(count), Text::new("Below")))).screen
            };
            // It begins at the same place, so the left end is the same.
            let (blank, one) = (screen(0), screen(1));
            let is_changed = |x: usize| (0..60).any(|y| blank[y * WIDTH + x] != one[y * WIDTH + x]);
            let begin = (0..WIDTH).find(|x| is_changed(*x)).unwrap();
            for other in [screen(42), screen(100)] {
                for y in 0..60 {
                    let row = y * WIDTH..y * WIDTH + begin + 4;
                    assert!(one[row.clone()] == other[row], "at {y}");
                }
            }
        }
        check(IconView::new(Icon::Home));
        check(Text::new("Inbox"));
    }

    #[test]
    fn counts_on_a_button_end_at_the_same_place_and_keep_off_its_title() {
        let host = |count: u32| {
            let button = Button::new("Inbox").badge(count);
            Host::new(VStack::new((button, Text::new("Below"))).frame(320.0, 220.0))
        };
        let blank = host(0);
        let button = blank.find(AccessibilityRole::Button, "Inbox").bounds;
        for count in [1, 42, 100] {
            let screen = host(count).screen;
            let changed = |x: usize, y: usize| screen[y * WIDTH + x] != blank.screen[y * WIDTH + x];
            let columns = |x: &usize| (0..220).any(|y| changed(*x, y));
            let rows = |y: &usize| (0..WIDTH).any(|x| changed(x, *y));
            let right = (0..WIDTH).rfind(columns).unwrap() + 1;
            // The button can begin between two pixels.
            let end = libm::ceilf(button.right() + BEYOND_BUTTON);
            assert_eq!(right as f32, end, "{count}");
            let left = (0..WIDTH).find(columns).unwrap() as f32;
            let width = Badge::count(count.into()).size().width;
            assert!((right as f32 - left - width).abs() <= 1.0, "{count}");
            // As far beyond the top, and above the letters if it is long.
            let top = (0..220).find(rows).unwrap() as f32;
            let higher = if count > 99 { HIGHER } else { 0.0 };
            let begin = libm::floorf(button.top() - BEYOND_BUTTON - higher);
            assert_eq!(top, begin, "{count}");
        }
    }

    #[test]
    fn a_dot_is_on_the_curve_of_a_button() {
        let object = |mark: Badge| BadgeRenderObject {
            badge: mark,
            color: Color::BLACK,
            is_on_icon: false,
            radius: 14.0,
            size: Size::new(60.0, 28.0),
        };
        let at = object(Badge::dot()).corner();
        let center = Point::new(46.0, 14.0);
        let away = libm::hypotf(at.x + DOT / 2.0 - center.x, at.y - center.y);
        assert!((away - 14.0).abs() < 0.5, "{away}");
    }

    fn badge_text<V>(view: &BadgeView<V>) -> String {
        view.badge.spoken()
    }

    #[test]
    fn a_gap_in_the_icon_shows_what_is_behind() {
        for behind in [Color::rgb(20, 90, 200), Color::rgb(240, 220, 60)] {
            for (badge, half) in [(Badge::count(7), HEIGHT / 2.0), (Badge::dot(), DOT / 2.0)] {
                let icon = IconView::new(Icon::Folder)
                    .filled()
                    .size(IconSize::ExtraLarge);
                let icon = icon.color(Color::BLACK).badge(badge);
                let spoken = badge_text(&icon);
                let view = VStack::new((icon, Text::new("Below"))).frame(320.0, 220.0);
                let host = Host::new(view.background(behind));
                let icon = host.find(AccessibilityRole::Text, &spoken).bounds;
                assert_eq!(icon.size, Size::new(48.0, 48.0));
                let corner = corner_of_icon(48.0);
                let middle = (icon.left() + corner.x + half, icon.top() + corner.y);
                let mut seen = 0;
                for y in 0..260 {
                    for x in 0..WIDTH {
                        let (dx, dy) = (x as f32 + 0.5 - middle.0, y as f32 + 0.5 - middle.1);
                        let away = libm::hypotf(dx, dy) - half;
                        if dx < 0.0 && (0.71..ICON_GAP - 0.71).contains(&away) {
                            seen += 1;
                            assert_eq!(host.screen[y * WIDTH + x], behind.to_bgra(), "{x} {y}");
                        }
                    }
                }
                assert!(seen > 0);
                // Below it is the icon again.
                let (x, y) = (middle.0 - half, middle.1 + half + 4.0);
                let ink = host.screen[y as usize * WIDTH + x as usize];
                assert_eq!(ink, Color::BLACK.to_bgra());
            }
        }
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
