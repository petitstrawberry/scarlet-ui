//! Spatial selection for immutable recordings. Index construction belongs to a
//! recording revision, not to a scroll frame. Leaves retain original paint order
//! and clip ancestry; skipping an offscreen command must not skip clip state.
//!
//! Each recording indexes only its own commands. A nested recording is one leaf
//! carrying its cached write bounds, and is descended into only when it is hit.
//! Changing one row of a long list therefore reindexes the lists enclosing that
//! row, without flattening or remeasuring any of its unchanged siblings.
use super::{dependencies::ExtentKey, *};

struct Entry {
    command: usize,
    clip: Option<usize>,
}
struct Clip {
    command: usize,
    parent: Option<usize>,
}
pub(super) struct ReplayIndex {
    entries: Vec<Entry>,
    clips: Vec<Clip>,
    tree: Vec<PaintRegion>,
    leaves: usize,
}
fn hits(bounds: PaintRegion, region: Rect) -> bool {
    match bounds {
        PaintRegion::Unknown => true,
        PaintRegion::Empty => false,
        PaintRegion::Rect(r) => {
            r.left() < region.right()
                && region.left() < r.right()
                && r.top() < region.bottom()
                && region.top() < r.bottom()
        }
    }
}
impl ReplayIndex {
    fn new(context: &PaintContext<'_>, key: ExtentKey) -> Self {
        let mut entries = Vec::new();
        let mut clips: Vec<Clip> = Vec::new();
        let mut clip = None;
        let mut bounds = Vec::new();
        for (command, c) in context.commands.iter().enumerate() {
            match c {
                PaintCommand::PushClip { .. } => {
                    clips.push(Clip {
                        command,
                        parent: clip,
                    });
                    clip = Some(clips.len() - 1);
                }
                PaintCommand::PopClip => clip = clip.and_then(|i| clips[i].parent),
                PaintCommand::DrawDisplayList { origin, list } => {
                    entries.push(Entry { command, clip });
                    bounds.push(list.cached_write_bounds(key).translated(*origin));
                }
                _ => {
                    entries.push(Entry { command, clip });
                    bounds.push(dependencies::command_dependencies(c, context, key.scale).writes);
                }
            }
        }
        let leaves = entries.len().max(1).next_power_of_two();
        let mut tree = alloc::vec![PaintRegion::Empty; leaves * 2];
        tree[leaves..leaves + bounds.len()].copy_from_slice(&bounds);
        for i in (1..leaves).rev() {
            tree[i] = tree[i * 2].union(tree[i * 2 + 1]);
        }
        Self {
            entries,
            clips,
            tree,
            leaves,
        }
    }
    fn query(&self, node: usize, region: Rect, result: &mut Vec<usize>) {
        if !hits(self.tree[node], region) {
            return;
        }
        if node >= self.leaves {
            result.push(node - self.leaves);
        } else {
            self.query(node * 2, region, result);
            self.query(node * 2 + 1, region, result);
        }
    }
}

/// Collects hit leaves across nested recordings. A clip is identified by the
/// visit that entered its recording, because one list can be drawn repeatedly.
/// Clips are emitted only when a leaf needs them, never for a missed branch.
struct Selection<'a, 'r> {
    region: Rect,
    key: ExtentKey,
    result: &'r mut PaintContext<'a>,
    visits: usize,
    enclosing: Vec<((usize, usize), PaintCommand)>,
    active: Vec<(usize, usize)>,
}
impl<'a> Selection<'a, '_> {
    fn visit(&mut self, list: &'a DisplayList, origin: Point) {
        match list.cached_write_bounds(self.key).translated(origin) {
            PaintRegion::Empty => return,
            PaintRegion::Rect(rect) if self.contains(rect) => {
                return self.append_whole(list, origin);
            }
            _ => {}
        }
        let index = list.replay_index(self.key);
        let mut selected = Vec::new();
        index.query(
            1,
            Rect::new(
                Point::new(self.region.left() - origin.x, self.region.top() - origin.y),
                self.region.size,
            ),
            &mut selected,
        );
        let visit = self.visits;
        self.visits += 1;
        let inherited = self.enclosing.len();
        let mut ancestry = Vec::new();
        for i in selected {
            let entry = &index.entries[i];
            ancestry.clear();
            let mut clip = entry.clip;
            while let Some(i) = clip {
                ancestry.push(i);
                clip = index.clips[i].parent;
            }
            ancestry.reverse();
            let common = self.enclosing[inherited..]
                .iter()
                .zip(&ancestry)
                .take_while(|((key, _), clip)| *key == (visit, **clip))
                .count();
            self.enclosing.truncate(inherited + common);
            for &clip in &ancestry[common..] {
                let mut command = list.context.commands[index.clips[clip].command].clone();
                command.translate(origin);
                self.enclosing.push(((visit, clip), command));
            }
            let command = &list.context.commands[entry.command];
            if let PaintCommand::DrawDisplayList { origin: p, list } = command {
                self.visit(list, Point::new(origin.x + p.x, origin.y + p.y));
            } else {
                self.activate_clips();
                list.context.append_command_at(command, self.result, origin);
            }
        }
        self.enclosing.truncate(inherited);
    }

    fn contains(&self, rect: Rect) -> bool {
        rect.left() >= self.region.left()
            && rect.top() >= self.region.top()
            && rect.right() <= self.region.right()
            && rect.bottom() <= self.region.bottom()
    }

    /// Append everything, without an index of what is where. Recordings are
    /// often made anew for each frame, and most of them are not at an edge.
    fn append_whole(&mut self, list: &'a DisplayList, origin: Point) {
        self.activate_clips();
        for command in &list.context.commands {
            if let PaintCommand::DrawDisplayList { origin: p, list } = command {
                // Of what a clip in here cuts, only a part may be of use.
                self.visit(list, Point::new(origin.x + p.x, origin.y + p.y));
                self.activate_clips();
            } else {
                list.context.append_command_at(command, self.result, origin);
            }
        }
    }

    fn activate_clips(&mut self) {
        let common = self
            .active
            .iter()
            .zip(&self.enclosing)
            .take_while(|(active, (key, _))| *active == key)
            .count();
        for _ in common..self.active.len() {
            self.result.pop_clip();
        }
        self.active.truncate(common);
        for (key, command) in &self.enclosing[common..] {
            self.result.commands.push(command.clone());
            self.active.push(*key);
        }
    }
}

impl DisplayList {
    fn replay_index(&self, key: ExtentKey) -> Arc<ReplayIndex> {
        if let Some((_, index)) = self.replay_indices.borrow().iter().find(|(k, _)| *k == key) {
            return Arc::clone(index);
        }
        let index = Arc::new(ReplayIndex::new(&self.context, key));
        let mut indices = self.replay_indices.borrow_mut();
        if indices.len() == 2 {
            indices.remove(0);
        }
        indices.push((key, Arc::clone(&index)));
        index
    }

    /// Select paint intersecting a local reconstruction region, in original
    /// order and with its original clips. This does not add a clip or close
    /// backdrop dependencies: the caller must supply the complete input region.
    /// Stateful recordings conservatively retain their complete command stream.
    pub fn context_for_region(&self, region: Rect, scale: u32) -> PaintContext<'_> {
        self.select_region(region, ExtentKey::current(scale))
    }

    fn select_region(&self, region: Rect, key: ExtentKey) -> PaintContext<'_> {
        let mut result = PaintContext::new();
        self.append_region(&mut result, Point::ZERO, region, key);
        result
    }

    /// Append what [`Self::context_for_region`] selects, drawn at an origin. The
    /// region is one of the result, not of this recording.
    #[doc(hidden)]
    pub fn append_region_at<'a>(
        &'a self,
        result: &mut PaintContext<'a>,
        origin: Point,
        region: Rect,
        scale: u32,
    ) {
        self.append_region(result, origin, region, ExtentKey::current(scale));
    }

    fn append_region<'a>(
        &'a self,
        result: &mut PaintContext<'a>,
        origin: Point,
        region: Rect,
        key: ExtentKey,
    ) {
        if !self.self_contained {
            self.context.append_flattened(result, origin);
            return;
        }
        let mut selection = Selection {
            region,
            key,
            result,
            visits: 0,
            enclosing: Vec::new(),
            active: Vec::new(),
        };
        selection.visit(self, origin);
        for _ in 0..selection.active.len() {
            selection.result.pop_clip();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_xywh(x, y, w, h)
    }
    fn row(label: &str, color: Color) -> Arc<DisplayList> {
        let mut text = PaintContext::new();
        text.draw_text(Point::new(4., 3.), label, Color::BLACK, 13.);
        let mut row = PaintContext::new();
        row.fill_rounded_rect(r(0., 0., 90., 18.), 4., color);
        row.draw_display_list(Point::new(1.5, 0.), text.into_display_list());
        row.into_display_list()
    }
    fn column(rows: &[Arc<DisplayList>]) -> Arc<DisplayList> {
        let mut column = PaintContext::new();
        for (i, row) in rows.iter().enumerate() {
            column.draw_display_list(Point::new(2., i as f32 * 20.), Arc::clone(row));
        }
        column.into_display_list()
    }

    #[test]
    fn nested_selection_replays_the_same_pixels_as_the_complete_recording() {
        let size = Size::new(120., 140.);
        let rows = [Color::RED, Color::GREEN, Color::BLUE, Color::WHITE]
            .iter()
            .enumerate()
            .map(|(i, color)| row(&alloc::format!("row {i} gjy"), *color))
            .collect::<Vec<_>>();
        let list = column(&rows);
        let mut image = Buffer::new(Size::new(12., 12.));
        image.clear(Color::BLACK);
        let mut picture = PaintContext::new();
        picture.draw_temporary_buffer(r(1., 1., 12., 12.), image);
        let picture = picture.into_display_list();
        // One recording drawn twice, below different clips, plus paint between
        // them: neither clip nor buffer identity may leak across visits.
        let mut scene = PaintContext::new();
        scene.fill_rect(r(0., 0., 120., 140.), Color::WHITE);
        scene.push_rounded_clip(r(5., 5., 80., 50.), 9.);
        scene.draw_display_list(Point::new(3.25, 0.5), Arc::clone(&list));
        scene.push_clip(r(20., 10., 40., 90.));
        scene.draw_display_list(Point::new(40., 30.), Arc::clone(&picture));
        scene.pop_clip();
        scene.pop_clip();
        scene.draw_display_list(Point::new(70., 60.), Arc::clone(&picture));
        scene.push_clip(r(10., 70., 100., 40.));
        scene.draw_display_list(Point::new(10., 62.), Arc::clone(&list));
        scene.pop_clip();
        scene.fill_rect(r(100., 0., 4., 140.), Color::BLUE);
        let scene = scene.into_display_list();

        for scale in [1000, 1250, 2000] {
            for region in [
                r(0., 0., 120., 140.),
                r(0., 0., 32., 32.),
                r(32., 32., 32., 32.),
                r(64., 64., 32., 32.),
                r(8., 72., 96., 8.),
                r(112., 132., 8., 8.),
            ] {
                let selected = scene.context_for_region(region, scale);
                let render = |context: &PaintContext<'_>| {
                    let mut clipped = PaintContext::new();
                    clipped.push_clip(region);
                    clipped.append_retained_at(context, Point::ZERO);
                    clipped.pop_clip();
                    let mut renderer = CpuPaintRenderer::new(size, scale, Color::WHITE);
                    renderer.execute(&clipped);
                    renderer.buffer().as_slice().to_vec()
                };
                assert!(
                    render(&selected) == render(scene.context()),
                    "{region:?} at {scale}"
                );
                let depth = selected.commands.iter().fold(0i32, |depth, c| match c {
                    PaintCommand::PushClip { .. } => depth + 1,
                    PaintCommand::PopClip => depth - 1,
                    _ => depth,
                });
                assert_eq!(depth, 0);
            }
        }
    }

    #[test]
    fn a_changed_row_reuses_the_bounds_of_every_unchanged_row() {
        let mut rows = (0..300)
            .map(|i| row(&alloc::format!("row {i}"), Color::WHITE))
            .collect::<Vec<_>>();
        let first = column(&rows);
        let viewport = r(0., 0., 90., 95.);
        let key = ExtentKey {
            scale: 1000,
            default_font: 1,
        };
        first.select_region(viewport, key);
        let measured = |row: &Arc<DisplayList>| row.write_bounds.borrow().len();
        let indexed = |row: &Arc<DisplayList>| row.replay_indices.borrow().len();
        assert!(rows.iter().all(|row| measured(row) == 1));
        // Rows outside the region are neither indexed nor expanded.
        assert_eq!(rows.iter().map(indexed).sum::<usize>(), 5);

        rows[2] = row("changed", Color::RED);
        let next = column(&rows);
        assert_eq!(measured(&rows[2]), 0);
        let selected = next.select_region(viewport, key);
        assert_eq!(rows.iter().map(indexed).sum::<usize>(), 5);
        assert!(
            selected
                .commands
                .iter()
                .any(|c| matches!(c, PaintCommand::DrawText { text, .. } if text == "changed"))
        );
        // Selection must not materialize the flat stream of the whole list.
        assert!(first.flat.get().is_none() && next.flat.get().is_none());

        // Replacing the default font can resize the text of unchanged rows.
        next.select_region(
            viewport,
            ExtentKey {
                default_font: 2,
                ..key
            },
        );
        assert!(
            rows.iter()
                .all(|row| row.write_bounds.borrow().last().unwrap().0.default_font == 2)
        );
    }

    #[test]
    fn only_sampling_recordings_need_an_isolation_proof() {
        let bounds = r(0., 0., 100., 100.);
        let glass = |backing: bool| {
            let mut child = PaintContext::new();
            child.backdrop_filter_rounded_rect(r(30., 30., 20., 20.), 4., 8., Color::WHITE);
            let mut paint = PaintContext::new();
            if backing {
                paint.fill_rect(bounds, Color::WHITE);
            }
            paint.draw_display_list(Point::ZERO, child.into_display_list());
            paint.into_cached_layer(bounds)
        };
        assert!(glass(true).raster_cache_bounds().is_some());
        assert!(glass(false).raster_cache_bounds().is_none());
        let mut plain = PaintContext::new();
        plain.draw_display_list(Point::ZERO, row("plain", Color::WHITE));
        assert!(
            plain
                .into_cached_layer(bounds)
                .raster_cache_bounds()
                .is_some()
        );
        let mut faded = PaintContext::new();
        faded.set_opacity(0.5);
        faded.fill_rect(bounds, Color::WHITE);
        let mut paint = PaintContext::new();
        paint.draw_display_list(Point::ZERO, faded.into_display_list());
        assert!(
            paint
                .into_cached_layer(bounds)
                .raster_cache_bounds()
                .is_none()
        );
    }
}
