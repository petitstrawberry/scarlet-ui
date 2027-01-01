//! The finished pixels of what a frame starts with, while that stays the same.
//!
//! What scrolls or moves on a panel of glass is painted after the panel. Without
//! this, the panel would be blurred again for each of these frames, although
//! nothing behind it changed. A large panel is kept as soon as the first
//! frame has it, so that not even the next one has to wait for it.
use super::*;
use scarlet_ui_core::backend::{PaintRegion, RecordedPaint};

#[derive(Default)]
pub(super) struct Still {
    /// The last frame, up to a command that can change without looking so.
    commands: Vec<PaintCommand>,
    /// Whether there was no last frame.
    is_first: bool,
    background: Option<UiColor>,
    scale_milli: u32,
    texture: Option<TextureId>,
    /// How many commands the texture shows, and where.
    kept: Option<(usize, PixelBounds)>,
}

impl Still {
    pub(super) fn invalidate(&mut self) {
        self.kept = None;
        self.commands.clear();
    }

    /// Take the commands of the next frame, and return how many of them are
    /// those of the last one.
    fn advance(&mut self, commands: &[PaintCommand], background: UiColor, scale: u32) -> usize {
        if self.background != Some(background) || self.scale_milli != scale {
            self.invalidate();
            self.background = Some(background);
            self.scale_milli = scale;
        }
        self.is_first = self.commands.is_empty();
        let same = (self.commands.iter().zip(commands))
            .take_while(|(last, next)| last == next)
            .count();
        self.commands.truncate(same);
        self.commands.extend(
            commands[same..]
                .iter()
                .take_while(|command| is_comparable(command))
                .cloned(),
        );
        if self.kept.is_some_and(|(count, _)| count > same) {
            self.kept = None;
        }
        same
    }
}

/// Whether equal commands paint the same pixels, wherever they are in a frame.
fn is_comparable(command: &PaintCommand) -> bool {
    match command {
        PaintCommand::DrawDisplayList { list, .. } => {
            list.is_self_contained() && !list.has_extensions()
        }
        PaintCommand::DrawTransformed { list, .. } => !list.has_extensions(),
        // The buffer belongs to the frame.
        PaintCommand::DrawBuffer { .. }
        | PaintCommand::DrawBufferRect { .. }
        | PaintCommand::Extension { .. } => false,
        _ => true,
    }
}

fn reads_backdrop(command: &PaintCommand) -> bool {
    match command {
        PaintCommand::DrawDisplayList { list, .. } => list.reads_backdrop(),
        PaintCommand::BackdropFilterRoundedRect { .. } => true,
        _ => false,
    }
}

fn contains(outer: PixelBounds, inner: PixelBounds) -> bool {
    intersect_bounds(outer, inner) == Some(inner)
}

impl SgfxPaintEncoder {
    fn with_margin(&self, area: PixelBounds) -> PixelBounds {
        const MARGIN: u32 = 96;
        let x = area.x.saturating_sub(MARGIN);
        let y = area.y.saturating_sub(MARGIN);
        let right = (area.x + area.width).saturating_add(MARGIN);
        let bottom = (area.y + area.height).saturating_add(MARGIN);
        PixelBounds {
            x,
            y,
            width: right.min(self.width) - x,
            height: bottom.min(self.height) - y,
        }
    }

    /// How many commands there are up to the first glass that covers a third of
    /// the target, if these can be kept.
    fn through_large_glass(&self, paint: &PaintContext<'_>, scale_milli: u32) -> Option<usize> {
        let scale = scale_milli.max(1) as f32 / 1000.;
        let target = self.width as f32 * self.height as f32 / (scale * scale);
        let is_large = |index: usize| {
            let context = paint.command_context(index);
            let dependencies = context.paint_dependencies(scale_milli);
            dependencies.iter().any(|dependencies| {
                dependencies.reads != PaintRegion::Empty
                    && matches!(dependencies.writes, PaintRegion::Rect(rect)
                        if rect.size.width * rect.size.height * 3. >= target)
            })
        };
        (self.still.commands.iter().enumerate())
            .position(|(index, command)| reads_backdrop(command) && is_large(index))
            .map(|index| index + 1)
    }

    /// Draw the areas on kept pixels of what comes first in the frame, if that
    /// spares blurring for glass in there. Returns whether it did.
    #[expect(clippy::too_many_arguments, reason = "The parts of one frame")]
    pub(super) fn draw_on_still<E: CommandExecutor>(
        &mut self,
        executor: &mut E,
        target: TextureId,
        paint: &PaintContext<'_>,
        background: UiColor,
        scale_milli: u32,
        areas: &[PixelBounds],
    ) -> core::result::Result<bool, FrameError<E::Error>> {
        let commands = paint.commands();
        if !commands.iter().any(reads_backdrop) {
            self.still.invalidate();
            return Ok(false);
        }
        let same = self.still.advance(commands, background, scale_milli);
        let whole = PixelBounds {
            x: 0,
            y: 0,
            width: self.width,
            height: self.height,
        };
        let is_first = self.still.is_first && areas.iter().any(|area| *area == whole);
        let logical = self.logical_areas(areas, scale_milli);
        // Glass that would be blurred for this frame but shows the same again.
        let spared = |range: core::ops::Range<usize>| {
            commands[range.clone()]
                .iter()
                .zip(range)
                .any(|(command, index)| {
                    reads_backdrop(command)
                        && paint
                            .command_context(index)
                            .paint_dependencies(scale_milli)
                            .iter()
                            .any(|dependencies| {
                                dependencies.reads != PaintRegion::Empty
                                    && match dependencies.writes {
                                        PaintRegion::Empty => false,
                                        PaintRegion::Unknown => true,
                                        PaintRegion::Rect(rect) => logical.iter().any(|area| {
                                            rect.left() < area.right()
                                                && area.left() < rect.right()
                                                && rect.top() < area.bottom()
                                                && area.top() < rect.bottom()
                                        }),
                                    }
                            })
                })
        };
        let same = if spared(0..same) {
            same
        } else if is_first && let Some(count) = self.through_large_glass(paint, scale_milli) {
            count
        } else {
            return Ok(false);
        };
        // Keep on using what there is, unless more glass could be spared.
        let kept = self.still.kept.filter(|(count, _)| !spared(*count..same));
        let count = kept.map_or(same, |(count, _)| count);

        let bounds = bounding_area(areas).ok_or(Error::InvalidFrame)?;
        let pixels = |area: &PixelBounds| u64::from(area.width) * u64::from(area.height);
        // Each area costs passes of its own.
        let areas = if areas.iter().map(pixels).sum::<u64>() * 2 > pixels(&bounds) {
            core::slice::from_ref(&bounds)
        } else {
            areas
        };
        let rest = paint.part(count..commands.len());
        let repairs = self.plan_repairs(&rest, scale_milli, areas);
        let needed = repairs.iter().map(|(_, area)| *area).collect::<Vec<_>>();
        let needed = bounding_area(&needed).ok_or(Error::InvalidFrame)?;

        let texture = match self.still.texture {
            Some(texture) => texture,
            None => {
                let usage = TextureUsage::RENDER_ATTACHMENT | TextureUsage::COPY_SRC;
                let texture = backdrop::texture(&self.table, self.width, self.height, usage)?;
                *self.still.texture.insert(texture)
            }
        };
        let kept = kept.map(|(_, area)| area);
        if !kept.is_some_and(|area| contains(area, needed)) {
            let area = match kept {
                Some(area) => bounding_area(&[area, needed]).ok_or(Error::InvalidFrame)?,
                None => needed,
            };
            // What is needed varies with the glass that passes the edges.
            let area = self.with_margin(area);
            // Not good for anything until it is complete.
            self.still.kept = None;
            let first = paint.part(0..count);
            // What is around the area may come out wrong, and is not used.
            let regions = self
                .plan_repairs(&first, scale_milli, &[area])
                .into_iter()
                .map(|(_, region)| (region, region))
                .collect::<Vec<_>>();
            self.draw_repairs(
                executor,
                texture,
                None,
                &first,
                background,
                scale_milli,
                &regions,
            )?;
            self.still.kept = Some((count, area));
        }
        self.draw_repairs(
            executor,
            target,
            Some(texture),
            &rest,
            background,
            scale_milli,
            &repairs,
        )?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lowering::tests::RecordingExecutor;
    use scarlet_ui_core::geometry::{Rect, Size};

    fn frame(behind: UiColor, content: f32) -> PaintContext<'static> {
        let mut paint = PaintContext::new();
        paint.fill_rect(Rect::from_xywh(40., 40., 100., 100.), behind);
        paint.push_rounded_clip(Rect::from_xywh(20., 20., 300., 300.), 12.);
        paint.refractive_glass_rounded_rect(
            Rect::from_xywh(20., 20., 300., 300.),
            12.,
            8.,
            UiColor::WHITE.with_opacity(0.4),
            1.,
        );
        paint.fill_rect(Rect::from_xywh(60., content, 90., 20.), UiColor::BLACK);
        paint.pop_clip();
        paint
    }

    struct Setup(SgfxPaintEncoder);

    impl Setup {
        fn new() -> Self {
            Self(SgfxPaintEncoder::new(400, 400, false).unwrap())
        }

        /// How many passes a frame takes that changes the content of the glass.
        fn passes(&mut self, paint: &PaintContext<'_>, scale: u32) -> usize {
            self.passes_for(paint, scale, (50, 80, 120, 120))
        }

        fn passes_for(
            &mut self,
            paint: &PaintContext<'_>,
            scale: u32,
            damage: (u32, u32, u32, u32),
        ) -> usize {
            let mut executor = RecordingExecutor::default();
            self.0
                .encode_frame(
                    &mut executor,
                    0,
                    None,
                    paint,
                    UiColor::WHITE,
                    scale,
                    &[damage],
                )
                .unwrap();
            let kinds = executor.command_kinds.iter().flatten();
            kinds.filter(|kind| **kind == "begin-pass").count()
        }
    }

    #[test]
    fn glass_behind_moving_content_is_blurred_once() {
        let mut setup = Setup::new();
        let passes: Vec<_> = (0..8)
            .map(|step| setup.passes(&frame(UiColor::BLUE, 100. + step as f32), 1000))
            .collect();
        assert!(passes[0] > 2, "the glass needs passes: {passes:?}");
        assert_eq!(passes[2..], [1; 6], "{passes:?}");
    }

    #[test]
    fn a_large_panel_in_the_first_frame_is_not_blurred_for_the_next_one() {
        let mut setup = Setup::new();
        let first = frame(UiColor::BLUE, 100.);
        assert!(setup.passes_for(&first, 1000, (0, 0, 400, 400)) > 2);
        assert_eq!(setup.passes(&frame(UiColor::BLUE, 101.), 1000), 1);
        assert!(setup.passes(&frame(UiColor::RED, 102.), 1000) > 2);
        // Less than a third of the target.
        let mut setup = Setup(SgfxPaintEncoder::new(800, 800, false).unwrap());
        setup.passes_for(&first, 1000, (0, 0, 800, 800));
        assert!(setup.0.still.kept.is_none());
    }

    #[test]
    fn a_change_behind_the_glass_shows() {
        let mut setup = Setup::new();
        for step in 0..5 {
            setup.passes(&frame(UiColor::BLUE, 100. + step as f32), 1000);
        }
        assert!(setup.0.still.kept.is_some());
        assert!(setup.passes(&frame(UiColor::RED, 105.), 1000) > 2);
        assert!(setup.0.still.kept.is_none());
    }

    #[test]
    fn another_scale_and_a_lost_frame_start_over() {
        let mut setup = Setup::new();
        for step in 0..5 {
            setup.passes(&frame(UiColor::BLUE, 100. + step as f32), 1000);
        }
        setup.passes(&frame(UiColor::BLUE, 105.), 1250);
        assert!(setup.0.still.kept.is_none());
        for step in 0..5 {
            setup.passes(&frame(UiColor::BLUE, 100. + step as f32), 1250);
        }
        assert!(setup.0.still.kept.is_some());
        setup.0.discard_frame();
        assert!(setup.passes(&frame(UiColor::BLUE, 106.), 1250) > 2);
    }

    #[test]
    fn a_picture_that_belongs_to_the_frame_is_not_kept() {
        use scarlet_ui_core::buffer::Buffer;
        let mut setup = Setup::new();
        for step in 0..5 {
            let mut paint = PaintContext::new();
            let mut buffer = Buffer::new(Size::new(4., 4.));
            buffer.clear(UiColor::rgb(0., step as f32 / 5., 1.));
            paint.draw_temporary_buffer(Rect::from_xywh(0., 0., 400., 400.), buffer);
            let content = frame(UiColor::BLUE, 100. + step as f32);
            paint.append_retained_at(&content, scarlet_ui_core::geometry::Point::ZERO);
            assert!(setup.passes(&paint, 1000) > 2);
        }
        assert!(setup.0.still.kept.is_none());
    }
}
