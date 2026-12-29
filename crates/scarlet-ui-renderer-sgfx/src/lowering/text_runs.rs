//! Where the glyphs of a line of text are, on the screen and in an atlas.
//! Most text is the same in every frame, so there is no need to look for each
//! of its glyphs again.
use super::*;

const MAX_RUNS: usize = 1024;
/// Whole numbers up to here are exact, also when some are added.
const MAX_ORIGIN: i32 = 1 << 22;

/// A glyph relative to the origin of its text.
#[derive(Clone, Copy)]
pub(crate) struct Quad {
    pub rect: FloatRect,
    pub near: [f32; 2],
    pub far: [f32; 2],
}

pub(super) struct Run {
    /// Kept so that nothing else can get its address.
    glyphs: Arc<[RasterizedGlyph]>,
    texture: TextureId,
    generation: u64,
    pub bounds: FloatRect,
    pub quads: Vec<Quad>,
    used: u64,
}

#[derive(Default)]
pub(super) struct TextRuns {
    runs: hashbrown::HashMap<usize, Run>,
}

fn address(glyphs: &Arc<[RasterizedGlyph]>) -> usize {
    glyphs.as_ptr() as usize
}

impl TextRuns {
    /// The run of these glyphs, if all of them are still in one atlas.
    pub fn get(
        &mut self,
        glyphs: &Arc<[RasterizedGlyph]>,
        atlases: &mut [GlyphAtlas],
        frame: u64,
    ) -> Option<(TextureId, &Run)> {
        let run = self.runs.get_mut(&address(glyphs))?;
        let atlas = (atlases.iter_mut())
            .find(|atlas| atlas.texture == run.texture && atlas.generation == run.generation)?;
        atlas.used_frame = frame;
        run.used = frame;
        Some((run.texture, run))
    }

    /// Remember glyphs that have been uploaded, with their places in an atlas.
    pub fn insert(
        &mut self,
        glyphs: &Arc<[RasterizedGlyph]>,
        atlas: &GlyphAtlas,
        quads: Vec<Quad>,
        frame: u64,
    ) {
        // Without another owner nobody asks for the same glyphs again.
        let Some(first) = quads.first().filter(|_| Arc::strong_count(glyphs) > 1) else {
            return;
        };
        if self.runs.len() >= MAX_RUNS {
            self.runs.retain(|_, run| run.used + 1 >= frame);
            if self.runs.len() >= MAX_RUNS {
                self.runs.clear();
            }
        }
        let bounds = quads.iter().fold(first.rect, |bounds, quad| {
            let (x, y) = (bounds.x.min(quad.rect.x), bounds.y.min(quad.rect.y));
            let right = bounds.right().max(quad.rect.right());
            let bottom = bounds.bottom().max(quad.rect.bottom());
            FloatRect::new(x, y, right - x, bottom - y)
        });
        let run = Run {
            glyphs: Arc::clone(glyphs),
            texture: atlas.texture,
            generation: atlas.generation,
            bounds,
            quads,
            used: frame,
        };
        debug_assert_eq!(address(&run.glyphs), address(glyphs));
        self.runs.insert(address(glyphs), run);
    }
}

/// The origin of a text, unless it is too far away to add to it exactly.
pub(super) fn exact_origin(x: i32, y: i32) -> Option<[f32; 2]> {
    let is_exact = |value: i32| value.unsigned_abs() <= MAX_ORIGIN as u32;
    (is_exact(x) && is_exact(y)).then_some([x as f32, y as f32])
}
