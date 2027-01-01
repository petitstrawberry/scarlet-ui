//! Meshes of transformed recordings, kept while only the transform or the
//! opacity changes. An animation then submits a matrix instead of its content.
use super::retained::protect_resources;
use super::*;
use scarlet_ui_core::{geometry::Point, renderer::DisplayList};

/// Meshes up to this size share the frame's buffer and its batches. Moving
/// their vertices costs less than separate draws.
const MAX_SHARED_VERTICES: usize = 512;
const MAX_MESHES: usize = 1024;
const MIN_BUFFER_BYTES: usize = 64 * 1024;
const MAX_MESH_BYTES: usize = 4 * 1024 * 1024;
const MAX_BUFFER_BYTES: usize = 16 * 1024 * 1024;
/// Frames after which a mesh that is not drawn gives up its memory.
const UNUSED_FRAMES: u64 = 120;

/// Recording, physical scale in it, and width of its antialiased edges.
type Key = (u64, u32, u32);

#[derive(Default)]
pub(super) struct TransformedMeshes {
    entries: BTreeMap<Key, Entry>,
    /// Buffers without an entry, their capacity in bytes, and the last frame
    /// that drew them. They are not written again in that frame.
    free_buffers: Vec<(BufferId, usize, u64)>,
    buffer_bytes: usize,
    /// Meshes recorded for the frame being lowered.
    recorded: Vec<Key>,
}

struct Entry {
    source: Weak<DisplayList>,
    used_frame: u64,
    state: State,
}

enum State {
    /// Drawn once. Most recordings that are drawn again will be many times.
    Seen,
    /// Not possible to keep. Not tried again while it stays in use.
    Rejected,
    Recorded(Mesh),
}

struct Mesh {
    draws: Vec<Draw>,
    bounds: FloatRect,
    textures: Vec<(TextureId, u64, u64)>,
    atlases: Vec<(TextureId, u64)>,
    vertices: Vertices,
    recorded_frame: u64,
    /// Whether the frame that recorded it was submitted, with its glyphs.
    submitted: bool,
}

enum Vertices {
    Shared(Vec<Vertex>),
    Buffer {
        buffer: (BufferId, usize),
        pending: Option<Vec<u8>>,
    },
}

impl TransformedMeshes {
    /// Meshes recorded since the last call.
    pub(super) fn take_recorded(&mut self) -> Vec<Key> {
        core::mem::take(&mut self.recorded)
    }

    fn release(&mut self, state: State, used_frame: u64) {
        if let State::Recorded(Mesh {
            vertices: Vertices::Buffer { buffer, .. },
            ..
        }) = state
        {
            self.free_buffers.push((buffer.0, buffer.1, used_frame));
        }
    }

    /// Drop what was not drawn in the last `frames` frames.
    fn evict(&mut self, frame: u64, frames: u64) {
        let stale = self
            .entries
            .iter()
            .filter(|(_, entry)| {
                let unused = frame.saturating_sub(entry.used_frame);
                unused >= frames || (unused > 0 && entry.source.strong_count() == 0)
            })
            .map(|(key, _)| *key)
            .collect::<Vec<_>>();
        for key in stale {
            if let Some(entry) = self.entries.remove(&key) {
                self.release(entry.state, entry.used_frame);
            }
        }
    }

    /// Free unused memory now and then.
    pub(super) fn begin_frame(&mut self, frame: u64) {
        self.recorded.clear();
        if frame.is_multiple_of(UNUSED_FRAMES) {
            self.evict(frame, UNUSED_FRAMES);
        }
    }

    fn free_buffer(&mut self, bytes: usize, frame: u64) -> Option<(BufferId, usize)> {
        let index = self
            .free_buffers
            .iter()
            .enumerate()
            .filter(|(_, (_, capacity, used))| *capacity >= bytes && *used != frame)
            .min_by_key(|(_, (_, capacity, _))| *capacity)?
            .0;
        let (buffer, capacity, _) = self.free_buffers.swap_remove(index);
        Some((buffer, capacity))
    }

    fn allocate_buffer(
        &mut self,
        table: &ResourceTable,
        bytes: usize,
        frame: u64,
    ) -> Result<Option<(BufferId, usize)>> {
        if let Some(buffer) = self.free_buffer(bytes, frame) {
            return Ok(Some(buffer));
        }
        let capacity = bytes.next_power_of_two().max(MIN_BUFFER_BYTES);
        if self.buffer_bytes + capacity > MAX_BUFFER_BYTES {
            self.evict(frame, 2);
            return Ok(self.free_buffer(bytes, frame));
        }
        let buffer = table
            .define_buffer(
                BufferDesc::new(capacity as u64, BufferUsage::VERTEX | BufferUsage::COPY_DST)
                    .map_err(|_| Error::sgfx(Stage::DefineResources))?,
            )
            .map_err(|_| Error::sgfx(Stage::DefineResources))?
            .id();
        self.buffer_bytes += capacity;
        Ok(Some((buffer, capacity)))
    }
}

impl SgfxPaintEncoder {
    /// Draw a recording inside the transform that `tessellator` just entered
    /// from its mesh. Returns false if it has to be tessellated for this frame.
    #[expect(clippy::too_many_arguments, reason = "The parts of one frame")]
    pub(super) fn draw_transformed_mesh<'frame>(
        &mut self,
        list: &'frame Arc<DisplayList>,
        scale_milli: u32,
        opacity: f32,
        tessellator: &mut Tessellator,
        draws: &mut Vec<Draw>,
        uploads: &mut Vec<TextureUpload<'frame>>,
        buffer_mappings: &mut Vec<(u64, TextureId)>,
    ) -> Result<bool> {
        let Some(map) = tessellator.single_map() else {
            return Ok(false);
        };
        if list.has_extensions() {
            return Ok(false);
        }
        let fringe = tessellator.current_fringe();
        let key = (list.identity(), scale_milli, fringe.to_bits());
        let frame = self.frame_serial;
        let first_use = match self.transformed_meshes.entries.get_mut(&key) {
            None => {
                if self.transformed_meshes.entries.len() >= MAX_MESHES {
                    self.transformed_meshes.evict(frame, 2);
                }
                if self.transformed_meshes.entries.len() < MAX_MESHES {
                    self.transformed_meshes.entries.insert(
                        key,
                        Entry {
                            source: Arc::downgrade(list),
                            used_frame: frame,
                            state: State::Seen,
                        },
                    );
                }
                return Ok(false);
            }
            Some(entry) => core::mem::replace(&mut entry.used_frame, frame) != frame,
        };
        let record = match &self.transformed_meshes.entries[&key].state {
            State::Seen => first_use,
            State::Rejected => false,
            State::Recorded(mesh) if mesh.submitted => {
                !self.resources_valid(&mesh.textures, &mesh.atlases)
            }
            // Recording it again would replace the vertices of the draws that
            // this frame already has.
            State::Recorded(mesh) if mesh.recorded_frame == frame => {
                if !self.transformed_meshes.recorded.contains(&key)
                    || !self.resources_valid(&[], &mesh.atlases)
                {
                    return Ok(false);
                }
                false
            }
            State::Recorded(_) => true,
        };
        if record
            && !self.record_transformed(
                key,
                list,
                scale_milli,
                fringe,
                tessellator,
                uploads,
                buffer_mappings,
            )?
        {
            return Ok(false);
        }
        let Some(Entry {
            state: State::Recorded(mesh),
            ..
        }) = self.transformed_meshes.entries.get(&key)
        else {
            return Ok(false);
        };
        if !tessellator.scissor_clips(mesh.bounds) {
            return Ok(false);
        }
        protect_resources(
            &mut self.buffer_textures,
            &mut self.glyph_atlases,
            &mesh.textures,
            &mesh.atlases,
            frame,
        );
        let Some(scissor) = tessellator.effective_scissor() else {
            return Ok(true);
        };
        for draw in &mesh.draws {
            match &mesh.vertices {
                Vertices::Shared(vertices) => {
                    let first = draw.geometry.first_vertex as usize;
                    let vertices = &vertices[first..first + draw.geometry.vertex_count as usize];
                    let geometry = tessellator.append_mapped(vertices, map, scissor)?;
                    push_draw(
                        draws,
                        tessellator,
                        geometry,
                        [1.0, 1.0, 1.0, opacity],
                        draw.source,
                    )?;
                }
                Vertices::Buffer { buffer, .. } => {
                    draws.try_reserve(1).map_err(|_| Error::FrameTooComplex)?;
                    draws.push(Draw {
                        geometry: GeometryRange {
                            scissor,
                            ..draw.geometry
                        },
                        vertex_buffer: Some(buffer.0),
                        map: Some(map),
                        opacity,
                        ..*draw
                    });
                }
            }
        }
        Ok(true)
    }

    #[expect(clippy::too_many_arguments, reason = "The parts of one frame")]
    fn record_transformed<'frame>(
        &mut self,
        key: Key,
        list: &'frame Arc<DisplayList>,
        scale_milli: u32,
        fringe: f32,
        tessellator: &mut Tessellator,
        uploads: &mut Vec<TextureUpload<'frame>>,
        buffer_mappings: &mut Vec<(u64, TextureId)>,
    ) -> Result<bool> {
        let bounds = FloatRect::new(0.0, 0.0, self.width as f32, self.height as f32);
        let mut recorder = Tessellator::new(scale_milli, self.width, self.height, bounds)?;
        recorder.shape_cache = core::mem::take(&mut tessellator.shape_cache);
        recorder.enter_recording(fringe);
        let mut draws = Vec::new();
        let lowered = self.lower_commands(
            list.flat_context(),
            scale_milli,
            1.0,
            &mut recorder,
            &mut draws,
            uploads,
            buffer_mappings,
        );
        tessellator.shape_cache = core::mem::take(&mut recorder.shape_cache);
        let state = match lowered {
            Ok(()) => self.transformed_mesh(recorder.vertices(), draws)?,
            // Content outside the window may need more glyphs than the atlases
            // hold. Report that only if the visible part does too.
            Err(Error::FrameTooComplex) if self.glyph_atlas_rebuild_required => {
                self.glyph_atlas_rebuild_required = false;
                State::Rejected
            }
            Err(Error::FrameTooComplex) => {
                // Drawn without a recording instead, which can fit.
                self.exceeded.set(None);
                State::Rejected
            }
            Err(error) => return Err(error),
        };
        let recorded = matches!(state, State::Recorded(_));
        if recorded {
            self.transformed_meshes.recorded.push(key);
        }
        if let Some(entry) = self.transformed_meshes.entries.get_mut(&key) {
            let old = core::mem::replace(&mut entry.state, state);
            let used_frame = entry.used_frame;
            self.transformed_meshes.release(old, used_frame);
        }
        Ok(recorded)
    }

    fn transformed_mesh(&mut self, vertices: &[Vertex], draws: Vec<Draw>) -> Result<State> {
        let bounds = vertices
            .iter()
            .fold(None, |bounds: Option<[f32; 4]>, vertex| {
                let [x, y] = vertex.position;
                Some(bounds.map_or([x, y, x, y], |[left, top, right, bottom]| {
                    [left.min(x), top.min(y), right.max(x), bottom.max(y)]
                }))
            });
        let [left, top, right, bottom] = bounds.unwrap_or_default();
        let (textures, atlases) = self.draw_resources(&draws);
        let vertices = if vertices.len() <= MAX_SHARED_VERTICES {
            Vertices::Shared(vertices.to_vec())
        } else {
            let bytes = vertices.len() * PAINT_VERTEX_STRIDE as usize;
            if bytes > MAX_MESH_BYTES {
                return Ok(State::Rejected);
            }
            let Some(buffer) =
                self.transformed_meshes
                    .allocate_buffer(&self.table, bytes, self.frame_serial)?
            else {
                return Ok(State::Rejected);
            };
            Vertices::Buffer {
                buffer,
                pending: Some(encode_paint_vertices(vertices)?),
            }
        };
        Ok(State::Recorded(Mesh {
            draws,
            bounds: FloatRect::new(left, top, right - left, bottom - top),
            textures,
            atlases,
            vertices,
            recorded_frame: self.frame_serial,
            submitted: false,
        }))
    }

    /// Upload the meshes recorded for `frame`, whose glyphs are uploaded.
    pub(super) fn submit_transformed_meshes<E: CommandExecutor>(
        &mut self,
        executor: &mut E,
        frame: &LoweredFrame<'_>,
    ) -> core::result::Result<(), FrameError<E::Error>> {
        let table = Rc::clone(&self.table);
        for key in &frame.transformed_meshes {
            let Some(Entry {
                state: State::Recorded(mesh),
                ..
            }) = self.transformed_meshes.entries.get_mut(key)
            else {
                continue;
            };
            if let Vertices::Buffer { buffer, pending } = &mut mesh.vertices
                && let Some(bytes) = pending.as_deref()
            {
                let mut encoder = CommandEncoder::new(&table);
                let target = table
                    .buffer_ref(buffer.0)
                    .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                encoder
                    .write_buffer(target, 0, bytes)
                    .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                let commands = encoder
                    .finish()
                    .map_err(|_| Error::sgfx(Stage::EncodeCommands))?;
                executor.execute(&commands).map_err(FrameError::Execution)?;
                *pending = None;
            }
            mesh.submitted = true;
        }
        Ok(())
    }
}

/// Map physical pixels of a mesh to clip space.
pub(super) fn mapped_pixel_transform(
    width: u32,
    height: u32,
    map: scarlet_ui_core::geometry::Affine,
) -> Result<Transform> {
    let (x, y) = (2.0 / width as f32, -2.0 / height as f32);
    let origin = map.apply(Point::ZERO);
    Transform::from_columns([
        map.xx * x,
        map.yx * y,
        0.0,
        0.0,
        map.xy * x,
        map.yy * y,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        origin.x * x - 1.0,
        origin.y * y + 1.0,
        0.0,
        1.0,
    ])
    .map_err(|_| Error::InvalidFrame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use scarlet_ui_core::{
        color::Color,
        geometry::{Affine, Rect},
    };
    use sgfx_core::ir::{Command, CommandBuffer};

    const CLEAR_BYTES: usize = 3 * PAINT_VERTEX_STRIDE as usize;

    #[derive(Default)]
    struct CountingExecutor {
        vertex_bytes: usize,
        fail: bool,
    }

    impl CommandExecutor for CountingExecutor {
        type Error = ();

        fn execute<'r, 'data>(
            &mut self,
            commands: &CommandBuffer<'r, 'data>,
        ) -> core::result::Result<(), ()> {
            if self.fail {
                return Err(());
            }
            for command in commands.commands() {
                if let Command::WriteBuffer { data, .. } = command {
                    self.vertex_bytes += data.len();
                }
            }
            Ok(())
        }
    }

    fn shapes(count: usize) -> Arc<DisplayList> {
        let mut paint = PaintContext::new();
        for index in 0..count {
            paint.fill_rounded_rect(
                Rect::from_xywh(index as f32, index as f32, 20., 20.),
                4.,
                Color::BLACK,
            );
        }
        paint.into_display_list()
    }

    fn draw(
        encoder: &mut SgfxPaintEncoder,
        executor: &mut CountingExecutor,
        lists: &[&Arc<DisplayList>],
        degrees: f32,
    ) -> bool {
        let mut paint = PaintContext::new();
        for list in lists {
            paint.draw_transformed(
                Affine::scale_rotate(1., 1., degrees, Point::new(50., 50.)),
                Arc::clone(list),
            );
        }
        encoder
            .encode_frame(
                executor,
                0,
                None,
                &paint,
                Color::WHITE,
                1000,
                &[(0, 0, 100, 100)],
            )
            .is_ok()
    }

    #[test]
    fn a_turning_recording_is_uploaded_once() {
        let mut encoder = SgfxPaintEncoder::new(100, 100, false).unwrap();
        let mut executor = CountingExecutor::default();
        let list = shapes(40);
        let mut written = Vec::new();
        for frame in 0..5 {
            executor.vertex_bytes = 0;
            assert!(draw(
                &mut encoder,
                &mut executor,
                &[&list, &list],
                frame as f32
            ));
            written.push(executor.vertex_bytes);
        }
        // Tessellated for one frame, then recorded once for both.
        assert!(written[1] > 512 * 40 && written[1] < written[0]);
        // The triangle that clears the frame is left.
        assert_eq!(written[2..], [CLEAR_BYTES; 3]);
    }

    #[test]
    fn a_failed_upload_is_repeated() {
        let mut encoder = SgfxPaintEncoder::new(100, 100, false).unwrap();
        let mut executor = CountingExecutor::default();
        let list = shapes(40);
        assert!(draw(&mut encoder, &mut executor, &[&list], 0.));
        executor.fail = true;
        assert!(!draw(&mut encoder, &mut executor, &[&list], 1.));
        executor.fail = false;
        executor.vertex_bytes = 0;
        assert!(draw(&mut encoder, &mut executor, &[&list], 2.));
        assert!(executor.vertex_bytes > 512 * 40);
        executor.vertex_bytes = 0;
        assert!(draw(&mut encoder, &mut executor, &[&list], 3.));
        assert_eq!(executor.vertex_bytes, CLEAR_BYTES);
    }

    #[test]
    fn unused_meshes_give_their_buffers_to_others() {
        let mut encoder = SgfxPaintEncoder::new(100, 100, false).unwrap();
        let mut executor = CountingExecutor::default();
        for count in 0..300 {
            let list = shapes(20 + count % 30);
            for turn in 0..2 {
                assert!(draw(&mut encoder, &mut executor, &[&list], turn as f32));
            }
        }
        let meshes = &encoder.transformed_meshes;
        assert!(meshes.buffer_bytes <= MAX_BUFFER_BYTES);
        assert!(meshes.entries.len() <= UNUSED_FRAMES as usize + 1);
    }
}
