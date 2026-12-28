//! Shared-image lifecycle and ScarletUI paint-backend integration.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
#[cfg(feature = "std")]
use std::time::Instant;

use scarlet_ui_core::color::Color;
use scarlet_ui_core::compositor::DamageRect;
use scarlet_ui_core::error::{RenderFailure, RenderFailureKind};
use scarlet_ui_core::geometry::{Rect, Size};
use scarlet_ui_core::renderer::{BackendFrame, PaintBackend, PaintContext};
use scarlet_ui_renderer_sgfx::{FrameError, FrameExecutor, FrameSubmissionError, SgfxPaintEncoder};
use sgfx::backend::{CompletionStatus, SubmitError};
use sgfx::{BackendKind, Context, Device, MappedTargetSession};

use crate::{
    SgfxBufferIdentity, SgfxCommitToken, SgfxFrameSink, SgfxSinkError, SgfxSinkStatus,
    shared_image::SharedImageSource,
};

/// Default Scarlet graphics device used by the UI platform integration.
pub const DEFAULT_GPU_DEVICE: &str = "/dev/gpu0";

// SWS retains the last presented client image until a replacement reaches the
// compositor. Two targets therefore serialize rendering behind that release
// and can turn a narrowly missed 60 Hz deadline into a stable 30 Hz cadence.
// Four targets allow CPU encoding, GPU execution and SWS presentation to overlap
// without reusing an image until both GPU completion and compositor release.
const PRESENTATION_SLOT_COUNT: usize = 4;

/// SGFX/SWS integration operation that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// Opening the graphics device.
    OpenDevice,
    /// Creating the graphics context.
    CreateContext,
    /// Creating or mapping the platform target session.
    CreateSession,
    /// Encoding or executing the portable command stream.
    Render,
    /// Registering a shared image with SWS.
    RegisterImage,
    /// Importing an external image used by a canvas.
    ImportExternalImage,
    /// Waiting for an SWS-retained image.
    WaitForRelease,
    /// Establishing GPU retirement before handing an image to SWS.
    WaitForGpu,
    /// Committing an image to SWS.
    CommitImage,
    /// Destroying a retired image registration.
    DestroyImage,
}

/// Error returned by the SWS SGFX paint backend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// An SGFX facade operation failed.
    Sgfx(Stage),
    /// An operation failed with its backend diagnostic preserved.
    Diagnostic {
        stage: Stage,
        operation: &'static str,
        cause: String,
    },
    /// A portable ScarletUI encoding or execution operation failed.
    Render,
    /// A discarded frame with an explicit recovery classification and cause.
    FrameNotPresented(RenderFailure),
    /// An SWS sink operation failed.
    Sink { stage: Stage, source: SgfxSinkError },
    /// All target leases are occupied; no work for this frame was accepted.
    Deferred,
    /// A frame dimension or lifecycle transition was invalid.
    InvalidFrame,
    /// The allocation-generation counter was exhausted.
    GenerationExhausted,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sgfx(stage) => write!(formatter, "SGFX operation failed at {stage:?}"),
            Self::Diagnostic {
                stage,
                operation,
                cause,
            } => {
                write!(formatter, "SGFX {operation} failed at {stage:?}: {cause}")
            }
            Self::Render => formatter.write_str("ScarletUI SGFX rendering failed"),
            Self::FrameNotPresented(failure) => failure.fmt(formatter),
            Self::Sink { stage, source } => {
                write!(formatter, "SGFX sink failed at {stage:?}: {source}")
            }
            Self::Deferred => formatter.write_str("presentation target temporarily unavailable"),
            Self::InvalidFrame => formatter.write_str("invalid ScarletUI frame"),
            Self::GenerationExhausted => formatter.write_str("SGFX buffer generation exhausted"),
        }
    }
}

fn diagnostic(stage: Stage, operation: &'static str, source: impl fmt::Debug) -> Error {
    Error::Diagnostic {
        stage,
        operation,
        cause: format!("{source:?}"),
    }
}

fn log_render_error(error: &Error) {
    #[cfg(feature = "std")]
    std::println!("[ScarletUI SGFX] frame failed: {error}");
    #[cfg(not(feature = "std"))]
    scarlet_std::println!("[ScarletUI SGFX] frame failed: {error}");
}

/// Result returned by the SWS SGFX paint backend.
pub type Result<T> = core::result::Result<T, Error>;

#[derive(Clone, Copy)]
struct SlotState {
    registered: Option<SgfxBufferIdentity>,
    retained: Option<SgfxCommitToken>,
    needs_full_commit: bool,
    content_valid: bool,
    stale_damage: Option<DamageRect>,
}

impl SlotState {
    const fn new() -> Self {
        Self {
            registered: None,
            retained: None,
            needs_full_commit: true,
            content_valid: false,
            stale_damage: None,
        }
    }

    fn can_redraw_without_copy(&self, areas: &[DamageRect], full: DamageRect) -> bool {
        areas.contains(&full)
            || (self.content_valid
                && self
                    .stale_damage
                    .is_none_or(|stale| areas.iter().any(|area| damage_contains(*area, stale))))
    }
}

struct RetiredGeneration {
    // The SGFX-owned session retains its physical images and cache together.
    // It must outlive every SWS registration and retained use below.
    session: MappedTargetSession,
    identities: [Option<SgfxBufferIdentity>; PRESENTATION_SLOT_COUNT],
    retained: [Option<SgfxCommitToken>; PRESENTATION_SLOT_COUNT],
}

/// Native SGFX implementation of ScarletUI's backend-neutral paint contract.
///
/// This platform object owns SWS presentation policy and alternates between
/// four images. The physical image/resource/context/queue association
/// is owned by [`MappedTargetSession`], and command execution is delegated to
/// its backend-owned executor.
pub struct SgfxPaintBackend<S> {
    sink: S,
    // Rust drops fields in declaration order. Keep every session that owns
    // physical resources ahead of the context that created it.
    encoder: Option<SgfxPaintEncoder>,
    session: Option<MappedTargetSession>,
    retired: Vec<RetiredGeneration>,
    context: Context,
    slots: [SlotState; PRESENTATION_SLOT_COUNT],
    scale_milli: u32,
    physical_width: u32,
    physical_height: u32,
    generation: u32,
    compositor_epoch: Option<u32>,
    next_slot: usize,
    front_slot: Option<usize>,
    supports_depth: bool,
    supports_programmable: bool,
    backend_kind: BackendKind,
    render_failed: bool,
    full_redraw_required: bool,
    backing_invalidated: bool,
    #[cfg(feature = "std")]
    profiling: bool,
    #[cfg(feature = "std")]
    damage_trace: bool,
}

impl<S: SgfxFrameSink> SgfxPaintBackend<S> {
    /// Open the default GPU and initialize the shared presentation images.
    ///
    /// # Arguments
    ///
    /// * `sink` - SWS frame sink sharing the window's accepted connection.
    /// * `size` - Initial logical target size.
    /// * `scale_milli` - Initial physical output scale.
    ///
    /// # Returns
    ///
    /// A ready backend, or an SGFX/session/SWS initialization error.
    pub fn new(sink: S, size: Size, scale_milli: u32) -> Result<Self> {
        Self::with_device_path(sink, size, scale_milli, DEFAULT_GPU_DEVICE)
    }

    /// Open an explicit GPU device and initialize the shared images.
    ///
    /// # Arguments
    ///
    /// * `sink` - SWS frame sink sharing the window's accepted connection.
    /// * `size` - Initial logical target size.
    /// * `scale_milli` - Initial physical output scale.
    /// * `device_path` - Scarlet graphics device path.
    ///
    /// # Returns
    ///
    /// A ready backend, or an SGFX/session/SWS initialization error.
    pub fn with_device_path(
        sink: S,
        size: Size,
        scale_milli: u32,
        device_path: &str,
    ) -> Result<Self> {
        let device = Device::open(device_path).map_err(|_| Error::Sgfx(Stage::OpenDevice))?;
        let capabilities = device.capabilities();
        let backend_kind = device.backend();
        if !capabilities.supports_rendering() || !capabilities.supports_presentation() {
            return Err(Error::Sgfx(Stage::OpenDevice));
        }
        let context = device
            .create_context()
            .map_err(|_| Error::Sgfx(Stage::CreateContext))?;
        let (physical_width, physical_height) = physical_dimensions(size, scale_milli)?;
        let mut backend = Self {
            sink,
            encoder: None,
            session: None,
            retired: Vec::new(),
            context,
            slots: [SlotState::new(); PRESENTATION_SLOT_COUNT],
            scale_milli: scale_milli.max(1),
            physical_width,
            physical_height,
            generation: 1,
            compositor_epoch: None,
            next_slot: 0,
            front_slot: None,
            supports_depth: capabilities.supports_depth(),
            supports_programmable: capabilities.supports_programmable_graphics(),
            backend_kind,
            render_failed: false,
            full_redraw_required: false,
            backing_invalidated: false,
            #[cfg(feature = "std")]
            profiling: std::env::var("SCARLET_UI_PROFILE").as_deref() == Ok("1"),
            #[cfg(feature = "std")]
            damage_trace: super::damage_trace::enabled(),
        };
        backend.initialize_shared_images()?;
        Ok(backend)
    }

    /// Borrow the platform frame sink.
    ///
    /// # Returns
    ///
    /// Shared reference to the sink.
    pub const fn sink(&self) -> &S {
        &self.sink
    }

    /// Return the complete SGFX backend selected for this platform renderer.
    ///
    /// # Returns
    ///
    /// Stable backend identity selected by the SGFX frontend.
    pub const fn backend_kind(&self) -> BackendKind {
        self.backend_kind
    }

    /// Mutably borrow the platform frame sink.
    ///
    /// # Returns
    ///
    /// Mutable reference to the sink.
    pub fn sink_mut(&mut self) -> &mut S {
        &mut self.sink
    }

    /// Consume the backend and return its platform frame sink.
    ///
    /// The final front image is not synchronously waited here; SWS window
    /// teardown owns that final cleanup and therefore cannot deadlock waiting
    /// for a replacement commit.
    ///
    /// # Returns
    ///
    /// The owned frame sink.
    pub fn into_sink(self) -> S {
        self.sink
    }

    fn initialize_shared_images(&mut self) -> Result<()> {
        self.refresh_compositor_epoch()?;
        self.ensure_session()?;
        for slot in 0..PRESENTATION_SLOT_COUNT {
            let identity = self.identity(slot)?;
            let target = self
                .encoder
                .as_ref()
                .and_then(|encoder| encoder.target_texture(slot))
                .ok_or(Error::InvalidFrame)?;
            let image = self
                .session
                .as_ref()
                .ok_or(Error::InvalidFrame)?
                .image(target)
                .map_err(|source| {
                    diagnostic(Stage::CreateSession, "resolve target image", source)
                })?;
            if let Err(source) = self.sink.register_shared_image(identity, image) {
                for state in &mut self.slots {
                    if let Some(registered) = state.registered.take() {
                        let _ = self.sink.destroy_shared_image(registered);
                    }
                }
                return Err(Error::Sink {
                    stage: Stage::RegisterImage,
                    source,
                });
            }
            self.slots[slot].registered = Some(identity);
        }
        Ok(())
    }

    fn import_external_textures(&mut self, paint: &PaintContext<'_>) -> Result<()> {
        let retired = self
            .encoder
            .as_ref()
            .ok_or(Error::InvalidFrame)?
            .unused_external_textures(paint);
        let retired_count = retired.len();
        for (texture, bound) in retired {
            if bound {
                self.session
                    .as_mut()
                    .ok_or(Error::InvalidFrame)?
                    .release_imported_texture(texture)
                    .map_err(|source| {
                        diagnostic(
                            Stage::ImportExternalImage,
                            "release imported texture",
                            source,
                        )
                    })?;
            }
            self.encoder
                .as_mut()
                .ok_or(Error::InvalidFrame)?
                .retire_external_texture(texture)
                .map_err(|source| {
                    diagnostic(
                        Stage::ImportExternalImage,
                        "retire external texture",
                        source,
                    )
                })?;
        }
        let pending = self
            .encoder
            .as_mut()
            .ok_or(Error::InvalidFrame)?
            .prepare_external_textures(paint)
            .map_err(|source| {
                diagnostic(
                    Stage::ImportExternalImage,
                    "prepare external textures",
                    source,
                )
            })?;
        let pending_count = pending.len();
        for binding in pending {
            let source = binding
                .source()
                .as_any()
                .downcast_ref::<SharedImageSource>()
                .ok_or_else(|| {
                    diagnostic(
                        Stage::ImportExternalImage,
                        "resolve shared image",
                        "unsupported external texture source",
                    )
                })?;
            let handle = source.duplicate_handle().map_err(|source| {
                diagnostic(
                    Stage::ImportExternalImage,
                    "duplicate shared image handle",
                    source,
                )
            })?;
            let raw_handle = handle.as_raw();
            let session = self.session.as_mut().ok_or(Error::InvalidFrame)?;
            let operation = if source.conversion.is_some() {
                "import NV12 image"
            } else {
                "import BGRA image"
            };
            let imported = if let Some(conversion) = source.conversion {
                session.import_ycbcr_texture(binding.texture(), handle, conversion)
            } else {
                session.import_shared_bgra_texture(binding.texture(), handle)
            };
            if let Err(error) = imported {
                // Binding preparation skips external_bound entries. Preserve
                // the exact unbound/recycled logical slot and the transferred
                // handle on failure; the import already consumed that handle.
                let descriptor = self.encoder.as_ref().map(|encoder| {
                    let table = encoder.resource_table();
                    table
                        .texture_ref(binding.texture())
                        .and_then(|id| table.texture(id))
                });
                return Err(Error::Diagnostic {
                    stage: Stage::ImportExternalImage,
                    operation,
                    cause: format!(
                        "{error:?}; texture={:?} transferred_handle={raw_handle} descriptor={descriptor:?} external_cache=unbound session_generation={} frame_extent={}x{} pending_imports={pending_count} retired_imports={retired_count}",
                        binding.texture(),
                        self.generation,
                        self.physical_width,
                        self.physical_height,
                    ),
                });
            }
            self.encoder
                .as_mut()
                .ok_or(Error::InvalidFrame)?
                .mark_external_texture_bound(binding.texture())
                .map_err(|source| {
                    diagnostic(
                        Stage::ImportExternalImage,
                        "mark external texture bound",
                        source,
                    )
                })?;
        }
        Ok(())
    }

    /// Render and atomically commit one frame.
    ///
    /// # Arguments
    ///
    /// * `paint` - Backend-neutral paint list and borrowed source buffers.
    /// * `background` - Straight-alpha clear color.
    /// * `physical_damage` - Physical presentation damage, or `None` for full.
    ///
    /// # Returns
    ///
    /// Success after accepting the frame for ordered presentation. Tracked
    /// receipts can retire on the sink's worker while the UI encodes another
    /// frame. Only completed frames reach SWS; release remains required for reuse.
    /// Adreno retains its explicit legacy synchronous path until it supports
    /// tracked submission. An empty damage slice is an idle frame and issues
    /// no protocol request. Recoverable rejection discards this frame, retires
    /// its accepted prefix, and preserves the previous display. The next frame
    /// is fully repainted; rejected commands are never automatically replayed.
    /// Partial submission/completion failure poisons this backend; an uncertain
    /// target is never committed or rendered into again.
    pub fn render_and_commit(
        &mut self,
        paint: &PaintContext<'_>,
        background: Color,
        physical_damage: Option<&[DamageRect]>,
    ) -> Result<()> {
        #[cfg(feature = "std")]
        let timing_enabled = self.profiling || self.damage_trace;
        #[cfg(feature = "std")]
        let trace_input = (physical_damage, self.full_redraw_required);
        #[cfg(feature = "std")]
        let profile_started = timing_enabled.then(Instant::now);
        if self.render_failed {
            return Err(Error::FrameNotPresented(RenderFailure {
                kind: RenderFailureKind::RecoveryRequired,
                reason: "an earlier GPU failure requires backend recreation".into(),
            }));
        }
        let physical_damage = if self.full_redraw_required {
            None
        } else {
            physical_damage
        };
        let render_areas = self.render_areas(physical_damage)?;
        if render_areas.is_empty() {
            return Ok(());
        }
        self.refresh_compositor_epoch()?;
        self.ensure_session()?;

        #[cfg(feature = "std")]
        let profile_prepared = timing_enabled.then(Instant::now);

        let slot = self.acquire_slot()?;
        let identity = self.identity(slot)?;
        self.import_external_textures(paint)?;
        #[cfg(feature = "std")]
        let profile_released = timing_enabled.then(Instant::now);
        // A released image can already be current outside this frame's damage.
        // Track changes since each slot's last commit and skip the whole-image
        // copy when this repaint covers every stale pixel. Do not expand the
        // repaint: the caller's paint list may cover only its supplied damage.
        let copy_from =
            if self.slots[slot].can_redraw_without_copy(&render_areas, self.full_bounds()) {
                None
            } else {
                match self.front_slot {
                    Some(front) if front != slot => Some(front),
                    _ => return Err(Error::InvalidFrame),
                }
            };
        #[cfg(feature = "std")]
        let trace_slot = self.slots[slot];
        // An accepted prefix may modify this image even if encoding, waiting,
        // or publication later fails. Only a successful commit validates it.
        self.slots[slot].content_valid = false;

        #[cfg(feature = "std")]
        let profile_encoded;
        let mut submissions = Vec::new();
        {
            let encoder = self.encoder.as_mut().ok_or(Error::InvalidFrame)?;
            let session = self.session.as_mut().ok_or(Error::InvalidFrame)?;
            if sgfx::backend::CommandSubmitter::supports_async_submission(&session.executor()) {
                let mut executor = FrameExecutor::new(session.executor());
                if let Err(error) = encoder.encode_frame(
                    &mut executor,
                    slot,
                    copy_from,
                    paint,
                    background,
                    self.scale_milli,
                    &render_areas,
                ) {
                    let recoverable = match &error {
                        FrameError::Lowering(_)
                        | FrameError::Execution(FrameSubmissionError::OutOfMemory) => {
                            Some(RenderFailureKind::Rejected)
                        }
                        FrameError::Execution(FrameSubmissionError::Submit(SubmitError::Busy)) => {
                            Some(RenderFailureKind::Busy)
                        }
                        FrameError::Execution(FrameSubmissionError::Submit(
                            SubmitError::Rejected(source),
                        )) if source.is_recoverable_rejection() => {
                            Some(RenderFailureKind::Rejected)
                        }
                        _ => None,
                    };
                    let retirement = recoverable.map(|_| executor.discard());
                    let kind = if matches!(retirement, Some(Ok(CompletionStatus::Complete))) {
                        encoder.discard_frame();
                        self.full_redraw_required = true;
                        self.slots[slot].needs_full_commit = true;
                        recoverable.unwrap_or(RenderFailureKind::RecoveryRequired)
                    } else {
                        self.render_failed = true;
                        RenderFailureKind::RecoveryRequired
                    };
                    return Err(Error::FrameNotPresented(RenderFailure {
                        kind,
                        reason: format!(
                            "{}; discarded-prefix retirement: {retirement:?}",
                            encoder.failure_reason(&error),
                        ),
                    }));
                }
                #[cfg(feature = "std")]
                {
                    profile_encoded = timing_enabled.then(Instant::now);
                }
                submissions = executor.into_submissions().map_err(|error| {
                    self.render_failed = true;
                    Error::FrameNotPresented(RenderFailure {
                        kind: RenderFailureKind::RecoveryRequired,
                        reason: format!("SGFX frame receipt transfer failed: {error:?}"),
                    })
                })?;
            } else {
                // Older kernels can expose synchronous queues. Select that
                // path from the negotiated capability, not the backend name.
                let mut executor = session.executor();
                encoder
                    .encode_frame(
                        &mut executor,
                        slot,
                        copy_from,
                        paint,
                        background,
                        self.scale_milli,
                        &render_areas,
                    )
                    .map_err(|error| {
                        self.render_failed = true;
                        Error::FrameNotPresented(RenderFailure {
                            kind: RenderFailureKind::RecoveryRequired,
                            reason: format!("untracked frame failed: {error}"),
                        })
                    })?;
                #[cfg(feature = "std")]
                {
                    // Synchronous backends include GPU completion in encoding.
                    profile_encoded = timing_enabled.then(Instant::now);
                }
            }
        }
        #[cfg(feature = "std")]
        let profile_completed = timing_enabled.then(Instant::now);

        // GPU work is already accepted. A registration/handoff failure must
        // never leave this backend eligible to reuse an untracked target.
        self.render_failed = true;

        if self.slots[slot].registered != Some(identity) {
            let target = self
                .encoder
                .as_ref()
                .and_then(|encoder| encoder.target_texture(slot))
                .ok_or(Error::InvalidFrame)?;
            let image = self
                .session
                .as_ref()
                .ok_or(Error::InvalidFrame)?
                .image(target)
                .map_err(|source| {
                    diagnostic(Stage::CreateSession, "resolve target image", source)
                })?;
            self.sink
                .register_shared_image(identity, image)
                .map_err(|source| Error::Sink {
                    stage: Stage::RegisterImage,
                    source,
                })?;
            self.slots[slot].registered = Some(identity);
        }
        let damage = self.commit_damage(slot, physical_damage)?;
        let retained = self
            .sink
            .commit_tracked_image(
                identity,
                &damage,
                submissions,
                scarlet_ui_renderer_sgfx::external_frame_leases(paint),
            )
            .map_err(|source| Error::Sink {
                stage: Stage::CommitImage,
                source,
            })?;
        #[cfg(feature = "std")]
        if self.damage_trace {
            use std::fmt::Write as _;
            let handed_off = Instant::now();
            super::damage_trace::record(
                self.sink.window_id(),
                "backend",
                Some(retained.commit_serial),
                false,
                |out| {
                    let _ = write!(
                        out,
                        "\tevent=enqueue\tbuffer={}\tgen={}\tepoch={}\tserial={}\tslot={}\tw={}\th={}\tinput_none={}\tforced_full={}\tfull_before={}\tfull_after=0\tcontent_before={}\tcopy_from={}\tinput_count={}\trender_count={}\tcommit_count={}",
                        identity.buffer_id,
                        identity.generation,
                        identity.compositor_epoch,
                        retained.commit_serial,
                        slot,
                        self.physical_width,
                        self.physical_height,
                        u8::from(trace_input.0.is_none()),
                        u8::from(trace_input.1),
                        u8::from(trace_slot.needs_full_commit),
                        u8::from(trace_slot.content_valid),
                        copy_from.map_or(-1, |i| i as i32),
                        trace_input.0.map_or(0, |r| r.len()),
                        render_areas.len(),
                        damage.len()
                    );
                    if let (
                        Some(start),
                        Some(prepared),
                        Some(released),
                        Some(encoded),
                        Some(completed),
                    ) = (
                        profile_started,
                        profile_prepared,
                        profile_released,
                        profile_encoded,
                        profile_completed,
                    ) {
                        let _ = write!(
                            out,
                            "\tprepare_us={}\tacquire_import_us={}\tencode_submit_us={}\treceipt_transfer_us={}\tqueue_handoff_us={}",
                            prepared.duration_since(start).as_micros(),
                            released.duration_since(prepared).as_micros(),
                            encoded.duration_since(released).as_micros(),
                            completed.duration_since(encoded).as_micros(),
                            handed_off.duration_since(completed).as_micros()
                        );
                    }
                    for (name, rects) in [
                        ("input", trace_input.0.unwrap_or(&[])),
                        ("render", render_areas.as_slice()),
                        ("commit", damage.as_slice()),
                    ] {
                        super::damage_trace::rects(
                            out,
                            name,
                            rects
                                .iter()
                                .map(|&(x, y, w, h)| (i64::from(x), i64::from(y), w, h)),
                        );
                    }
                },
            );
        }
        self.slots[slot].retained = Some(retained);
        self.slots[slot].needs_full_commit = false;
        let logical_damage = render_areas.iter().copied().reduce(union_damage).unwrap();
        for (index, state) in self.slots.iter_mut().enumerate() {
            if index == slot {
                state.content_valid = true;
                state.stale_damage = None;
            } else if state.content_valid {
                state.stale_damage = Some(match state.stale_damage {
                    Some(stale) => union_damage(stale, logical_damage),
                    None => logical_damage,
                });
            }
        }
        self.front_slot = Some(slot);
        self.next_slot = (slot + 1) % PRESENTATION_SLOT_COUNT;
        self.full_redraw_required = false;
        self.cleanup_retired()?;
        self.render_failed = false;
        #[cfg(feature = "std")]
        if self.profiling
            && let (Some(start), Some(prepared), Some(released), Some(encoded), Some(completed)) = (
                profile_started,
                profile_prepared,
                profile_released,
                profile_encoded,
                profile_completed,
            )
        {
            // Opt-in wall times: encoding may include submission backpressure,
            // GPU retirement and SWS handoff are reported separately by UI_PRESENT.
            // Redirect stdout to a file during measurement to avoid UART cost.
            std::println!(
                "[UI_PROFILE] window={} prepare_us={} release_us={} encode_submit_us={} receipt_transfer_us={} enqueue_us={} copy_previous={}",
                self.sink.window_id(),
                prepared.duration_since(start).as_micros(),
                released.duration_since(prepared).as_micros(),
                encoded.duration_since(released).as_micros(),
                completed.duration_since(encoded).as_micros(),
                completed.elapsed().as_micros(),
                copy_from.is_some(),
            );
        }
        Ok(())
    }

    fn refresh_compositor_epoch(&mut self) -> Result<()> {
        let status = self.sink.status().map_err(|source| Error::Sink {
            stage: Stage::RegisterImage,
            source,
        })?;
        let epoch = match status {
            SgfxSinkStatus::Ready { compositor_epoch } => compositor_epoch,
            SgfxSinkStatus::BackendLost { compositor_epoch } => {
                return Err(Error::Sink {
                    stage: Stage::RegisterImage,
                    source: SgfxSinkError::BackendLost { compositor_epoch },
                });
            }
        };
        if epoch == 0 {
            return Err(Error::Sink {
                stage: Stage::RegisterImage,
                source: SgfxSinkError::InvalidIdentity,
            });
        }
        if self.compositor_epoch == Some(epoch) {
            return Ok(());
        }
        #[cfg(feature = "std")]
        if self.damage_trace {
            use std::fmt::Write as _;
            super::damage_trace::record(self.sink.window_id(), "reset", None, true, |out| {
                let _ = write!(
                    out,
                    "\tevent=epoch\told_epoch={}\tepoch={}\tgen={}\tslots_reset={}",
                    self.compositor_epoch.unwrap_or(0),
                    epoch,
                    self.generation,
                    PRESENTATION_SLOT_COUNT
                );
            });
        }
        self.compositor_epoch = Some(epoch);
        self.slots = [SlotState::new(); PRESENTATION_SLOT_COUNT];
        self.front_slot = None;
        // Backend loss invalidates every old registration and retained use.
        self.retired.clear();
        Ok(())
    }

    /// Replace the shared images after a native backing handshake, including
    /// same-extent decoration changes. Retain old images until SWS releases them.
    pub(super) fn invalidate_backing(&mut self) {
        #[cfg(feature = "std")]
        if self.damage_trace {
            use std::fmt::Write as _;
            super::damage_trace::record(self.sink.window_id(), "reset", None, true, |out| {
                let _ = write!(
                    out,
                    "\tevent=invalidate_backing\tgen={}\tw={}\th={}",
                    self.generation, self.physical_width, self.physical_height
                );
            });
        }
        self.backing_invalidated = true;
        self.full_redraw_required = true;
    }

    fn ensure_session(&mut self) -> Result<()> {
        let matches = self.encoder.as_ref().is_some_and(|encoder| {
            encoder.width() == self.physical_width && encoder.height() == self.physical_height
        });
        if matches && self.session.is_some() && !self.backing_invalidated {
            return Ok(());
        }

        #[cfg(feature = "std")]
        let trace_session = (
            self.generation,
            self.session.is_some(),
            self.backing_invalidated,
        );
        let next_generation = next_session_generation(
            self.generation,
            self.session.is_some(),
            !self.retired.is_empty(),
        )?;

        if self.session.is_some() {
            // Registering a newer generation makes queued older commits stale
            // in SWS. Flush socket publication first, but do not await release
            // of the currently displayed image (the replacement releases it).
            self.sink
                .flush_pending_commits()
                .map_err(|source| Error::Sink {
                    stage: Stage::CommitImage,
                    source,
                })?;
        }

        // Materialize the replacement before retiring the current session.
        // SWS continues presenting the old generation until the first frame
        // from this session reaches the display, then releases the old commit
        // through the regular shared-frame lifecycle.
        let mut encoder = SgfxPaintEncoder::with_target_count(
            self.physical_width,
            self.physical_height,
            self.supports_depth,
            PRESENTATION_SLOT_COUNT,
        )
        .map_err(|source| diagnostic(Stage::CreateSession, "create paint encoder", source))?;
        encoder.set_analytic_glass(self.supports_programmable);
        let mut targets = Vec::new();
        targets
            .try_reserve_exact(PRESENTATION_SLOT_COUNT)
            .map_err(|_| Error::InvalidFrame)?;
        for slot in 0..PRESENTATION_SLOT_COUNT {
            targets.push(encoder.target_texture(slot).ok_or(Error::InvalidFrame)?);
        }
        let session = self
            .context
            .create_mapped_target_session(encoder.resource_table(), &targets)
            .map_err(|source| {
                diagnostic(Stage::CreateSession, "create mapped target session", source)
            })?;

        if let Some(previous) = self.session.replace(session) {
            self.retired.push(RetiredGeneration {
                session: previous,
                identities: self.slots.map(|slot| slot.registered),
                retained: self.slots.map(|slot| slot.retained),
            });
        }
        #[cfg(feature = "std")]
        if self.damage_trace {
            use std::fmt::Write as _;
            super::damage_trace::record(self.sink.window_id(), "reset", None, true, |out| {
                let _ = write!(
                    out,
                    "\tevent=session\told_gen={}\tgen={}\thad_session={}\tinvalidated={}\textent_match={}\tw={}\th={}\tslots_reset={}",
                    trace_session.0,
                    next_generation,
                    u8::from(trace_session.1),
                    u8::from(trace_session.2),
                    u8::from(matches),
                    self.physical_width,
                    self.physical_height,
                    PRESENTATION_SLOT_COUNT
                );
            });
        }
        self.encoder = Some(encoder);
        self.generation = next_generation;
        self.backing_invalidated = false;
        self.slots = [SlotState::new(); PRESENTATION_SLOT_COUNT];
        self.next_slot = 0;
        self.front_slot = None;
        #[cfg(feature = "std")]
        if self.profiling {
            // Session configuration, not evidence that this frame contains an
            // analytic filter. Zero-radius materials bypass local filtering.
            std::println!(
                "[UI_SESSION] window={} generation={} supports_programmable={} analytic_enabled={} width={} height={} slots={}",
                self.sink.window_id(),
                self.generation,
                self.supports_programmable,
                self.supports_programmable,
                self.physical_width,
                self.physical_height,
                PRESENTATION_SLOT_COUNT,
            );
        }
        Ok(())
    }

    fn identity(&self, slot: usize) -> Result<SgfxBufferIdentity> {
        let buffer_id = u32::try_from(slot)
            .ok()
            .and_then(|value| value.checked_add(1))
            .ok_or(Error::InvalidFrame)?;
        Ok(SgfxBufferIdentity {
            window_id: self.sink.window_id(),
            buffer_id,
            generation: self.generation,
            compositor_epoch: self.compositor_epoch.ok_or(Error::InvalidFrame)?,
        })
    }

    fn cleanup_retired(&mut self) -> Result<()> {
        let mut index = 0;
        while index < self.retired.len() {
            let retired = &mut self.retired[index];
            for slot in 0..PRESENTATION_SLOT_COUNT {
                if let Some(identity) = retired.identities[slot] {
                    if let Some(token) = retired.retained[slot] {
                        match self.sink.poll_released(token) {
                            Ok(false) => continue,
                            Ok(true)
                            | Err(SgfxSinkError::BufferBusy)
                            | Err(SgfxSinkError::BackendLost { .. }) => {
                                retired.retained[slot] = None
                            }
                            Err(source) => {
                                return Err(Error::Sink {
                                    stage: Stage::WaitForRelease,
                                    source,
                                });
                            }
                        }
                    }
                    match self.sink.destroy_shared_image(identity) {
                        Ok(()) | Err(SgfxSinkError::BackendLost { .. }) => {
                            retired.identities[slot] = None
                        }
                        Err(source) => {
                            return Err(Error::Sink {
                                stage: Stage::DestroyImage,
                                source,
                            });
                        }
                    }
                }
            }
            if retired.identities.iter().all(Option::is_none) {
                // Visit every generation: a recent pending image must not hide
                // older releasable sessions during a sequence of resize events.
                drop(self.retired.swap_remove(index).session);
            } else {
                index += 1;
            }
        }
        Ok(())
    }

    fn acquire_slot(&mut self) -> Result<usize> {
        let available =
            super::sink::poll_available_slot(PRESENTATION_SLOT_COUNT, self.next_slot, |slot| {
                if let Some(token) = self.slots[slot].retained {
                    match self.sink.poll_released(token) {
                        Ok(false) => return Ok(false),
                        Ok(true) => self.slots[slot].retained = None,
                        Err(SgfxSinkError::BufferBusy) => {
                            #[cfg(feature = "std")]
                            if self.damage_trace {
                                use std::fmt::Write as _;
                                super::damage_trace::record(token.identity.window_id, "reset", Some(token.commit_serial), true, |out| {
                                    let _ = write!(out, "\tevent=rejected\tbuffer={}\tgen={}\tepoch={}\tserial={}\tslot={}\tfull_reset=1", token.identity.buffer_id, token.identity.generation, token.identity.compositor_epoch, token.commit_serial, slot);
                                });
                            }
                            self.slots[slot].retained = None;
                            self.slots[slot].content_valid = false;
                            self.slots[slot].needs_full_commit = true;
                            self.full_redraw_required = true;
                            return Err(SgfxSinkError::BufferBusy);
                        }
                        Err(source) => return Err(source),
                    }
                }
                Ok(true)
            })
            .map_err(|source| match source {
                SgfxSinkError::BufferBusy => Error::FrameNotPresented(RenderFailure {
                    kind: RenderFailureKind::Busy,
                    reason: "SWS rejected a queued frame; a full repaint is required".into(),
                }),
                source => Error::Sink {
                    stage: Stage::WaitForRelease,
                    source,
                },
            })?;
        if let Some(slot) = available {
            return Ok(slot);
        }
        // Application retains its dirty/retry state and yields to another
        // credit/event. No accepted work is replayed and no busy image is reused.
        #[cfg(feature = "std")]
        if self.profiling {
            // Every slot was polled above: unlike cached retained flags, this
            // records an actual exhausted admission attempt for this generation.
            std::println!(
                "[UI_POOL] window={} generation={} capacity={} event=exhausted",
                self.sink.window_id(),
                self.generation,
                PRESENTATION_SLOT_COUNT,
            );
        }
        #[cfg(feature = "std")]
        if self.damage_trace {
            use std::fmt::Write as _;
            super::damage_trace::record(self.sink.window_id(), "defer", None, false, |out| {
                let _ = write!(
                    out,
                    "\tevent=pool_exhausted\tgen={}\tepoch={}\tcapacity={}",
                    self.generation,
                    self.compositor_epoch.unwrap_or(0),
                    PRESENTATION_SLOT_COUNT
                );
            });
        }
        Err(Error::Deferred)
    }

    fn render_areas(&self, damage: Option<&[DamageRect]>) -> Result<Vec<DamageRect>> {
        let Some(damage) = damage else {
            return Ok(alloc::vec![self.full_bounds()]);
        };
        let mut areas = Vec::new();
        areas
            .try_reserve(damage.len())
            .map_err(|_| Error::InvalidFrame)?;
        for rect in damage {
            if let Some((x, y, width, height)) =
                clamp_damage(*rect, self.physical_width, self.physical_height)
            {
                areas.push((x, y, width, height));
            }
        }
        Ok(areas)
    }

    fn commit_damage(&self, slot: usize, damage: Option<&[DamageRect]>) -> Result<Vec<DamageRect>> {
        if self
            .slots
            .get(slot)
            .ok_or(Error::InvalidFrame)?
            .needs_full_commit
            || damage.is_none()
        {
            return Ok(alloc::vec![self.full_damage()]);
        }
        let mut result = Vec::new();
        for rect in damage.ok_or(Error::InvalidFrame)? {
            if let Some(rect) = clamp_damage(*rect, self.physical_width, self.physical_height) {
                result.try_reserve(1).map_err(|_| Error::InvalidFrame)?;
                result.push(rect);
            }
        }
        if result.is_empty() {
            Err(Error::InvalidFrame)
        } else {
            Ok(result)
        }
    }

    const fn full_bounds(&self) -> DamageRect {
        (0, 0, self.physical_width, self.physical_height)
    }

    const fn full_damage(&self) -> DamageRect {
        (0, 0, self.physical_width, self.physical_height)
    }
}

impl<S: SgfxFrameSink> PaintBackend for SgfxPaintBackend<S> {
    fn repairs_backdrops_locally(&self) -> bool {
        true
    }
    fn resize(&mut self, size: Size, scale_milli: u32) {
        self.scale_milli = scale_milli.max(1);
        if let Ok((width, height)) = physical_dimensions(size, scale_milli) {
            self.physical_width = width;
            self.physical_height = height;
        }
    }

    fn render<'a>(
        &'a mut self,
        context: &PaintContext<'_>,
        background_color: Color,
        _logical_damage: Option<&[Rect]>,
        physical_damage: Option<&[DamageRect]>,
    ) -> scarlet_ui_core::Result<BackendFrame<'a>> {
        self.render_and_commit(context, background_color, physical_damage)
            .map_err(|error| match error {
                Error::Deferred => scarlet_ui_core::error::Error::RenderDeferred,
                Error::FrameNotPresented(failure) => {
                    scarlet_ui_core::error::Error::RenderFailure(failure)
                }
                error => {
                    log_render_error(&error);
                    scarlet_ui_core::error::Error::RenderError
                }
            })?;
        Ok(BackendFrame::External)
    }
}

fn next_session_generation(
    generation: u32,
    has_current_session: bool,
    has_retired_session: bool,
) -> Result<u32> {
    if has_current_session || has_retired_session {
        generation.checked_add(1).ok_or(Error::GenerationExhausted)
    } else {
        Ok(generation)
    }
}

fn physical_dimensions(size: Size, scale_milli: u32) -> Result<(u32, u32)> {
    if !size.width.is_finite()
        || !size.height.is_finite()
        || size.width <= 0.0
        || size.height <= 0.0
    {
        return Err(Error::InvalidFrame);
    }
    let width = size.width as u32;
    let height = size.height as u32;
    if width == 0 || height == 0 {
        return Err(Error::InvalidFrame);
    }
    let scale = u64::from(scale_milli.max(1));
    let width = (u64::from(width).saturating_mul(scale).saturating_add(999) / 1000).max(1);
    let height = (u64::from(height).saturating_mul(scale).saturating_add(999) / 1000).max(1);
    Ok((
        u32::try_from(width).map_err(|_| Error::InvalidFrame)?,
        u32::try_from(height).map_err(|_| Error::InvalidFrame)?,
    ))
}

fn clamp_damage(damage: DamageRect, width: u32, height: u32) -> Option<DamageRect> {
    let (x, y, rect_width, rect_height) = damage;
    if rect_width == 0 || rect_height == 0 || x >= width || y >= height {
        return None;
    }
    let right = x.saturating_add(rect_width).min(width);
    let bottom = y.saturating_add(rect_height).min(height);
    (right > x && bottom > y).then_some((x, y, right - x, bottom - y))
}

fn damage_contains(outer: DamageRect, inner: DamageRect) -> bool {
    outer.0 <= inner.0
        && outer.1 <= inner.1
        && outer.0.saturating_add(outer.2) >= inner.0.saturating_add(inner.2)
        && outer.1.saturating_add(outer.3) >= inner.1.saturating_add(inner.3)
}

fn union_damage(a: DamageRect, b: DamageRect) -> DamageRect {
    let x = a.0.min(b.0);
    let y = a.1.min(b.1);
    let right = a.0.saturating_add(a.2).max(b.0.saturating_add(b.2));
    let bottom = a.1.saturating_add(a.3).max(b.1.saturating_add(b.3));
    (x, y, right - x, bottom - y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_dimensions_round_up_fractional_scale() {
        assert_eq!(physical_dimensions(Size::new(3.0, 5.0), 1_500), Ok((5, 8)));
    }

    #[test]
    fn clamp_damage_rejects_empty_and_clips_to_target() {
        assert_eq!(clamp_damage((2, 3, 10, 10), 8, 9), Some((2, 3, 6, 6)));
        assert_eq!(clamp_damage((8, 0, 1, 1), 8, 9), None);
        assert_eq!(clamp_damage((0, 0, 0, 1), 8, 9), None);
    }

    #[test]
    fn new_slot_requires_full_commit_and_is_not_retained() {
        let slot = SlotState::new();
        assert!(slot.needs_full_commit);
        assert_eq!(slot.registered, None);
        assert_eq!(slot.retained, None);
    }

    #[test]
    fn cleanup_retry_still_advances_the_session_generation() {
        assert_eq!(next_session_generation(7, false, true), Ok(8));
        assert_eq!(next_session_generation(7, false, false), Ok(7));
        assert_eq!(
            next_session_generation(u32::MAX, true, false),
            Err(Error::GenerationExhausted)
        );
    }
}
