//! The finished pixels of what a frame starts with, while that stays the same.
//!
//! What scrolls or moves on a panel of glass is painted after the panel. Without
//! this, the panel would be blurred again for each of these frames, although
//! nothing behind it changed.
use super::*;
use scarlet_ui_core::renderer::PaintRegion;

/// How often a frame has to start the same before its pixels are kept.
const REPEATS: u32 = 2;

#[derive(Default)]
pub(super) struct Still {
    /// The last frame, up to a command that can change without looking so.
    commands: Vec<PaintCommand>,
    background: Option<UiColor>,
    scale_milli: u32,
    /// How many frames in a row would have been cheaper with the pixels.
    repeats: u32,
    texture: Option<TextureId>,
    /// How many commands the texture shows, and where.
    kept: Option<(usize, PixelBounds)>,
}

impl Still {
    pub(super) fn invalidate(&mut self) {
        self.kept = None;
        self.commands.clear();
        self.repeats = 0;
    }

    /// Take the commands of the next frame, and return how many of them are
    /// those of the last one.
    fn advance(&mut self, commands: &[PaintCommand], background: UiColor, scale: u32) -> usize {
        if self.background != Some(background) || self.scale_milli != scale {
            self.invalidate();
            self.background = Some(background);
            self.scale_milli = scale;
        }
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
        if !spared(0..same) {
            self.still.repeats = 0;
            return Ok(false);
        }
        self.still.repeats = self.still.repeats.saturating_add(1);
        if self.still.repeats < REPEATS {
            return Ok(false);
        }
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
            let mut executor = RecordingExecutor::default();
            self.0
                .encode_frame(
                    &mut executor,
                    0,
                    None,
                    paint,
                    UiColor::WHITE,
                    scale,
                    &[(50, 80, 120, 120)],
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
        assert_eq!(passes[3..], [1; 5], "{passes:?}");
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
