//! Backend-independent paint footprints, revision differences and reconstruction.
//! Notifications, immutable recording identities and raster tiles are separate.
//! Read dependencies refer only to pixels produced earlier in paint order.
use super::*;

/// A conservative region in logical coordinates. Unknown is deliberately not empty.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PaintRegion {
    Empty,
    Rect(Rect),
    Unknown,
}

impl PaintRegion {
    pub(super) fn union(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            (Self::Empty, region) | (region, Self::Empty) => region,
            (Self::Rect(a), Self::Rect(b)) => Self::Rect(union(a, b)),
        }
    }
    pub(super) fn translated(self, offset: Point) -> Self {
        match self {
            Self::Rect(r) => Self::Rect(Rect::new(
                Point::new(r.left() + offset.x, r.top() + offset.y),
                r.size,
            )),
            other => other,
        }
    }
}

/// What decides a recording's painted extent besides its own commands. Text
/// without an explicit stack follows the default font, which can be replaced
/// while an unchanged recording is retained.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ExtentKey {
    pub scale: u32,
    pub default_font: usize,
}
impl ExtentKey {
    pub fn current(scale: u32) -> Self {
        Self {
            scale,
            default_font: crate::graphics::text_font_revision(),
        }
    }
}

/// Output coverage and the preceding scene pixels an operation samples.
/// Ordinary source-over paint has no nonlocal reads: unchanged translucent
/// content can be retained, but must still be recomposited over dirty pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaintDependencies {
    pub writes: PaintRegion,
    pub reads: PaintRegion,
}
impl PaintDependencies {
    pub const UNKNOWN: Self = Self {
        writes: PaintRegion::Unknown,
        reads: PaintRegion::Unknown,
    };
    pub const fn new(writes: PaintRegion, reads: PaintRegion) -> Self {
        Self { writes, reads }
    }
    pub(crate) fn translated(self, offset: Point) -> Self {
        Self::new(
            self.writes.translated(offset),
            self.reads.translated(offset),
        )
    }
}
/// How far away the pixels are that a material shows, where that is limited.
#[derive(Clone, Copy)]
struct Lens {
    rect: Rect,
    /// The support of its filter.
    halo: f32,
    /// How far its edges shift what is behind them, towards the middle.
    shift: f32,
    /// How deep these edges are.
    edge: f32,
}
impl Lens {
    fn around(&self, rect: Rect) -> Rect {
        let far = self.halo + self.shift;
        let pad = |low, high, start, end| {
            if low - far < start + self.edge || high + far > end - self.edge {
                far
            } else {
                self.halo
            }
        };
        let lens = self.rect;
        let x = pad(rect.left(), rect.right(), lens.left(), lens.right());
        let y = pad(rect.top(), rect.bottom(), lens.top(), lens.bottom());
        Rect::from_xywh(
            rect.left() - x,
            rect.top() - y,
            rect.size.width + x * 2.,
            rect.size.height + y * 2.,
        )
    }
}
/// `PaintDependencies` with what is not public about them.
#[derive(Clone, Copy)]
pub(super) struct Footprint {
    dependencies: PaintDependencies,
    /// `None` where any pixel read can change any pixel written.
    lens: Option<Lens>,
}
#[derive(Clone)]
pub(super) struct Footprints {
    dependencies: Arc<[PaintDependencies]>,
    /// As long as `dependencies`, or empty where nothing is read.
    lenses: Arc<[Option<Lens>]>,
}
impl Footprints {
    fn iter(&self) -> impl Iterator<Item = Footprint> + '_ {
        let lenses = self.lenses.iter().copied().chain(core::iter::repeat(None));
        (self.dependencies.iter().zip(lenses)).map(|(dependencies, lens)| Footprint {
            dependencies: *dependencies,
            lens,
        })
    }
}
impl From<Vec<Footprint>> for Footprints {
    fn from(footprints: Vec<Footprint>) -> Self {
        let reads = |f: &Footprint| f.dependencies.reads != PaintRegion::Empty;
        Self {
            dependencies: footprints.iter().map(|f| f.dependencies).collect(),
            lenses: if footprints.iter().any(reads) {
                footprints.iter().map(|f| f.lens).collect()
            } else {
                Arc::default()
            },
        }
    }
}

/// How many changes among the commands of a recording are kept apart.
const MAX_SEPARATE_CHANGES: usize = 16;

/// Whether two commands draw the same at the same place.
fn draws_same(a: &PaintCommand, b: &PaintCommand) -> bool {
    match (a, b) {
        (
            PaintCommand::DrawDisplayList { origin: p, list: a },
            PaintCommand::DrawDisplayList { origin: q, list: b },
        ) => p == q && (Arc::ptr_eq(a, b) || a.identity() == b.identity()),
        _ => a == b && !a.has_live_content(),
    }
}

/// How much later the children that stay are in `new` than in `old`. A list
/// that shows other rows loses some at one end and gets some at the other.
fn slide(old: &[PaintCommand], new: &[PaintCommand]) -> Option<isize> {
    /// The rows at an end may have changed as well.
    const TRIED: usize = 4;
    let find = |from: &[PaintCommand], to: &[PaintCommand]| {
        from.iter()
            .take(TRIED)
            .enumerate()
            .find_map(|(i, command)| {
                matches!(command, PaintCommand::DrawDisplayList { .. })
                    .then(|| to.iter().position(|other| draws_same(command, other)))
                    .flatten()
                    .map(|j| j as isize - i as isize)
            })
    };
    (find(old, new).or_else(|| find(new, old).map(|shift| -shift))).filter(|shift| *shift != 0)
}

fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let (x, y) = (a.left().max(b.left()), a.top().max(b.top()));
    let (r, b) = (a.right().min(b.right()), a.bottom().min(b.bottom()));
    (r > x && b > y).then(|| Rect::from_xywh(x, y, r - x, b - y))
}
fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.left().min(b.left()), a.top().min(b.top()));
    Rect::from_xywh(
        x,
        y,
        a.right().max(b.right()) - x,
        a.bottom().max(b.bottom()) - y,
    )
}
fn expand(r: Rect, pad: f32) -> Rect {
    Rect::from_xywh(
        r.left() - pad,
        r.top() - pad,
        r.size.width + pad * 2.,
        r.size.height + pad * 2.,
    )
}
fn valid(r: Rect) -> bool {
    [r.left(), r.top(), r.right(), r.bottom()]
        .iter()
        .all(|v| v.is_finite())
        && r.size.width >= 0.
        && r.size.height >= 0.
}
fn add(regions: &mut Vec<Rect>, rect: Rect, viewport: Rect) {
    let Some(mut rect) = intersect(rect, viewport) else {
        return;
    };
    let mut i = 0;
    while i < regions.len() {
        if intersect(regions[i], rect).is_some() {
            rect = union(rect, regions.remove(i));
            i = 0;
        } else {
            i += 1;
        }
    }
    if rect.size.width > 0. && rect.size.height > 0. {
        regions.push(rect);
    }
}
fn hits(region: PaintRegion, dirty: &[Rect]) -> bool {
    match region {
        PaintRegion::Unknown => !dirty.is_empty(),
        PaintRegion::Empty => false,
        PaintRegion::Rect(r) => dirty.iter().any(|d| intersect(*d, r).is_some()),
    }
}
fn add_region(dirty: &mut Vec<Rect>, region: PaintRegion, viewport: Rect) {
    match region {
        PaintRegion::Empty => {}
        PaintRegion::Rect(r) if valid(r) => add(dirty, r, viewport),
        _ => {
            dirty.clear();
            dirty.push(viewport);
        }
    }
}
fn command_lens(c: &PaintCommand, reads: PaintRegion, scale: u32) -> Option<Lens> {
    match (c, reads) {
        // Filtering at a lower resolution depends on the place of the whole
        // material, so only the one at full resolution can be drawn in parts.
        (
            PaintCommand::BackdropFilterRoundedRect {
                rect,
                corner_radius,
                refraction,
                ..
            },
            PaintRegion::Rect(reads),
        ) if (0. ..=1.).contains(refraction) && *refraction > 0. && corner_radius.is_finite() => {
            let bezel = crate::glass::glass_bezel(*rect, *corner_radius);
            // A mesh of the material mixes both directions beyond its corners.
            let mixed = crate::glass::glass_shift(corner_radius.max(0.), bezel);
            let halo = rect.left() - reads.left();
            Some(Lens {
                rect: *rect,
                halo: halo + mixed + 1000. / scale.max(1) as f32,
                shift: crate::glass::glass_shift(0., bezel),
                edge: bezel.max(*corner_radius),
            })
        }
        _ => None,
    }
}
pub(super) fn command_dependencies(
    c: &PaintCommand,
    ctx: &PaintContext<'_>,
    scale: u32,
) -> PaintDependencies {
    match c {
        PaintCommand::BackdropFilterRoundedRect {
            rect, blur_radius, ..
        } => {
            let factor = scale.max(1) as f32 / 1000.;
            if !valid(*rect) || !blur_radius.is_finite() {
                return PaintDependencies::UNKNOWN;
            }
            // Zero-radius glass is a local tint and rim. Neither renderer
            // snapshots or refracts the preceding scene in this case. In
            // particular, an externally blurred panel must not turn every
            // child update into reconstruction of the entire panel.
            if *blur_radius <= 0. {
                return PaintDependencies::new(
                    PaintRegion::Rect(expand(*rect, 1. / factor)),
                    PaintRegion::Empty,
                );
            }
            // Conservative union of CPU/GPU kernel support, reconstruction taps
            // and physical-pixel rounding. Refraction samples inward.
            let radius = (blur_radius.max(0.) * factor).min(64.);
            let halo = (libm::ceilf(radius + (radius / 4.).max(1.)) + 2.) / factor;
            PaintDependencies::new(
                PaintRegion::Rect(expand(*rect, 1. / factor)),
                PaintRegion::Rect(expand(*rect, halo)),
            )
        }
        PaintCommand::Extension { dependencies, .. } => *dependencies,
        PaintCommand::DrawTransformed { transform, list } => {
            match list.cached_write_bounds(ExtentKey::current(scale)) {
                PaintRegion::Empty => {
                    PaintDependencies::new(PaintRegion::Empty, PaintRegion::Empty)
                }
                PaintRegion::Rect(rect) => PaintDependencies::new(
                    PaintRegion::Rect(transform.map_paint(rect)),
                    PaintRegion::Empty,
                ),
                PaintRegion::Unknown => PaintDependencies::UNKNOWN,
            }
        }
        PaintCommand::PushClip { .. } | PaintCommand::PopClip | PaintCommand::SetOpacity { .. } => {
            PaintDependencies::new(PaintRegion::Empty, PaintRegion::Empty)
        }
        _ => PaintDependencies::new(
            command_paint_bounds(c, ctx, scale)
                .map_or(PaintRegion::Empty, |r| PaintRegion::Rect(expand(r, 2.))),
            PaintRegion::Empty,
        ),
    }
}

fn visit(
    ctx: &PaintContext<'_>,
    origin: Point,
    clips: &mut Vec<ClipRegion>,
    scale: u32,
    out: &mut Vec<Footprint>,
) {
    for c in ctx.commands() {
        match c {
            PaintCommand::DrawDisplayList { origin: p, list } => {
                let p = Point::new(origin.x + p.x, origin.y + p.y);
                if list.self_contained {
                    for footprint in list.cached_footprints(scale).iter() {
                        push_clipped(footprint, p, clips, out);
                    }
                } else {
                    visit(list.context(), p, clips, scale, out);
                }
            }
            PaintCommand::PushClip {
                rect,
                corner_radius,
            } => clips.push(ClipRegion {
                rect: Rect::new(
                    Point::new(origin.x + rect.left(), origin.y + rect.top()),
                    rect.size,
                ),
                corner_radius: *corner_radius,
            }),
            PaintCommand::PopClip => {
                clips.pop();
            }
            _ => {
                let dependencies = command_dependencies(c, ctx, scale);
                let lens = command_lens(c, dependencies.reads, scale);
                let footprint = Footprint { dependencies, lens };
                push_clipped(footprint, origin, clips, out);
            }
        }
    }
}

fn push_clipped(
    footprint: Footprint,
    origin: Point,
    clips: &[ClipRegion],
    out: &mut Vec<Footprint>,
) {
    let mut dep = footprint.dependencies.translated(origin);
    for clip in clips {
        if let PaintRegion::Rect(bounds) = dep.writes {
            dep.writes = intersect(bounds, clip.rect).map_or(PaintRegion::Empty, PaintRegion::Rect);
        }
    }
    if dep.writes != PaintRegion::Empty {
        out.push(Footprint {
            dependencies: dep,
            lens: footprint.lens.map(|lens| Lens {
                rect: Rect::new(
                    Point::new(origin.x + lens.rect.left(), origin.y + lens.rect.top()),
                    lens.rect.size,
                ),
                ..lens
            }),
        });
    }
}

impl DisplayList {
    /// Conservative local-coordinate paint footprints for this immutable list.
    /// The bounded scale cache lets renderers cull invisible recordings without
    /// repeating text measurement or walking nested commands every frame.
    pub fn paint_dependencies(&self, scale: u32) -> Arc<[PaintDependencies]> {
        self.cached_footprints(scale).dependencies
    }

    // Immutable records can reuse glyph/geometry footprints across revisions of
    // their parent. Bound scale variants so moving a window cannot grow the cache.
    fn cached_footprints(&self, scale: u32) -> Footprints {
        if let Some((_, deps)) = self.footprints.borrow().iter().find(|(s, _)| *s == scale) {
            return deps.clone();
        }
        let deps: Footprints = if let Some(bounds) = self.raster_bounds {
            // The cached image can write its complete bounds, but a local
            // reader does not rewrite the entire image. Keep each reader's
            // input/output edge rather than coupling the union of every glass
            // halo to the whole group. Otherwise one thumb reconstructs all
            // unrelated editors and controls in the same cached page.
            let mut deps = alloc::vec![Footprint {
                dependencies: PaintDependencies::new(
                    PaintRegion::Rect(expand(bounds, 2.)),
                    PaintRegion::Empty,
                ),
                lens: None,
            }];
            // An ancestor clip can remove a reader's opaque backing. Preserve
            // those reads (including unknown coverage) even for isolated groups.
            if !self.plain {
                deps.extend(
                    self.context
                        .footprints(scale)
                        .into_iter()
                        .filter(|footprint| {
                            let dep = footprint.dependencies;
                            dep.reads != PaintRegion::Empty || dep.writes == PaintRegion::Unknown
                        }),
                );
            }
            deps.into()
        } else {
            self.context.footprints(scale).into()
        };
        let mut cache = self.footprints.borrow_mut();
        if cache.len() == 2 {
            cache.remove(0);
        }
        cache.push((scale, deps.clone()));
        deps
    }
}

impl PaintContext<'_> {
    /// Ordered conservative footprints. Backends may use these for invalidation,
    /// cache eligibility and clean-prefix reconstruction without knowing widgets.
    pub(crate) fn paint_dependencies(&self, scale_milli: u32) -> Vec<PaintDependencies> {
        let footprints = self.footprints(scale_milli).into_iter();
        footprints.map(|f| f.dependencies).collect()
    }
    fn footprints(&self, scale: u32) -> Vec<Footprint> {
        let mut out = Vec::new();
        visit(self, Point::ZERO, &mut Vec::new(), scale, &mut out);
        out
    }
    /// Propagate changed pixels to subsequent operations that sample them.
    /// This is output damage; reconstruction may require additional clean input.
    pub(crate) fn dependent_damage(&self, damage: &[Rect], viewport: Rect, scale: u32) -> Vec<Rect> {
        let mut out = Vec::new();
        for r in damage {
            add_region(&mut out, PaintRegion::Rect(*r), viewport);
        }
        for footprint in self.footprints(scale) {
            let dep = footprint.dependencies;
            if !hits(dep.reads, &out) {
                continue;
            }
            match (dep.writes, footprint.lens) {
                (PaintRegion::Rect(writes), Some(lens)) => {
                    for rect in out.clone() {
                        if hits(dep.reads, &[rect])
                            && let Some(rect) = intersect(writes, lens.around(rect))
                        {
                            add_region(&mut out, PaintRegion::Rect(rect), viewport);
                        }
                    }
                }
                (writes, _) => add_region(&mut out, writes, viewport),
            }
        }
        out
    }
    /// The region to clear and replay for the pixels of `damage` to come out
    /// right. The other pixels of the region may not, so it has to be drawn
    /// apart from the picture that `damage` belongs to.
    ///
    /// Returns `None` if something in `damage` may read pixels from anywhere.
    /// Then only [`reconstruction_regions`](Self::reconstruction_regions) helps.
    pub(crate) fn local_reconstruction_region(
        &self,
        damage: Rect,
        viewport: Rect,
        scale: u32,
    ) -> Option<Rect> {
        let mut region = intersect(damage, viewport)?;
        // What is drawn later reads what was drawn before.
        for footprint in self.footprints(scale).into_iter().rev() {
            let PaintDependencies { writes, reads } = footprint.dependencies;
            if reads == PaintRegion::Empty || !hits(writes, &[region]) {
                continue;
            }
            let (PaintRegion::Rect(writes), PaintRegion::Rect(reads)) = (writes, reads) else {
                return None;
            };
            let lens = footprint.lens?;
            let read = intersect(writes, region)
                .and_then(|drawn| intersect(lens.around(drawn), reads))
                .and_then(|read| intersect(read, viewport));
            if let Some(read) = read {
                region = union(region, read);
            }
        }
        Some(region)
    }
    /// Regions that can be cleared and replayed without sampling last frame's
    /// foreground. Close over both input and output of every intersected reader.
    /// Keep disconnected regions separate; never bridge them with one global box.
    pub(crate) fn reconstruction_regions(&self, damage: &[Rect], viewport: Rect, scale: u32) -> Vec<Rect> {
        let factor = scale.max(1) as f32 / 1000.;
        let aligned = |region| match region {
            PaintRegion::Rect(r) if valid(r) => {
                let x = libm::floorf(r.left() * factor) / factor;
                let y = libm::floorf(r.top() * factor) / factor;
                PaintRegion::Rect(Rect::from_xywh(
                    x,
                    y,
                    libm::ceilf(r.right() * factor) / factor - x,
                    libm::ceilf(r.bottom() * factor) / factor - y,
                ))
            }
            PaintRegion::Rect(_) => PaintRegion::Unknown,
            other => other,
        };
        // Round before closure: outward pixel rounding can reach another reader.
        let deps = self
            .paint_dependencies(scale)
            .into_iter()
            .map(|d| PaintDependencies::new(aligned(d.writes), aligned(d.reads)))
            .collect::<Vec<_>>();
        let mut out = Vec::new();
        for r in damage {
            add_region(&mut out, aligned(PaintRegion::Rect(*r)), viewport);
        }
        let mut included = alloc::vec![false;deps.len()];
        loop {
            let mut changed = false;
            for (i, dep) in deps.iter().enumerate() {
                if included[i] || dep.reads == PaintRegion::Empty {
                    continue;
                }
                if hits(dep.writes, &out) || hits(dep.reads, &out) {
                    match (dep.reads, dep.writes) {
                        (PaintRegion::Rect(input), PaintRegion::Rect(output)) => {
                            add_region(&mut out, PaintRegion::Rect(union(input, output)), viewport)
                        }
                        _ => {
                            add_region(&mut out, dep.reads, viewport);
                            add_region(&mut out, dep.writes, viewport);
                        }
                    }
                    included[i] = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        out
    }
}

#[derive(PartialEq)]
enum AtomKey {
    List(u64),
    Command(PaintCommand),
    Buffer(PaintCommand, u64, u64),
}
struct Atom {
    key: AtomKey,
    origin: Point,
    clips: Vec<ClipRegion>,
    opacity: f32,
    writes: PaintRegion,
}
fn atoms(
    ctx: &PaintContext<'_>,
    origin: Point,
    clips: &mut Vec<ClipRegion>,
    opacity: &mut f32,
    scale: u32,
    out: &mut Vec<Atom>,
) {
    for c in ctx.commands() {
        match c {
            PaintCommand::PushClip {
                rect,
                corner_radius,
            } => clips.push(ClipRegion {
                rect: Rect::new(
                    Point::new(origin.x + rect.left(), origin.y + rect.top()),
                    rect.size,
                ),
                corner_radius: *corner_radius,
            }),
            PaintCommand::PopClip => {
                clips.pop();
            }
            PaintCommand::DrawDisplayList { origin: p, list } => {
                let p = Point::new(origin.x + p.x, origin.y + p.y);
                if list
                    .context()
                    .commands()
                    .iter()
                    .any(|c| matches!(c, PaintCommand::DrawDisplayList { .. }))
                {
                    atoms(list.context(), p, clips, opacity, scale, out);
                } else {
                    let mut deps = Vec::new();
                    if list.self_contained {
                        for footprint in list.cached_footprints(scale).iter() {
                            push_clipped(footprint, p, clips, &mut deps);
                        }
                    } else {
                        visit(list.context(), p, &mut clips.clone(), scale, &mut deps);
                    }
                    let mut writes = PaintRegion::Empty;
                    for footprint in deps {
                        writes = writes.union(footprint.dependencies.writes);
                    }
                    out.push(Atom {
                        key: AtomKey::List(list.identity()),
                        origin: p,
                        clips: clips.clone(),
                        opacity: *opacity,
                        writes,
                    });
                    if !list.self_contained {
                        for command in list.context().commands() {
                            if let PaintCommand::SetOpacity { opacity: value } = command {
                                *opacity = *value;
                            }
                        }
                    }
                }
            }
            PaintCommand::SetOpacity { opacity: value } => *opacity = *value,
            _ => {
                // Keep the original buffer table when computing legacy image bounds.
                let mut dep = command_dependencies(c, ctx, scale).translated(origin);
                for clip in clips.iter() {
                    if let PaintRegion::Rect(r) = dep.writes {
                        dep.writes =
                            intersect(r, clip.rect).map_or(PaintRegion::Empty, PaintRegion::Rect);
                    }
                }
                out.push(Atom {
                    key: match c {
                        PaintCommand::DrawBuffer { buffer_idx, .. }
                        | PaintCommand::DrawBufferRect { buffer_idx, .. } => {
                            match ctx.buffer(BufferHandle(*buffer_idx)) {
                                Some(buffer) => {
                                    AtomKey::Buffer(c.clone(), buffer.identity(), buffer.revision())
                                }
                                None => AtomKey::Command(c.clone()),
                            }
                        }
                        _ => AtomKey::Command(c.clone()),
                    },
                    origin,
                    clips: clips.clone(),
                    opacity: *opacity,
                    writes: dep.writes,
                });
            }
        }
    }
}
impl DisplayList {
    /// Local bounds of everything a CPU backend can paint from this recording.
    /// Paint of unknown extent belongs to other backends.
    pub(super) fn paint_bounds(&self, scale: u32) -> Option<Rect> {
        self.cached_footprints(scale)
            .iter()
            .filter_map(|footprint| match footprint.dependencies.writes {
                PaintRegion::Rect(rect) => Some(rect),
                _ => None,
            })
            .reduce(union)
    }

    /// Conservative union of everything this recording paints. An unchanged
    /// child contributes its own cached union, so a new revision of a long
    /// list costs its direct children, not every descendant's text and paths.
    pub(super) fn cached_write_bounds(&self, key: ExtentKey) -> PaintRegion {
        if let Some((_, bounds)) = self.write_bounds.borrow().iter().find(|(k, _)| *k == key) {
            return *bounds;
        }
        let scale = key.scale;
        let mut bounds = PaintRegion::Empty;
        if self.raster_bounds.is_some() || !self.self_contained {
            for footprint in self.cached_footprints(scale).iter() {
                bounds = bounds.union(footprint.dependencies.writes);
            }
        } else {
            let mut clips = Vec::new();
            for c in self.context.commands() {
                let mut writes = match c {
                    PaintCommand::PushClip { rect, .. } => {
                        clips.push(*rect);
                        continue;
                    }
                    PaintCommand::PopClip => {
                        clips.pop();
                        continue;
                    }
                    PaintCommand::DrawDisplayList { origin, list } => {
                        list.cached_write_bounds(key).translated(*origin)
                    }
                    // Measuring glyphs costs more than anything else here, also
                    // for text that is never visible. A text view clips to its
                    // own size, which says as much.
                    PaintCommand::DrawText { .. } if !clips.is_empty() => {
                        PaintRegion::Rect(clips[0])
                    }
                    _ => command_dependencies(c, &self.context, scale).writes,
                };
                for clip in &clips {
                    if let PaintRegion::Rect(rect) = writes {
                        writes =
                            intersect(rect, *clip).map_or(PaintRegion::Empty, PaintRegion::Rect);
                    }
                }
                bounds = bounds.union(writes);
            }
        }
        let mut cache = self.write_bounds.borrow_mut();
        if cache.len() == 2 {
            cache.remove(0);
        }
        cache.push((key, bounds));
        bounds
    }

    // Match immutable children before descending. A translated unchanged scroll
    // picture contributes its old/new bounds without atomizing every control.
    // Changed children still recurse, preserving localized revision damage.
    fn hierarchical_damage(
        &self,
        previous: &Self,
        scale: u32,
        area: Option<Rect>,
    ) -> Option<Option<Vec<Rect>>> {
        let (new, old) = (&self.context.commands, &previous.context.commands);
        if new.len() != old.len()
            || !self.context.buffers.is_empty()
            || !previous.context.buffers.is_empty()
        {
            return None;
        }
        let key = ExtentKey::current(scale);
        let mut clips = Vec::from_iter(area);
        let mut damage = Vec::new();
        // A fade changes only the opacity, and with it all that follows.
        let (mut opacity, mut old_opacity) = (1.0, 1.0);
        let add = |damage: &mut Vec<Rect>, mut rect: Rect, clips: &[Rect]| {
            for clip in clips {
                let Some(clipped) = intersect(rect, *clip) else {
                    return;
                };
                rect = clipped;
            }
            damage.push(rect);
        };
        for (a, b) in new.iter().zip(old) {
            if let (
                PaintCommand::SetOpacity { opacity: value },
                PaintCommand::SetOpacity { opacity: old },
            ) = (a, b)
            {
                (opacity, old_opacity) = (*value, *old);
                continue;
            }
            // Its own opacities were recorded for a surrounding one of 1.
            let stateful = |command: &PaintCommand| {
                matches!(command, PaintCommand::DrawDisplayList { list, .. }
                    | PaintCommand::DrawTransformed { list, .. } if !list.self_contained)
            };
            if (opacity, old_opacity) != (1.0, 1.0) && (stateful(a) || stateful(b)) {
                return None;
            }
            if opacity != old_opacity
                && !matches!(a, PaintCommand::PushClip { .. } | PaintCommand::PopClip)
            {
                for (command, context) in [(a, &self.context), (b, &previous.context)] {
                    let writes = match command {
                        PaintCommand::PushClip { .. }
                        | PaintCommand::PopClip
                        | PaintCommand::SetOpacity { .. } => return None,
                        PaintCommand::DrawDisplayList { origin, list } => {
                            list.cached_write_bounds(key).translated(*origin)
                        }
                        _ => command_dependencies(command, context, scale).writes,
                    };
                    match writes {
                        PaintRegion::Rect(rect) => add(&mut damage, rect, &clips),
                        PaintRegion::Unknown => return Some(None),
                        PaintRegion::Empty => {}
                    }
                }
                continue;
            }
            if let (
                PaintCommand::DrawDisplayList { origin: p, list: a },
                PaintCommand::DrawDisplayList { origin: q, list: b },
            ) = (a, b)
            {
                if p == q {
                    // Without a look into each child of a long list.
                    if Arc::ptr_eq(a, b) {
                        continue;
                    }
                    let Some(changes) = a.damage_shown(b, *p, scale, &clips, area.is_some()) else {
                        return Some(None);
                    };
                    for r in changes {
                        add(
                            &mut damage,
                            Rect::new(Point::new(r.left() + p.x, r.top() + p.y), r.size),
                            &clips,
                        );
                    }
                } else {
                    for (list, origin) in [(a, p), (b, q)] {
                        match list.cached_write_bounds(key) {
                            PaintRegion::Rect(r) => add(
                                &mut damage,
                                Rect::new(
                                    Point::new(r.left() + origin.x, r.top() + origin.y),
                                    r.size,
                                ),
                                &clips,
                            ),
                            PaintRegion::Unknown => return Some(None),
                            PaintRegion::Empty => {}
                        }
                    }
                }
            } else if let (
                PaintCommand::DrawTransformed { transform, list },
                PaintCommand::DrawTransformed {
                    transform: old_transform,
                    list: old_list,
                },
            ) = (a, b)
                && !a.has_live_content()
            {
                if transform == old_transform {
                    let Some(changes) = list.damage_since(old_list, scale) else {
                        return Some(None);
                    };
                    for change in changes {
                        add(&mut damage, transform.map_paint(change), &clips);
                    }
                } else {
                    for command in [a, b] {
                        match command_dependencies(command, &self.context, scale).writes {
                            PaintRegion::Rect(rect) => add(&mut damage, rect, &clips),
                            PaintRegion::Unknown => return Some(None),
                            PaintRegion::Empty => {}
                        }
                    }
                }
            } else if a != b || a.has_live_content() {
                return None;
            } else {
                match a {
                    PaintCommand::PushClip { rect, .. } => clips.push(*rect),
                    PaintCommand::PopClip => {
                        clips.pop();
                    }
                    _ => {}
                }
            }
        }
        Some(Some(damage))
    }

    /// Changes where commands were added, removed or moved among others that stay
    /// where they are. Return `None` if that takes a look at each of them.
    fn sequence_damage(
        &self,
        previous: &Self,
        scale: u32,
        area: Option<Rect>,
    ) -> Option<Option<Vec<Rect>>> {
        if !self.context.buffers.is_empty() || !previous.context.buffers.is_empty() {
            return None;
        }
        let same = |(a, b): &(&PaintCommand, &PaintCommand)| draws_same(a, b);
        let (new, old) = (&self.context.commands[..], &previous.context.commands[..]);
        let before = new.iter().zip(old).take_while(same).count();
        let (common, new, old) = (&new[..before], &new[before..], &old[before..]);
        let after = (new.iter().rev().zip(old.iter().rev()))
            .take_while(same)
            .count();
        let changed = [&old[..old.len() - after], &new[..new.len() - after]];
        // What follows must be drawn in the same state as before.
        let stateful = |command: &PaintCommand| match command {
            PaintCommand::PushClip { .. }
            | PaintCommand::PopClip
            | PaintCommand::SetOpacity { .. } => true,
            PaintCommand::DrawDisplayList { list, .. }
            | PaintCommand::DrawTransformed { list, .. } => !list.self_contained,
            _ => false,
        };
        if changed.iter().any(|commands| commands.iter().any(stateful)) {
            return None;
        }
        let mut clips = Vec::from_iter(area);
        for command in common {
            match command {
                PaintCommand::PushClip { rect, .. } => clips.push(*rect),
                PaintCommand::PopClip => {
                    clips.pop();
                }
                _ => {}
            }
        }
        let key = ExtentKey::current(scale);
        let mut damage = Vec::new();
        // A child that was replaced in its place says itself what changed. Only
        // children in the same order can be compared with one another.
        let mut replaced: [Vec<usize>; 2] = Default::default();
        let [old, new] = changed;
        // Among commands that were only replaced, or that others came before or
        // went from before, those that stay are skipped.
        let staying_at = |shift: isize| {
            (0..old.len())
                .filter(|i| {
                    i.checked_add_signed(shift)
                        .and_then(|j| new.get(j))
                        .is_some_and(|new| same(&(&old[*i], new)))
                })
                .collect::<Vec<_>>()
        };
        let mut shift = 0;
        let mut staying = staying_at(0);
        if staying.len() < old.len() / 2
            && let Some(found) = slide(old, new)
        {
            let moved = staying_at(found);
            if moved.len() > staying.len() {
                (shift, staying) = (found, moved);
            }
        }
        if old.len().max(new.len()) - staying.len() <= MAX_SEPARATE_CHANGES {
            let mut next = 0;
            for (i, command) in old.iter().enumerate() {
                if !staying.is_empty() {
                    let Some(place) = i.checked_add_signed(shift).filter(|j| *j < new.len()) else {
                        continue;
                    };
                    next = place;
                }
                if staying.binary_search(&i).is_ok() {
                    replaced[0].push(i);
                    replaced[1].push(next);
                    continue;
                }
                let PaintCommand::DrawDisplayList { origin, list } = command else {
                    continue;
                };
                let last = if staying.is_empty() {
                    new.len()
                } else {
                    next + 1
                };
                let found = new[next..last]
                    .iter()
                    .enumerate()
                    .find_map(|(j, c)| match c {
                        PaintCommand::DrawDisplayList { origin: p, list } if p == origin => {
                            Some((next + j, list))
                        }
                        _ => None,
                    });
                let Some((j, new)) = found else {
                    continue;
                };
                let changes = new.damage_shown(list, *origin, scale, &clips, area.is_some());
                let Some(changes) = changes else {
                    return Some(None);
                };
                damage.extend(changes.into_iter().filter_map(|rect| {
                    let rect = Rect::new(
                        Point::new(rect.left() + origin.x, rect.top() + origin.y),
                        rect.size,
                    );
                    clips
                        .iter()
                        .try_fold(rect, |rect, clip| intersect(rect, *clip))
                }));
                replaced[0].push(i);
                replaced[1].push(j);
                next = j + 1;
            }
        }
        for ((commands, context), replaced) in changed
            .into_iter()
            .zip([&previous.context, &self.context])
            .zip(&replaced)
        {
            // Everything after a row that was added has moved. One region then
            // says as much as one for each.
            let single = commands.len() - replaced.len() > MAX_SEPARATE_CHANGES;
            let mut bounds: Option<Rect> = None;
            for (i, command) in commands.iter().enumerate() {
                if replaced.binary_search(&i).is_ok() {
                    continue;
                }
                let writes = match command {
                    PaintCommand::DrawDisplayList { origin, list } => {
                        list.cached_write_bounds(key).translated(*origin)
                    }
                    _ => command_dependencies(command, context, scale).writes,
                };
                let rect = match writes {
                    PaintRegion::Rect(rect) => rect,
                    PaintRegion::Unknown => return Some(None),
                    PaintRegion::Empty => continue,
                };
                let clipped = clips
                    .iter()
                    .try_fold(rect, |rect, clip| intersect(rect, *clip));
                let Some(rect) = clipped else {
                    continue;
                };
                if single {
                    bounds = Some(bounds.map_or(rect, |bounds| union(bounds, rect)));
                } else {
                    damage.push(rect);
                }
            }
            damage.extend(bounds);
        }
        Some(Some(damage))
    }

    /// Local changes between immutable revisions, before dependency propagation.
    /// Unknown coverage returns None: callers must repaint the complete picture.
    pub fn damage_since(&self, previous: &DisplayList, scale: u32) -> Option<Vec<Rect>> {
        self.damage_in(previous, scale, None)
    }

    /// Those of the changes that [`damage_since`](Self::damage_since) finds that
    /// reach into `area`, in local coordinates. Others may be left out, and are
    /// if that saves work.
    pub fn damage_since_within(
        &self,
        previous: &DisplayList,
        scale: u32,
        area: Rect,
    ) -> Option<Vec<Rect>> {
        self.damage_in(previous, scale, Some(area))
    }

    /// The changes of a child at `origin`, where `clips` leave something of it.
    fn damage_shown(
        &self,
        previous: &Self,
        origin: Point,
        scale: u32,
        clips: &[Rect],
        limited: bool,
    ) -> Option<Vec<Rect>> {
        if self.identity() == previous.identity() {
            return Some(Vec::new());
        }
        if !limited {
            return self.damage_in(previous, scale, None);
        }
        let shown = clips.iter().copied().reduce(|a, b| {
            // An empty intersection has no place, but nothing is in it either.
            intersect(a, b).unwrap_or(Rect::from_xywh(0., 0., 0., 0.))
        });
        let area = shown.map(|area| {
            let place = Point::new(area.left() - origin.x, area.top() - origin.y);
            Rect::new(place, area.size)
        });
        // The extent of a long list costs a look at each of its children, which
        // finding its changes does anyway.
        if let Some(area) = area {
            let key = ExtentKey::current(scale);
            let hidden = |list: &Self| {
                list.context.commands.len() <= MAX_SEPARATE_CHANGES
                    && match list.cached_write_bounds(key) {
                        PaintRegion::Rect(rect) => intersect(rect, area).is_none(),
                        PaintRegion::Empty => true,
                        PaintRegion::Unknown => false,
                    }
            };
            if hidden(self) && hidden(previous) {
                return Some(Vec::new());
            }
        }
        self.damage_in(previous, scale, area)
    }

    fn damage_in(&self, previous: &Self, scale: u32, area: Option<Rect>) -> Option<Vec<Rect>> {
        if self.identity() == previous.identity() {
            return Some(Vec::new());
        }
        // State that leaks out of a recording cannot be compared as independent
        // atoms. Keep the existing complete replay fallback for those streams.
        if !self.restores_state || !previous.restores_state {
            return None;
        }
        // Comparing the first with the first, and so on, would find every row
        // of a list changed that shows as many as before, but others.
        let (new, old) = (&self.context.commands, &previous.context.commands);
        let moved = |(new, old): (&PaintCommand, &PaintCommand)| {
            matches!((new, old), (
                PaintCommand::DrawDisplayList { origin: p, .. },
                PaintCommand::DrawDisplayList { origin: q, .. },
            ) if p != q)
        };
        if new.len() == old.len()
            && let Some(start) = new.iter().zip(old).position(|(a, b)| !draws_same(a, b))
            && moved((&new[start], &old[start]))
            && slide(&old[start..], &new[start..]).is_some()
            && let Some(damage) = self.sequence_damage(previous, scale, area)
        {
            return damage;
        }
        if let Some(damage) = self.hierarchical_damage(previous, scale, area) {
            return damage;
        }
        if let Some(damage) = self.sequence_damage(previous, scale, area) {
            return damage;
        }
        let mut old = Vec::new();
        let mut new = Vec::new();
        atoms(
            previous.context(),
            Point::ZERO,
            &mut Vec::new(),
            &mut 1.0,
            scale,
            &mut old,
        );
        atoms(
            self.context(),
            Point::ZERO,
            &mut Vec::new(),
            &mut 1.0,
            scale,
            &mut new,
        );
        let mut damage = Vec::new();
        for i in 0..old.len().max(new.len()) {
            if let (Some(a), Some(b)) = (old.get(i), new.get(i)) {
                if a.key == b.key
                    && a.origin == b.origin
                    && a.clips == b.clips
                    && a.opacity == b.opacity
                    && !matches!(&a.key, AtomKey::Command(command) if command.has_live_content())
                {
                    continue;
                }
            }
            for a in [old.get(i), new.get(i)].into_iter().flatten() {
                match a.writes {
                    PaintRegion::Unknown => return None,
                    PaintRegion::Rect(r) => damage.push(r),
                    PaintRegion::Empty => {}
                }
            }
        }
        Some(damage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_xywh(x, y, w, h)
    }
    fn effect(ctx: &mut PaintContext<'_>, reads: Rect, writes: Rect) {
        ctx.draw_extension_with_dependencies(
            writes,
            Arc::new(1u32),
            PaintDependencies::new(PaintRegion::Rect(writes), PaintRegion::Rect(reads)),
        );
    }
    fn block(size: f32, inner: Color) -> Arc<DisplayList> {
        let mut child = PaintContext::new();
        child.fill_rect(r(4., 4., 6., 6.), inner);
        let mut block = PaintContext::new();
        block.fill_rect(r(0., 0., size, 14.), Color::WHITE);
        block.draw_display_list(Point::ZERO, child.into_display_list());
        block.into_display_list()
    }
    #[test]
    fn a_replaced_child_beside_an_added_one_damages_only_what_changed() {
        let scene = |inner, added| {
            let mut scene = PaintContext::new();
            scene.draw_display_list(Point::new(10., 10.), block(200., inner));
            if added {
                scene.draw_display_list(Point::new(10., 80.), block(20., Color::RED));
            }
            scene.into_display_list()
        };
        let damage = scene(Color::RED, true)
            .damage_since(&scene(Color::BLUE, false), 1000)
            .unwrap();
        assert!(!damage.is_empty());
        assert!(
            damage.iter().all(|rect| rect.size.width < 40.),
            "{damage:?}"
        );
    }
    #[test]
    fn a_list_that_shows_other_rows_damages_only_those_at_its_ends() {
        let rows = (0..60)
            .map(|i| block(20. + i as f32, Color::BLUE))
            .collect::<Vec<_>>();
        let changed = block(200., Color::GREEN);
        let show = |shown: core::ops::Range<usize>, change: Option<usize>| {
            let mut paint = PaintContext::new();
            paint.push_clip(r(0., 0., 300., 2000.));
            for i in shown {
                let row = change.map_or(&rows[i], |at| if at == i { &changed } else { &rows[i] });
                paint.draw_display_list(Point::new(0., i as f32 * 20.), row.clone());
            }
            paint.pop_clip();
            paint.into_display_list()
        };
        for (old, new) in [
            (0..40, 3..43),
            (3..43, 0..40),
            (5..45, 5..50),
            (5..45, 2..48),
        ] {
            for change in [None, Some(20)] {
                let old_scene = show(old.clone(), None);
                let damage = show(new.clone(), change)
                    .damage_since(&old_scene, 1000)
                    .unwrap();
                let is_changed =
                    |i: usize| old.contains(&i) != new.contains(&i) || change == Some(i);
                for i in 0..60 {
                    let row = r(0., i as f32 * 20., 20., 14.);
                    let is_damaged = damage.iter().any(|rect| intersect(*rect, row).is_some());
                    assert_eq!(is_damaged, is_changed(i), "row {i} of {old:?} -> {new:?}");
                }
            }
        }
    }
    #[test]
    fn damage_covers_every_changed_pixel_of_a_changed_sequence() {
        let mut seed = 7u32;
        let mut random = move |n: usize| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as usize % n
        };
        let colors = [Color::RED, Color::GREEN, Color::BLUE, Color::BLACK];
        let blocks = (0..12)
            .map(|i| block(20. + i as f32 * 5., colors[i % 4]))
            .collect::<Vec<_>>();
        for round in 0..120 {
            // Few children are compared one by one, many as one region. Some
            // stay where they are, others follow the ones before them.
            let count = if round % 2 == 0 { 6 } else { 40 };
            let stacked = round % 3 != 0;
            let mut items = (0..count)
                .map(|_| (random(12), random(80) as f32, random(100) as f32))
                .collect::<Vec<_>>();
            let record = |items: &[(usize, f32, f32)]| {
                let mut paint = PaintContext::new();
                paint.push_clip(r(3., 3., 90., 100.));
                for (i, (block, x, y)) in items.iter().enumerate() {
                    let y = if stacked { i as f32 * 6. } else { *y };
                    paint.draw_display_list(Point::new(*x, y), blocks[*block].clone());
                }
                paint.pop_clip();
                paint.fill_rect(r(0., 110., 100., 4.), Color::RED);
                paint.into_display_list()
            };
            let old = record(&items);
            for _ in 0..1 + random(3) {
                let at = random(items.len());
                match random(4) {
                    0 => items.insert(at, (random(12), random(80) as f32, random(100) as f32)),
                    1 => drop(items.remove(at)),
                    2 => items[at].0 = random(12),
                    _ => {
                        let item = items.remove(at);
                        items.insert(random(items.len() + 1), item);
                    }
                }
            }
            let new = record(&items);
            let damage = new.damage_since(&old, 1000).unwrap();
            let area = r(random(60) as f32, random(80) as f32, 30., 30.);
            let within = new.damage_since_within(&old, 1000, area).unwrap();
            let draw = |list: &DisplayList| {
                let mut renderer = CpuPaintRenderer::new(Size::new(100., 120.), 1000, Color::WHITE);
                renderer.execute(list.context());
                renderer.buffer().as_slice().to_vec()
            };
            for (i, (a, b)) in draw(&old).iter().zip(&draw(&new)).enumerate() {
                let pixel = r((i % 100) as f32, (i / 100) as f32, 1., 1.);
                let covers =
                    |damage: &[Rect]| damage.iter().any(|d| intersect(*d, pixel).is_some());
                assert!(
                    a == b || covers(&damage),
                    "round {round}: {pixel:?} changed outside {damage:?}"
                );
                assert!(
                    a == b || intersect(pixel, area).is_none() || covers(&within),
                    "round {round}: {pixel:?} changed in {area:?}, but outside {within:?}"
                );
            }
        }
    }
    #[test]
    fn commands_between_changed_ones_damage_nothing() {
        let scene = |caret: f32, first: Color| {
            let mut scene = PaintContext::new();
            scene.push_clip(r(0., 0., 300., 2000.));
            for line in 0..100 {
                let color = if line == 0 { first } else { Color::BLACK };
                scene.fill_rect(r(0., line as f32 * 20., 200., 10.), color);
            }
            scene.fill_rect(r(caret, 0., 1., 10.), Color::BLUE);
            scene.pop_clip();
            scene.into_display_list()
        };
        let changes = scene(60., Color::RED).damage_since(&scene(50., Color::BLACK), 1000);
        let changes = changes.unwrap();
        assert_eq!(changes.len(), 4);
        assert!(
            changes.iter().all(|rect| rect.bottom() < 15.),
            "{changes:?}"
        );
    }
    #[test]
    fn changes_of_children_outside_an_area_are_left_out() {
        let scene = |color: Color| {
            let mut rows = PaintContext::new();
            for row in 0..100 {
                rows.draw_display_list(Point::new(0., row as f32 * 20.), block(10., color));
            }
            let mut scene = PaintContext::new();
            // Scrolled by ten rows.
            scene.push_clip(r(0., 10., 100., 60.));
            scene.draw_display_list(Point::new(0., -190.), rows.into_display_list());
            scene.pop_clip();
            scene.into_display_list()
        };
        let (old, new) = (scene(Color::RED), scene(Color::BLUE));
        let changes = |area| new.damage_since_within(&old, 1000, area).unwrap();
        // Each has two, what was there and what is.
        assert_eq!(changes(r(0., 0., 100., 100.)).len(), 6);
        assert_eq!(changes(r(0., 30., 100., 10.)).len(), 2);
        assert!(changes(r(0., 80., 100., 10.)).is_empty());
    }
    #[test]
    fn a_change_on_glass_needs_only_what_the_glass_shows_there() {
        let viewport = r(0., 0., 800., 600.);
        let mut scene = PaintContext::new();
        scene.fill_rect(viewport, Color::WHITE);
        scene.refractive_glass_rounded_rect(r(10., 10., 780., 580.), 8., 2., Color::WHITE, 1.);
        let clean = r(300., 300., 40., 20.);
        let damage = scene.dependent_damage(&[clean], viewport, 1000);
        let region = scene.local_reconstruction_region(damage[0], viewport, 1000);
        let region = region.unwrap();
        assert_eq!(damage.len(), 1);
        assert!(
            region.size.width < 80. && region.size.height < 60.,
            "{region:?}"
        );
        // The left edge moves what is behind it sideways, but not up or down.
        let edge = scene.dependent_damage(&[r(12., 300., 4., 20.)], viewport, 1000)[0];
        assert!(edge.size.width > 15. && edge.size.height < 40., "{edge:?}");
        // It is not known where another material reads from.
        scene.draw_extension(r(320., 300., 20., 20.), Arc::new(0u32));
        assert_eq!(
            scene.local_reconstruction_region(clean, viewport, 1000),
            None
        );
    }
    #[test]
    fn external_glass_body_does_not_expand_local_control_damage() {
        let viewport = r(0., 0., 304., 300.);
        let mut body = PaintContext::new();
        body.refractive_glass_rounded_rect(viewport, 16., 0., Color::WHITE, 1.);
        let body = body.into_display_list();
        assert!(!body.reads_backdrop());
        let mut scene = PaintContext::new();
        scene.draw_display_list(Point::ZERO, body);
        // The ordinary thumb retains its real local diffusion/refraction.
        scene.refractive_glass_rounded_rect(r(180., 40., 25., 22.), 11., 1.12, Color::WHITE, 1.);
        for scale in [1000, 1250, 2000] {
            let label_damage = [r(12., 44., 40., 12.)];
            assert_eq!(
                scene.dependent_damage(&label_damage, viewport, scale),
                label_damage
            );
            assert_eq!(
                scene.reconstruction_regions(&label_damage, viewport, scale),
                label_damage
            );
            let thumb_damage =
                scene.reconstruction_regions(&[r(185., 45., 2., 2.)], viewport, scale);
            assert_eq!(thumb_damage.len(), 1);
            assert!(thumb_damage[0].size.width > 25.);
            assert!(
                thumb_damage[0].size.width < 60.,
                "thumb must not pull in the body"
            );
        }
    }
    #[test]
    fn clipped_cached_glass_keeps_damage_from_outside_its_viewport() {
        let viewport = r(0., 0., 200., 120.);
        let mut local = PaintContext::new();
        local.fill_rect(viewport, Color::WHITE);
        local.backdrop_filter_rounded_rect(r(40., 40., 50., 50.), 10., 10., Color::WHITE);
        let layer = local.into_cached_layer(viewport);
        assert!(layer.raster_cache_bounds().is_some());
        let mut scene = PaintContext::new();
        scene.push_clip(r(40., 0., 160., 120.));
        scene.draw_display_list(Point::ZERO, layer);
        scene.pop_clip();
        // The clip removes the local backing at x=32, but the visible glass
        // still samples it. Changing the outer background must repaint the glass.
        for scale in [1000, 2000, 3000] {
            let damage = scene.dependent_damage(&[r(32., 50., 2., 2.)], viewport, scale);
            assert!(hits(PaintRegion::Rect(r(42., 50., 2., 2.)), &damage));
        }
    }

    #[test]
    fn cached_page_keeps_independent_glass_readers_local_and_repairs_exact_pixels() {
        use crate::renderer::CpuPaintRenderer;
        let viewport = r(0., 0., 320., 240.);
        let editor = r(20., 20., 100., 80.);
        let record = |x, previous: Option<&DisplayList>| {
            let mut ctx = PaintContext::new();
            ctx.fill_rect(viewport, Color::WHITE);
            for x in [30., 70., 190., 230.] {
                ctx.fill_rect(r(x, 0., 4., 240.), Color::BLUE.with_opacity(0.3));
            }
            ctx.backdrop_filter_rounded_rect(editor, 10., 10., Color::WHITE.with_opacity(0.3));
            ctx.refractive_glass_rounded_rect(
                r(x, 180., 20., 20.),
                10.,
                1.12,
                Color::WHITE.with_opacity(0.3),
                1.,
            );
            match previous {
                Some(old) => ctx.into_cached_layer_revision(viewport, old),
                None => ctx.into_cached_layer(viewport),
            }
        };
        let old = record(180., None);
        let new = record(220., Some(&old));
        assert!(old.raster_cache_bounds().is_some() && new.raster_cache_bounds().is_some());
        for scale in [1000, 2000] {
            let changes = new.damage_since(&old, scale).unwrap();
            let output = new.context().dependent_damage(&changes, viewport, scale);
            let repair = new
                .context()
                .reconstruction_regions(&output, viewport, scale);
            assert!(!repair.is_empty());
            assert!(
                repair
                    .iter()
                    .all(|dirty| intersect(*dirty, editor).is_none()),
                "moving a thumb must not repair an unrelated cached editor: {repair:?}"
            );
            let mut partial = CpuPaintRenderer::new(viewport.size, scale, Color::WHITE);
            partial.execute(old.context());
            partial.execute_with_damage(new.context(), Some(&repair));
            let mut full = CpuPaintRenderer::new(viewport.size, scale, Color::WHITE);
            full.execute(new.context());
            assert_eq!(partial.buffer().as_slice(), full.buffer().as_slice());
        }
    }

    #[test]
    fn buffer_resource_changes_are_not_hidden_by_equal_command_indices() {
        let record = |color| {
            let mut buffer = Buffer::new(Size::new(8., 8.));
            buffer.clear(color);
            let mut ctx = PaintContext::new();
            ctx.draw_temporary_buffer(r(10., 10., 8., 8.), buffer);
            ctx.into_display_list()
        };
        let a = record(Color::BLACK);
        let b = record(Color::WHITE);
        assert!(!b.damage_since(&a, 1000).unwrap().is_empty());
    }

    #[test]
    fn explicit_font_revisions_reuse_clones_and_repair_added_and_removed_ink() {
        use crate::graphics::FontStack;
        let blank = FontStack::new(include_bytes!("testing/fonts/metrics-blank.ttf")).unwrap();
        let ink = blank
            .clone()
            .with_fallback(include_bytes!("testing/fonts/metrics-fallback.ttf"))
            .unwrap();
        let viewport = r(0., 0., 160., 100.);
        let record = |stack: &FontStack| {
            let mut ctx = PaintContext::new();
            ctx.draw_text_with_font_stack(
                Point::new(4., 3.),
                "A☃",
                Color::BLACK,
                36.,
                Arc::new(stack.clone()),
            );
            ctx.into_display_list()
        };
        for scale in [1000, 1250, 2000] {
            let first = record(&blank);
            let unchanged = record(&blank.clone());
            assert!(unchanged.context().same_recording(&first));
            assert!(unchanged.damage_since(&first, scale).unwrap().is_empty());
            let with_ink = record(&ink);
            assert!(!with_ink.context().same_recording(&first));
            let mut partial = CpuPaintRenderer::new(viewport.size, scale, Color::WHITE);
            partial.execute(first.context());
            for (previous, current, has_ink) in
                [(&first, &with_ink, true), (&with_ink, &unchanged, false)]
            {
                let damage = current.damage_since(previous, scale).unwrap();
                assert!(
                    !damage.is_empty(),
                    "a fallback change must invalidate its ink"
                );
                assert!(damage.iter().all(|r| r.right() < 100. && r.bottom() < 80.));
                partial.execute_with_damage(current.context(), Some(&damage));
                let mut full = CpuPaintRenderer::new(viewport.size, scale, Color::WHITE);
                full.execute(current.context());
                assert_eq!(partial.buffer().as_slice(), full.buffer().as_slice());
                assert_eq!(
                    full.buffer()
                        .as_slice()
                        .iter()
                        .any(|p| *p != Color::WHITE.to_bgra()),
                    has_ink
                );
            }
        }
    }

    #[test]
    fn physical_rounding_connects_adjacent_reader_before_replay() {
        let mut ctx = PaintContext::new();
        effect(&mut ctx, r(10.2, 10., 5., 5.), r(30., 10., 5., 5.));
        let dirty =
            ctx.reconstruction_regions(&[r(9.7, 10., 0.4, 1.)], r(0., 0., 100., 100.), 1000);
        assert!(
            dirty
                .iter()
                .any(|d| intersect(*d, r(30., 10., 5., 5.)).is_some())
        );
    }

    #[test]
    fn generic_read_edges_propagate_in_order_and_keep_independent_regions_separate() {
        let viewport = r(0., 0., 500., 500.);
        let mut ctx = PaintContext::new();
        effect(&mut ctx, r(10., 10., 20., 20.), r(80., 10., 20., 20.));
        effect(&mut ctx, r(80., 10., 20., 20.), r(150., 10., 20., 20.));
        effect(&mut ctx, r(400., 400., 20., 20.), r(450., 400., 20., 20.));
        let dirty = ctx.dependent_damage(&[r(12., 12., 2., 2.)], viewport, 2000);
        assert!(hits(PaintRegion::Rect(r(150., 10., 20., 20.)), &dirty));
        assert!(!hits(PaintRegion::Rect(r(450., 400., 20., 20.)), &dirty));
        let repair = ctx.reconstruction_regions(&dirty, viewport, 2000);
        assert_eq!(
            repair.len(),
            1,
            "one connected input/output dependency chain is reconstructed together"
        );
        assert!(!hits(PaintRegion::Rect(r(40., 40., 10., 10.)), &repair));
    }
    #[test]
    fn unknown_extensions_fall_back_but_ordinary_alpha_does_not_expand_damage() {
        let viewport = r(0., 0., 200., 200.);
        let dirty = r(4., 4., 2., 2.);
        let mut ctx = PaintContext::new();
        ctx.fill_rect(viewport, Color::WHITE.with_opacity(0.2));
        assert_eq!(
            ctx.reconstruction_regions(&[dirty], viewport, 1000),
            [dirty]
        );
        ctx.draw_extension(r(80., 80., 20., 20.), Arc::new(0u32));
        assert_eq!(
            ctx.reconstruction_regions(&[dirty], viewport, 1000),
            [viewport]
        );
    }
    #[test]
    fn blur_halo_and_overlapping_readers_expand_without_reaching_a_distant_effect() {
        let viewport = r(0., 0., 500., 200.);
        let mut ctx = PaintContext::new();
        ctx.backdrop_filter_rounded_rect(r(40., 40., 50., 50.), 10., 10., Color::WHITE);
        ctx.backdrop_filter_rounded_rect(r(90., 40., 50., 50.), 10., 10., Color::WHITE);
        ctx.backdrop_filter_rounded_rect(r(400., 40., 50., 50.), 10., 10., Color::WHITE);
        for scale in [1000, 2000, 3000] {
            let damage = ctx.dependent_damage(&[r(32., 50., 2., 2.)], viewport, scale);
            assert!(hits(PaintRegion::Rect(r(100., 50., 10., 10.)), &damage));
            let repair = ctx.reconstruction_regions(&damage, viewport, scale);
            assert!(repair.iter().all(|r| r.right() < 200.));
            assert!(repair.iter().any(|r| r.left() < 30. && r.right() > 150.));
        }
    }
    #[test]
    fn opacity_groups_damage_only_what_changed_or_fades() {
        let tile = |x: f32, color| {
            let mut ctx = PaintContext::new();
            ctx.fill_rounded_rect(r(x, 0., 10., 10.), 0., color);
            ctx.into_display_list()
        };
        let still = tile(0., Color::RED);
        let after = tile(100., Color::RED);
        let scene = |opacity: f32, x: f32, inside: &Arc<DisplayList>, nested: bool| {
            let mut group = PaintContext::new();
            group.draw_display_list(Point::ZERO, still.clone());
            let previous = group.push_subtree_opacity(opacity);
            group.draw_display_list(Point::new(x, 50.), inside.clone());
            group.restore_subtree_opacity(previous);
            group.draw_display_list(Point::ZERO, after.clone());
            let group = group.into_display_list();
            assert_eq!(group.is_self_contained(), opacity == 1.0);
            if !nested {
                return group;
            }
            let mut root = PaintContext::new();
            root.draw_display_list(Point::ZERO, group);
            root.into_display_list()
        };
        let inside = tile(0., Color::BLUE);
        let covers = |damage: &[Rect], x: f32, y: f32| {
            damage
                .iter()
                .any(|r| r.left() <= x && x <= r.right() && r.top() <= y && y <= r.bottom())
        };
        for nested in [false, true] {
            let base = scene(0.5, 20., &inside, nested);
            let same = base.damage_since(&scene(0.5, 20., &inside, nested), 1000);
            assert_eq!(same, Some(Vec::new()));
            for (next, x) in [
                (scene(0.5, 60., &inside, nested), 65.),
                (scene(0.8, 20., &inside, nested), 25.),
                (scene(1.0, 20., &inside, nested), 25.),
                (scene(0.5, 20., &tile(0., Color::GREEN), nested), 25.),
            ] {
                for (new, old) in [(&next, &base), (&base, &next)] {
                    let damage = new.damage_since(old, 1000).unwrap();
                    assert!(covers(&damage, 25., 55.) && covers(&damage, x, 55.));
                    assert!(!covers(&damage, 5., 5.) && !covers(&damage, 105., 5.));
                }
            }
        }
        // An opacity that is never taken back also changes what follows.
        let mut leaking = PaintContext::new();
        leaking.set_opacity(0.5);
        let leaking = leaking.into_display_list();
        let mut scene = PaintContext::new();
        scene.draw_display_list(Point::ZERO, leaking);
        scene.draw_display_list(Point::ZERO, after.clone());
        assert_eq!(scene.into_display_list().damage_since(&after, 1000), None);
    }

    #[test]
    fn retained_revision_diff_preserves_static_children_and_reports_removal() {
        let mut static_paint = PaintContext::new();
        static_paint.fill_rect(r(10., 100., 20., 20.), Color::WHITE);
        let static_list = static_paint.into_display_list();
        let make = |color, previous: Option<&DisplayList>| {
            let mut changing = PaintContext::new();
            changing.fill_rect(r(10., 10., 20., 20.), color);
            let mut ctx = PaintContext::new();
            ctx.draw_display_list(Point::ZERO, changing.into_display_list());
            ctx.draw_display_list(Point::ZERO, static_list.clone());
            if let Some(old) = previous {
                ctx.into_cached_layer_revision(r(0., 0., 200., 200.), old)
            } else {
                ctx.into_cached_layer(r(0., 0., 200., 200.))
            }
        };
        let first = make(Color::WHITE, None);
        let next = make(Color::BLACK, Some(&first));
        assert_eq!(first.cache_identity(), next.cache_identity());
        assert_ne!(first.identity(), next.identity());
        assert!(
            next.damage_since(&first, 2000)
                .unwrap()
                .iter()
                .all(|r| r.bottom() < 40.)
        );
        let removed = PaintContext::new().into_cached_layer_revision(r(0., 0., 200., 200.), &next);
        assert!(
            removed
                .damage_since(&next, 2000)
                .unwrap()
                .iter()
                .any(|r| r.bottom() > 100.)
        );
    }
    #[test]
    fn extension_footprints_follow_translation_and_clipping() {
        let mut ctx = PaintContext::new();
        ctx.push_clip(r(10., 10., 20., 20.));
        effect(&mut ctx, r(-10., -10., 40., 40.), r(0., 0., 50., 50.));
        ctx.pop_clip();
        let mut moved = PaintContext::new();
        moved.append_retained_at(&ctx, Point::new(100., 100.));
        let deps = moved.paint_dependencies(1000);
        assert_eq!(deps[0].writes, PaintRegion::Rect(r(110., 110., 20., 20.)));
        assert_eq!(deps[0].reads, PaintRegion::Rect(r(90., 90., 40., 40.)));
    }
}
