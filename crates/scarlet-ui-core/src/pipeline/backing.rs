//! What is behind scrolled content.
//!
//! Glass shows what is behind it. Content that has glass on it can therefore
//! not be kept as a picture that only moves while it is scrolled, unless what
//! the glass shows moves along. That is so if a single color fills everything
//! behind the viewport, which is the usual case: the color of the window or of
//! a card. The picture then gets that color as its ground, and is complete.
use super::retained_paint::{RetainedPaint, intersect};
use crate::{
    color::Color,
    element::ElementId,
    geometry::{Point, Rect},
    renderer::{DisplayList, PaintCommand},
};

/// An area of one color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ground {
    pub rect: Rect,
    pub corner_radius: f32,
    pub color: Color,
}

impl Ground {
    /// The color of a window that is cleared with it.
    pub fn everywhere(color: Color) -> Self {
        let far = 1.0e6;
        Self {
            rect: Rect::from_xywh(-far, -far, 2.0 * far, 2.0 * far),
            corner_radius: 0.0,
            color,
        }
    }

    fn covers(&self, area: Rect) -> bool {
        let rect = self.rect;
        let radius = (self.corner_radius.max(0.0))
            .min(rect.size.width * 0.5)
            .min(rect.size.height * 0.5);
        let corner =
            |x, y| radius > 0.0 && intersect(area, Rect::from_xywh(x, y, radius, radius)).is_some();
        let (right, bottom) = (rect.right() - radius, rect.bottom() - radius);
        rect.left() <= area.left()
            && rect.top() <= area.top()
            && rect.right() >= area.right()
            && rect.bottom() >= area.bottom()
            && !corner(rect.left(), rect.top())
            && !corner(right, rect.top())
            && !corner(rect.left(), bottom)
            && !corner(right, bottom)
    }

    /// What painting this over `area` makes of it.
    fn on(self, area: Rect) -> Seen {
        // The edges are soft.
        let near = Rect::from_xywh(
            self.rect.left() - 1.0,
            self.rect.top() - 1.0,
            self.rect.size.width + 2.0,
            self.rect.size.height + 2.0,
        );
        if self.color.a <= 0.0 || intersect(near, area).is_none() {
            Seen::Nothing
        } else if self.color.a >= 1.0 && self.covers(area) {
            Seen::Only(self.color)
        } else {
            Seen::More
        }
    }
}

/// What something shows in an area.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Seen {
    /// Nothing, so what is behind it counts.
    Nothing,
    /// One color everywhere, whatever is behind.
    Only(Color),
    /// Anything else.
    More,
}

/// What a recording shows in `area`, both in the same coordinates.
fn seen_of(list: &DisplayList, area: Rect) -> Seen {
    for command in list.flat_context().commands().iter().rev() {
        let ground = match command {
            PaintCommand::FillRoundedRect {
                rect,
                corner_radius,
                color,
            } => Some((*rect, *corner_radius, *color)),
            PaintCommand::FillPath { path, color } => match path.as_slice() {
                // How a rectangle is recorded.
                [a, b, c, d]
                    if a.y == b.y
                        && b.x == c.x
                        && c.y == d.y
                        && d.x == a.x
                        && b.x > a.x
                        && c.y > b.y =>
                {
                    let rect = Rect::from_xywh(a.x, a.y, b.x - a.x, c.y - a.y);
                    Some((rect, 0.0, *color))
                }
                _ => None,
            },
            // A border around the area, which leaves it alone.
            PaintCommand::StrokeRoundedRect {
                rect,
                corner_radius,
                stroke_width,
                color,
            } => {
                let width = stroke_width.max(0.0) + 1.0;
                let inside = Ground {
                    rect: Rect::from_xywh(
                        rect.left() + width,
                        rect.top() + width,
                        rect.size.width - 2.0 * width,
                        rect.size.height - 2.0 * width,
                    ),
                    corner_radius: *corner_radius,
                    color: *color,
                };
                if inside.covers(area) {
                    continue;
                }
                None
            }
            _ => None,
        };
        let Some((rect, corner_radius, color)) = ground else {
            return Seen::More;
        };
        let ground = Ground {
            rect,
            corner_radius,
            color,
        };
        match ground.on(area) {
            Seen::Nothing => {}
            seen => return seen,
        }
    }
    Seen::Nothing
}

fn moved(rect: Rect, x: f32, y: f32) -> Rect {
    Rect::new(Point::new(rect.left() + x, rect.top() + y), rect.size)
}

impl RetainedPaint {
    /// Give scrolled content with glass the color behind it as its ground.
    /// `window` is what is behind everything that is recorded.
    pub fn update_grounds(&mut self, window: Option<Ground>) {
        if self.viewports.is_empty() {
            return;
        }
        let mut viewports = core::mem::take(&mut self.viewports);
        viewports.retain(|id| self.nodes.get(id).is_some_and(|node| node.reads_backdrop));
        // What is outside comes first: content inside may stand on it.
        viewports.sort_by_cached_key(|id| (self.depth(*id), *id));
        viewports.dedup();
        for id in &viewports {
            let color = self.color_behind(*id, window);
            let mut any_changed = false;
            for child in self.nodes[id].children.clone() {
                let Some(node) = self.nodes.get_mut(&child) else {
                    continue;
                };
                if !node.in_viewport {
                    // It is above the content, which shows through its glass.
                    continue;
                }
                // Content with a background of its own already is a picture.
                let needed = node.ground.is_some() || node.group.is_none();
                let changed = needed && node.ground != color && node.reads_backdrop;
                if changed {
                    node.ground = color;
                    node.group = None;
                    any_changed = true;
                    if color.is_some() {
                        self.drop_substitute_groups(child);
                    }
                    self.cache_static_subtrees(child);
                }
            }
            if any_changed {
                self.refresh_groups_around(*id);
            }
        }
        self.viewports = viewports;
    }

    fn depth(&self, id: ElementId) -> usize {
        let mut node = self.nodes.get(&id);
        let mut depth = 0;
        while let Some(parent) = node.and_then(|node| node.parent) {
            depth += 1;
            node = self.nodes.get(&parent);
        }
        depth
    }

    /// The only color behind the content of a viewport.
    fn color_behind(&self, id: ElementId, window: Option<Ground>) -> Option<Color> {
        let mut id = id;
        let mut node = self.nodes.get(&id)?;
        let mut area = node.clip?.0;
        // A picture around this can show more than its surroundings do now.
        let mut in_picture = false;
        loop {
            if node.opacity != 1.0 || node.transform.is_some() {
                return None;
            }
            match node.paint.as_ref().map(|list| seen_of(list, area)) {
                Some(Seen::Only(color)) => return Some(color),
                Some(Seen::More) => return None,
                Some(Seen::Nothing) | None => {}
            }
            area = moved(area, node.position.x, node.position.y);
            let Some(parent) = node.parent else {
                break;
            };
            let around = self.nodes.get(&parent)?;
            if around.transform.is_some() {
                return None;
            }
            let before = around.children.iter().position(|child| *child == id)?;
            for sibling in around.children[..before].iter().rev() {
                match self.seen_of_subtree(*sibling, area) {
                    Seen::Only(color) => return Some(color),
                    Seen::More => return None,
                    Seen::Nothing => {}
                }
            }
            if node.in_viewport {
                return node.ground;
            }
            in_picture |= node.grouped;
            if let Some((clip, _)) = around.clip.filter(|_| !in_picture) {
                area = intersect(area, clip)?;
            }
            id = parent;
            node = around;
        }
        match window?.on(area) {
            Seen::Only(color) => Some(color),
            _ => None,
        }
    }

    /// What an element and everything in it show in `area` of its parent.
    fn seen_of_subtree(&self, id: ElementId, area: Rect) -> Seen {
        let Some(node) = self.nodes.get(&id) else {
            return Seen::More;
        };
        let area = moved(area, -node.position.x, -node.position.y);
        if node.opacity <= 0.0 || intersect(node.subtree_bounds, area).is_none() {
            return Seen::Nothing;
        }
        if node.opacity != 1.0 || node.transform.is_some() || node.postponed || node.deferred_paint
        {
            return Seen::More;
        }
        if let Some(list) = &node.overlay {
            match seen_of(list, area) {
                Seen::Nothing => {}
                seen => return seen,
            }
        }
        let inside = match node.clip {
            Some((clip, _)) => intersect(area, clip),
            None => Some(area),
        };
        if let Some(inside) = inside {
            for child in node.children.iter().rev() {
                match self.seen_of_subtree(*child, inside) {
                    Seen::Nothing => {}
                    Seen::Only(color)
                        if node.clip.is_none_or(|(rect, corner_radius)| {
                            let clip = Ground {
                                rect,
                                corner_radius,
                                color,
                            };
                            clip.covers(area)
                        }) =>
                    {
                        return Seen::Only(color);
                    }
                    _ => return Seen::More,
                }
            }
        }
        node.paint
            .as_ref()
            .map_or(Seen::Nothing, |list| seen_of(list, area))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        element::{ElementTree, LayoutConstraints},
        prelude::*,
        renderer::{CpuPaintRenderer, PaintContext},
    };
    use alloc::vec::Vec;

    const SIZE: Size = Size::new(200., 100.);

    fn page() -> Color {
        Color::rgb(240, 240, 250)
    }

    fn rows() -> impl View + Clone {
        let row = || Button::new("Row").frame(120., 24.);
        ScrollView::new(VStack::new((row(), row(), row(), row(), row(), row())))
    }

    struct Scene {
        tree: ElementTree,
        paint: RetainedPaint,
    }

    impl Scene {
        fn new(view: impl View) -> Self {
            let mut tree = ElementTree::new();
            tree.set_root(view.create_element());
            tree.layout(LayoutConstraints::tight(SIZE.width, SIZE.height));
            let mut paint = RetainedPaint::default();
            let root = tree.root().unwrap();
            paint.sync_tree(root, &[], &[], &[], &[], true, None, None);
            Self { tree, paint }
        }

        /// The ground of the scrolled content, if it moves as one picture.
        fn ground(&mut self, window: Color) -> Option<Color> {
            self.paint.update_grounds(Some(Ground::everywhere(window)));
            assert_eq!(self.paint.viewports.len(), 1);
            let content = self.paint.nodes[&self.paint.viewports[0]].children[0];
            let node = &self.paint.nodes[&content];
            let picture = node.group.as_ref();
            let whole = picture.is_some_and(|(_, list)| list.raster_cache_bounds().is_some());
            assert_eq!(whole, node.ground.is_some());
            node.ground
        }

        fn pixels(&self, window: Color) -> Vec<u8> {
            let mut ctx = PaintContext::new();
            self.paint.replay(&mut ctx, None);
            let mut renderer = CpuPaintRenderer::new(SIZE, 1000, window);
            renderer.execute_with_damage(&ctx, None);
            renderer.buffer().data().to_vec()
        }
    }

    #[test]
    fn content_with_glass_stands_on_the_color_behind_it() {
        let mut scene = Scene::new(rows());
        let live = scene.pixels(page());
        assert_eq!(scene.ground(page()), Some(page()));
        assert!(scene.pixels(page()) == live, "it looks the same");
        // Another color behind, and none that is known.
        assert_eq!(scene.ground(Color::BLACK), Some(Color::BLACK));
        assert!(scene.pixels(Color::BLACK) == Scene::new(rows()).pixels(Color::BLACK));
        assert_eq!(scene.ground(page().with_opacity(0.5)), None);
        assert!(scene.pixels(page()) == live);
    }

    #[test]
    fn the_nearest_color_that_fills_the_viewport_counts() {
        let card = Rectangle::new().fill(Color::YELLOW);
        let mut scene = Scene::new(ZStack::new((card, rows())));
        let live = scene.pixels(page());
        assert_eq!(scene.ground(page()), Some(Color::YELLOW));
        assert!(scene.pixels(page()) == live);
    }

    #[test]
    fn content_with_its_own_background_needs_no_ground() {
        let content = VStack::new((Button::new("Row").frame(120., 24.),))
            .frame(200., 300.)
            .background(Color::YELLOW);
        let mut scene = Scene::new(ScrollView::new(content));
        scene.paint.update_grounds(Some(Ground::everywhere(page())));
        let content = scene.paint.nodes[&scene.paint.viewports[0]].children[0];
        let node = &scene.paint.nodes[&content];
        assert_eq!(node.ground, None);
        let (_, picture) = node.group.as_ref().unwrap();
        assert!(picture.raster_cache_bounds().is_some());
    }

    #[test]
    fn what_is_not_of_one_color_is_seen_through_glass() {
        let part = || Rectangle::new().fill(Color::RED).frame(40., 40.);
        let mut scene = Scene::new(ZStack::new((part(), rows())));
        assert_eq!(scene.ground(page()), None);
        let text = Text::new("Behind");
        let mut scene = Scene::new(ZStack::new((text, rows())));
        assert_eq!(scene.ground(page()), None);
        // In front of it, or elsewhere, it does not matter.
        let mut scene = Scene::new(ZStack::new((rows(), part())));
        assert_eq!(scene.ground(page()), Some(page()));
        let mut scene = Scene::new(VStack::new((part(), rows().frame(200., 50.))));
        assert_eq!(scene.ground(page()), Some(page()));
    }

    #[test]
    fn fading_content_is_not_put_on_a_ground() {
        let mut scene = Scene::new(rows().opacity(0.5));
        assert_eq!(scene.ground(page()), None);
    }

    #[test]
    fn a_changed_row_is_recorded_on_the_same_ground() {
        let on = State::new(crate::generate_state_id(), false);
        let view = ScrollView::new(VStack::new((
            Toggle::new(on.clone()),
            Button::new("Row").frame(120., 24.),
        )));
        let mut scene = Scene::new(view.clone());
        assert_eq!(scene.ground(page()), Some(page()));
        fn toggle(element: &dyn crate::element::Element) -> Option<ElementId> {
            let found = element
                .render_object()
                .is_some_and(|r| r.as_any().is::<crate::views::ToggleRenderObject>());
            if found {
                return Some(element.id());
            }
            element.children().iter().find_map(|e| toggle(e.as_ref()))
        }
        let id = toggle(scene.tree.root().unwrap()).unwrap();
        on.set(true);
        let changed = Toggle::new(on.clone());
        let element = scene.tree.find_element_mut(id).unwrap();
        element.update(&changed);
        element.finish_visual_animation();
        assert!(scene.paint.try_sync_branches(&scene.tree, &[id], &[]));
        assert_eq!(scene.ground(page()), Some(page()));
        assert!(scene.pixels(page()) == Scene::new(view).pixels(page()));
    }

    #[test]
    fn round_corners_do_not_fill_an_area() {
        let card = Ground {
            rect: Rect::from_xywh(0., 0., 100., 100.),
            corner_radius: 20.,
            color: page(),
        };
        assert!(card.covers(Rect::from_xywh(20., 0., 60., 100.)));
        assert!(card.covers(Rect::from_xywh(0., 20., 100., 60.)));
        assert!(!card.covers(Rect::from_xywh(0., 10., 100., 60.)));
        assert!(!card.covers(Rect::from_xywh(50., 50., 60., 10.)));
    }
}
