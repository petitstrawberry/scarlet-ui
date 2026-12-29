//! Persistent geometry of rims and shadows. Background sampling remains live;
//! only what does not depend on the background is reused across frames.
use super::*;
use scarlet_ui_core::geometry::Rect;

const MAX_ENTRIES: usize = 128;
// One frame-sized GPU arena, allocated once. Recycle ranges instead of
// defining a new immutable SGFX buffer for every hover, resize or opacity.
const CAPACITY: usize = MAX_FRAME_VERTICES;

#[derive(Clone, Copy, PartialEq)]
enum Key {
    Rim([u32; 5]),
    Shadow([u32; 12]),
}

/// A rounded rectangle whose shadow is drawn.
#[derive(Clone, Copy)]
pub(super) struct Shadow {
    pub rect: Rect,
    pub radius: f32,
    pub offset: scarlet_ui_core::geometry::Offset,
    pub blur: f32,
    pub spread: f32,
}

impl Shadow {
    /// The rounded rectangles it is made of, with their part of its opacity.
    pub(super) fn layers(self) -> impl Iterator<Item = (Rect, f32, f32)> {
        let blur = self.blur.max(0.0);
        SHADOW_LAYER_WEIGHTS
            .iter()
            .enumerate()
            .map(move |(index, weight)| {
                let distance = if SHADOW_LAYER_COUNT > 1 {
                    (SHADOW_LAYER_COUNT - index - 1) as f32 / (SHADOW_LAYER_COUNT - 1) as f32
                } else {
                    0.0
                };
                let expansion = self.spread + blur * distance;
                let rect = Rect::from_xywh(
                    self.rect.origin.x + self.offset.dx - expansion,
                    self.rect.origin.y + self.offset.dy - expansion,
                    self.rect.size.width + expansion * 2.0,
                    self.rect.size.height + expansion * 2.0,
                );
                (rect, (self.radius + expansion).max(0.0), *weight)
            })
    }
}

struct Entry {
    key: Key,
    first: usize,
    count: usize,
    bounds: FloatRect,
    bytes: Vec<u8>,
    used: u64,
    uploaded: bool,
}

#[derive(Default)]
pub(super) struct OpticalCache {
    buffer: Option<BufferId>,
    entries: Vec<Entry>,
}

impl OpticalCache {
    #[cfg(test)]
    pub(super) fn pending_bytes(&self) -> Vec<u8> {
        let entries = self.entries.iter();
        entries.flat_map(|entry| entry.bytes.clone()).collect()
    }

    fn free_range(&mut self, count: usize) -> Option<usize> {
        self.entries.sort_by_key(|entry| entry.first);
        let mut first = 0;
        for entry in &self.entries {
            if entry.first - first >= count {
                return Some(first);
            }
            first = entry.first + entry.count;
        }
        (CAPACITY - first >= count).then_some(first)
    }

    fn reserve(&mut self, count: usize, frame: u64) -> Option<usize> {
        if count > CAPACITY {
            return None;
        }
        loop {
            if self.entries.len() < MAX_ENTRIES {
                if let Some(first) = self.free_range(count) {
                    return Some(first);
                }
            }
            // Draws already lowered this frame may still refer to these ranges.
            // Never overwrite them, including during nested tile submissions.
            let stale = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.used != frame)
                .min_by_key(|(_, entry)| entry.used)
                .map(|(index, _)| index)?;
            self.entries.remove(stale);
        }
    }
}

impl SgfxPaintEncoder {
    pub(super) fn cached_glass_rim(
        &mut self,
        tessellator: &mut Tessellator,
        rect: Rect,
        radius: f32,
        opacity: f32,
        scale: f32,
    ) -> Result<Option<Draw>> {
        // Preserve precise CPU clipping at rounded ancestor edges. Their
        // straight interior, like rectangular clips, can use a GPU scissor.
        if !tessellator.rim_is_uncut(rect, radius) {
            return Ok(None);
        }
        let Some(scissor) = tessellator.effective_scissor() else {
            return Ok(None);
        };
        let key = Key::Rim([
            rect.size.width.to_bits(),
            rect.size.height.to_bits(),
            radius.to_bits(),
            opacity.to_bits(),
            scale.to_bits(),
        ]);
        let index = match self.optical_entry(key) {
            Some(index) => index,
            None => {
                let mut vertices = tessellator.rim_template(rect, radius)?.as_ref().clone();
                for vertex in &mut vertices {
                    vertex.color[3] *= opacity;
                }
                let Some(index) = self.add_optical_entry(key, &vertices)? else {
                    return Ok(None);
                };
                index
            }
        };
        let offset = [rect.left() * scale, rect.top() * scale];
        Ok(Some(self.optical_draw(index, offset, scissor)))
    }

    /// The layers of a shadow as one draw. Returns `None` if they have to be
    /// tessellated for this place.
    pub(super) fn cached_shadow_mesh(
        &mut self,
        tessellator: &Tessellator,
        shadow: Shadow,
        color: [f32; 4],
        scale_milli: u32,
    ) -> Result<Option<Draw>> {
        // A recorded mesh keeps its own vertices.
        if self.recording_mesh || tessellator.is_transformed() {
            return Ok(None);
        }
        let Some((outer, radius, _)) = shadow.layers().find(|(rect, _, _)| {
            // The first one is the largest.
            rect.size.width > 0.0 && rect.size.height > 0.0
        }) else {
            return Ok(None);
        };
        if !tessellator.rim_is_uncut(outer, radius) {
            return Ok(None);
        }
        let Some(scissor) = tessellator.effective_scissor() else {
            return Ok(None);
        };
        let scale = scale_milli.max(1) as f32 / 1000.0;
        let rect = shadow.rect;
        let key = Key::Shadow(
            [
                rect.size.width,
                rect.size.height,
                shadow.radius,
                shadow.offset.dx,
                shadow.offset.dy,
                shadow.blur,
                shadow.spread,
                color[0],
                color[1],
                color[2],
                color[3],
                scale,
            ]
            .map(f32::to_bits),
        );
        let index = match self.optical_entry(key) {
            Some(index) => index,
            None => {
                // Away from the edges of a frame that holds all of it.
                let start = 8.0;
                let size = |length: f32| libm::ceilf((length + 2.0 * start) * scale) as u32;
                let (width, height) = (size(outer.size.width), size(outer.size.height));
                let place = |rect: Rect| {
                    Rect::from_xywh(
                        rect.left() - outer.left() + start,
                        rect.top() - outer.top() + start,
                        rect.size.width,
                        rect.size.height,
                    )
                };
                let area = FloatRect::new(0., 0., width as f32, height as f32);
                let mut mesh = Tessellator::new(scale_milli.max(1), width, height, area)?;
                for (rect, radius, weight) in shadow.layers() {
                    if let Some(geometry) = mesh.fill_rounded_rect(place(rect), radius)? {
                        let mut color = color;
                        color[3] *= weight;
                        mesh.color_geometry(geometry, color)?;
                    }
                }
                let mut vertices = mesh.vertices().to_vec();
                let origin = place(rect);
                for vertex in &mut vertices {
                    vertex.position[0] -= origin.left() * scale;
                    vertex.position[1] -= origin.top() * scale;
                }
                let Some(index) = self.add_optical_entry(key, &vertices)? else {
                    return Ok(None);
                };
                index
            }
        };
        let offset = [rect.left() * scale, rect.top() * scale];
        Ok(Some(self.optical_draw(index, offset, scissor)))
    }

    fn optical_entry(&self, key: Key) -> Option<usize> {
        let mut entries = self.optical_cache.entries.iter();
        entries.position(|entry| entry.key == key)
    }

    fn add_optical_entry(&mut self, key: Key, vertices: &[Vertex]) -> Result<Option<usize>> {
        if vertices.is_empty() {
            return Ok(None);
        }
        let serial = self.frame_serial;
        let Some(first) = self.optical_cache.reserve(vertices.len(), serial) else {
            return Ok(None);
        };
        if self.optical_cache.buffer.is_none() {
            self.optical_cache.buffer = Some(
                self.table
                    .define_buffer(
                        BufferDesc::new(
                            (CAPACITY * PAINT_VERTEX_STRIDE as usize) as u64,
                            BufferUsage::VERTEX | BufferUsage::COPY_DST,
                        )
                        .map_err(|_| Error::sgfx(Stage::DefineResources))?,
                    )
                    .map_err(|_| Error::sgfx(Stage::DefineResources))?
                    .id(),
            );
        }
        let bytes = encode_paint_vertices(vertices)?;
        self.optical_cache.entries.push(Entry {
            key,
            first,
            count: vertices.len(),
            bounds: retained::vertex_bounds(&bytes),
            bytes,
            used: serial,
            uploaded: false,
        });
        Ok(Some(self.optical_cache.entries.len() - 1))
    }

    fn optical_draw(&mut self, index: usize, offset: [f32; 2], scissor: PixelBounds) -> Draw {
        let entry = &mut self.optical_cache.entries[index];
        entry.used = self.frame_serial;
        Draw {
            geometry: GeometryRange {
                first_vertex: entry.first as u32,
                vertex_count: entry.count as u32,
                scissor,
            },
            source: DrawSource::Solid,
            vertex_buffer: self.optical_cache.buffer,
            offset,
            snap_phase: [0.; 2],
            map: None,
            opacity: 1.0,
            stage: 0,
        }
    }

    /// Where the vertices of a draw from this cache are.
    pub(super) fn rim_bounds(&self, draw: &Draw) -> Option<FloatRect> {
        if draw.vertex_buffer.is_none() || draw.vertex_buffer != self.optical_cache.buffer {
            return None;
        }
        let first = draw.geometry.first_vertex as usize;
        let entries = &self.optical_cache.entries;
        let entry = entries.iter().find(|entry| entry.first == first)?;
        Some(entry.bounds)
    }

    pub(super) fn submit_optical_uploads<E: CommandExecutor>(
        &mut self,
        executor: &mut E,
    ) -> core::result::Result<(), FrameError<E::Error>> {
        let pending = || {
            self.optical_cache
                .entries
                .iter()
                .filter(|entry| entry.used == self.frame_serial && !entry.uploaded)
        };
        if pending().next().is_none() {
            return Ok(());
        }
        let table = Rc::clone(&self.table);
        let buffer = table
            .buffer_ref(self.optical_cache.buffer.ok_or(Error::InvalidFrame)?)
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        let mut encoder = CommandEncoder::new(&table);
        for entry in pending() {
            encoder
                .write_buffer(
                    buffer,
                    (entry.first * PAINT_VERTEX_STRIDE as usize) as u64,
                    &entry.bytes,
                )
                .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        }
        let commands = encoder
            .finish()
            .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
        executor.execute(&commands).map_err(FrameError::Execution)?;
        for entry in &mut self.optical_cache.entries {
            if entry.used == self.frame_serial && !entry.uploaded {
                entry.uploaded = true;
                // The GPU arena now owns the reusable geometry. Keep staging
                // bytes only for uploads that still need acceptance/retry.
                entry.bytes = Vec::new();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sgfx::ir::{Command, CommandBuffer};

    #[derive(Default)]
    struct Trace {
        writes: usize,
        fail: bool,
    }
    impl CommandExecutor for Trace {
        type Error = ();
        fn execute<'r, 'data>(
            &mut self,
            commands: &CommandBuffer<'r, 'data>,
        ) -> core::result::Result<(), ()> {
            if self.fail {
                return Err(());
            }
            self.writes += commands
                .commands()
                .iter()
                .filter(|command| matches!(command, Command::WriteBuffer { .. }))
                .count();
            Ok(())
        }
    }

    fn tess(scale: u32) -> Tessellator {
        Tessellator::new(scale, 1200, 2400, FloatRect::new(0., 0., 1200., 2400.)).unwrap()
    }

    #[test]
    fn translated_warm_rim_reuses_gpu_bytes_and_preserves_live_geometry() {
        for scale in [1000, 1250, 2000, 3000] {
            let mut encoder = SgfxPaintEncoder::new(1200, 2400, false).unwrap();
            let mut tess = tess(scale);
            let factor = scale as f32 / 1000.;
            let rect = Rect::from_xywh(11.25, 75.5, 360., 56.);
            encoder.advance_frame_serial();
            let cold = encoder
                .cached_glass_rim(&mut tess, rect, 28., 0.8, factor)
                .unwrap()
                .unwrap();
            let bytes = encoder.optical_cache.entries[0].bytes.clone();
            let mut trace = Trace::default();
            encoder.submit_optical_uploads(&mut trace).unwrap();
            assert_eq!(trace.writes, 1);
            assert!(
                encoder.optical_cache.entries[0].bytes.is_empty(),
                "accepted GPU uploads must release their CPU staging copy"
            );
            encoder.advance_frame_serial();
            let rect = Rect::from_xywh(13.75, 23.25, 360., 56.);
            let warm = encoder
                .cached_glass_rim(&mut tess, rect, 28., 0.8, factor)
                .unwrap()
                .unwrap();
            encoder.submit_optical_uploads(&mut trace).unwrap();
            assert_eq!(
                trace.writes, 1,
                "scrolling must not upload the same contour again"
            );
            assert_eq!(cold.vertex_buffer, warm.vertex_buffer);
            assert_eq!(cold.geometry.first_vertex, warm.geometry.first_vertex);
            assert!(
                tess.vertices().is_empty(),
                "cached rims must not spend the live frame vertex budget"
            );
            let mut live = self::tess(scale);
            live.glass_rim(rect, 28., 0.8).unwrap();
            let translated = bytes
                .chunks_exact(PAINT_VERTEX_STRIDE as usize)
                .map(|bytes| {
                    let f = |start| f32::from_le_bytes(bytes[start..start + 4].try_into().unwrap());
                    Vertex {
                        position: [f(0) + warm.offset[0], f(4) + warm.offset[1]],
                        color: [f(16), f(20), f(24), f(28)],
                        tex_coord: [0.; 2],
                    }
                })
                .collect::<Vec<_>>();
            // Translation can collapse tiny local triangles at f32 precision.
            // Those remain harmless GPU degenerates. The live CPU path drops
            // them; every nondegenerate triangle must still be identical.
            let visible = translated
                .chunks_exact(3)
                .filter(|triangle| {
                    let p = |i: usize, axis: usize| f64::from(triangle[i].position[axis]);
                    (p(1, 0) - p(0, 0)) * (p(2, 1) - p(0, 1))
                        != (p(1, 1) - p(0, 1)) * (p(2, 0) - p(0, 0))
                })
                .flatten()
                .collect::<Vec<_>>();
            assert_eq!(visible.len(), live.vertices().len());
            for (cached, vertex) in visible.iter().zip(live.vertices()) {
                assert_eq!(cached.position, vertex.position);
                assert_eq!(cached.color, vertex.color);
            }
        }
    }

    #[test]
    fn rounded_clips_keep_precise_cpu_geometry_and_opacity_does_not_alias() {
        let mut encoder = SgfxPaintEncoder::new(1200, 2400, false).unwrap();
        let rect = Rect::from_xywh(10., 10., 160., 36.);
        let mut clipped = tess(2000);
        clipped
            .push_clip(Rect::from_xywh(0., 0., 180., 36.), 12.)
            .unwrap();
        assert!(
            encoder
                .cached_glass_rim(&mut clipped, rect, 12., 1., 2.)
                .unwrap()
                .is_none()
        );
        assert!(encoder.optical_cache.entries.is_empty());
        let mut plain = tess(2000);
        for opacity in [0.5, 1.] {
            encoder
                .cached_glass_rim(&mut plain, rect, 12., opacity, 2.)
                .unwrap()
                .unwrap();
        }
        assert_eq!(encoder.optical_cache.entries.len(), 2);
        assert_ne!(
            encoder.optical_cache.entries[0].bytes,
            encoder.optical_cache.entries[1].bytes
        );
    }

    #[test]
    fn material_sized_clip_is_cached_as_drawn_live() {
        for scale in [1000, 1250, 1333, 2000, 3000] {
            let mut encoder = SgfxPaintEncoder::new(1200, 2400, false).unwrap();
            let mut clipped = tess(scale);
            let rect = Rect::from_xywh(0., 0., 360., 56.);
            clipped.push_clip(rect, 28.).unwrap();
            let draw = encoder
                .cached_glass_rim(&mut clipped, rect, 28., 1., scale as f32 / 1000.)
                .unwrap()
                .unwrap();
            assert!(clipped.vertices().is_empty());
            let mut live = tess(scale);
            live.push_clip(rect, 28.).unwrap();
            live.glass_rim(rect, 28., 1.).unwrap();
            assert_eq!(draw.geometry.vertex_count as usize, live.vertices().len());
            assert_eq!(
                encoder.optical_cache.entries[0].bytes,
                encode_paint_vertices(live.vertices()).unwrap()
            );
        }
    }

    #[test]
    fn rounded_container_interior_keeps_rims_on_the_gpu() {
        let mut encoder = SgfxPaintEncoder::new(1200, 2400, false).unwrap();
        let mut tess = tess(2000);
        tess.push_clip(Rect::from_xywh(4., 190., 492., 300.), 20.)
            .unwrap();
        let rect = Rect::from_xywh(16., 256., 130., 36.);
        assert!(
            encoder
                .cached_glass_rim(&mut tess, rect, 12., 1., 2.)
                .unwrap()
                .is_some()
        );
        assert!(tess.vertices().is_empty());
        let corner = Rect::from_xywh(6., 192., 130., 36.);
        assert!(
            encoder
                .cached_glass_rim(&mut tess, corner, 12., 1., 2.)
                .unwrap()
                .is_none(),
            "a rim that crosses a rounded corner must retain precise polygon clipping"
        );
    }

    #[test]
    fn rejected_upload_is_retried_and_resize_recycles_one_bounded_arena() {
        let mut encoder = SgfxPaintEncoder::new(1200, 2400, false).unwrap();
        let mut tess = tess(3000);
        let mut buffer = None;
        for frame in 0..80 {
            encoder.advance_frame_serial();
            let draw = encoder
                .cached_glass_rim(
                    &mut tess,
                    Rect::from_xywh(0., 0., 180. + frame as f32, 56.),
                    28.,
                    1.,
                    3.,
                )
                .unwrap()
                .unwrap();
            if frame == 0 {
                buffer = draw.vertex_buffer;
                assert!(
                    encoder
                        .submit_optical_uploads(&mut Trace {
                            fail: true,
                            ..Trace::default()
                        })
                        .is_err()
                );
                assert!(!encoder.optical_cache.entries[0].uploaded);
            }
            assert_eq!(buffer, draw.vertex_buffer);
            let mut trace = Trace::default();
            encoder.submit_optical_uploads(&mut trace).unwrap();
            assert_eq!(trace.writes, 1);
            assert!(encoder.optical_cache.entries.len() <= MAX_ENTRIES);
            assert!(
                encoder
                    .optical_cache
                    .entries
                    .iter()
                    .map(|e| e.count)
                    .sum::<usize>()
                    <= CAPACITY
            );
            let mut ranges = encoder
                .optical_cache
                .entries
                .iter()
                .map(|e| (e.first, e.first + e.count))
                .collect::<Vec<_>>();
            ranges.sort_unstable();
            assert!(ranges.windows(2).all(|r| r[0].1 <= r[1].0));
            assert!(ranges.last().unwrap().1 <= CAPACITY);
        }
    }

    #[test]
    fn current_frame_ranges_are_never_recycled_under_pressure() {
        let mut cache = OpticalCache::default();
        cache.entries.push(Entry {
            key: Key::Rim([0; 5]),
            first: 0,
            count: CAPACITY,
            bounds: FloatRect::new(0., 0., 0., 0.),
            bytes: Vec::new(),
            used: 9,
            uploaded: true,
        });
        assert_eq!(cache.reserve(3, 9), None);
        assert_eq!(cache.reserve(3, 10), Some(0));
    }

    /// The bounds of triangles, their area, and that weighted by opacity.
    /// Rounding can add or drop slivers, so single vertices need not match.
    fn summary(bytes: &[u8], offset: [f32; 2]) -> [f32; 6] {
        let float = |bytes: &[u8]| f32::from_le_bytes(bytes.try_into().unwrap());
        let floats: Vec<f32> = bytes.chunks(4).map(float).collect();
        let mut result = [f32::MAX, f32::MAX, f32::MIN, f32::MIN, 0., 0.];
        for triangle in floats.chunks(PAINT_VERTEX_STRIDE as usize / 4 * 3) {
            let vertex = |index: usize| &triangle[index * PAINT_VERTEX_STRIDE as usize / 4..];
            let point = |index| {
                let vertex = vertex(index);
                [vertex[0] + offset[0], vertex[1] + offset[1]]
            };
            for [x, y] in [point(0), point(1), point(2)] {
                result[0] = result[0].min(x);
                result[1] = result[1].min(y);
                result[2] = result[2].max(x);
                result[3] = result[3].max(y);
            }
            let [a, b, c] = [vertex(0), vertex(1), vertex(2)];
            let area = ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() / 2.;
            result[4] += area;
            result[5] += area * (a[7] + b[7] + c[7]) / 3.;
        }
        result
    }

    #[test]
    fn a_moving_shadow_is_uploaded_once_and_covers_the_same() {
        let shadow = |x: f32, y: f32| Shadow {
            rect: Rect::from_xywh(x, y, 90., 28.),
            radius: 14.,
            offset: scarlet_ui_core::geometry::Offset::new(0., 2.),
            blur: 6.,
            spread: 0.,
        };
        let color = [0.1, 0.2, 0.3, 0.4];
        for scale in [1000, 1250, 2000] {
            let mut encoder = SgfxPaintEncoder::new(1200, 2400, false).unwrap();
            let mut trace = Trace::default();
            let mut vertices = Vec::new();
            for step in 0..4 {
                encoder.advance_frame_serial();
                let shadow = shadow(40.25, 300. - 7.3 * step as f32);
                let draw = encoder
                    .cached_shadow_mesh(&tess(scale), shadow, color, scale)
                    .unwrap()
                    .unwrap();
                if step == 0 {
                    vertices = encoder.optical_cache.entries[0].bytes.clone();
                }
                encoder.submit_optical_uploads(&mut trace).unwrap();
                assert_eq!(trace.writes, 1);

                let mut live = tess(scale);
                for (rect, radius, weight) in shadow.layers() {
                    let geometry = live.fill_rounded_rect(rect, radius).unwrap().unwrap();
                    let color = [color[0], color[1], color[2], color[3] * weight];
                    live.color_geometry(geometry, color).unwrap();
                }
                let live = encode_paint_vertices(live.vertices()).unwrap();
                let (cached, live) = (summary(&vertices, draw.offset), summary(&live, [0.; 2]));
                for (cached, live) in cached.into_iter().zip(live) {
                    assert!(
                        (cached - live).abs() <= 0.01 + live.abs() * 0.0001,
                        "{cached} {live} {scale}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_shadow_cut_by_a_round_corner_is_not_reused() {
        let mut encoder = SgfxPaintEncoder::new(1200, 2400, false).unwrap();
        let mut tess = tess(1000);
        tess.push_clip(Rect::from_xywh(0., 0., 300., 300.), 40.)
            .unwrap();
        let shadow = Shadow {
            rect: Rect::from_xywh(4., 4., 90., 28.),
            radius: 14.,
            offset: scarlet_ui_core::geometry::Offset::new(0., 2.),
            blur: 6.,
            spread: 0.,
        };
        let draw = encoder.cached_shadow_mesh(&tess, shadow, [1.; 4], 1000);
        assert!(draw.unwrap().is_none());
    }
}
