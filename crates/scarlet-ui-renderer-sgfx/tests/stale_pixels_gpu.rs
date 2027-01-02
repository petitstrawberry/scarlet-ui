//! A frame that paints only what changed, from recordings and tiles that are
//! kept, looks like one that draws every command.
#![cfg(not(target_arch = "wasm32"))]

#[path = "../../scarlet-ui-core/tests/random_scene/mod.rs"]
mod random_scene;

use random_scene::{CLIP, Change, Host, Part, SIZE, Script, clips};
use scarlet_ui_core::platform::DamageRect;
use scarlet_ui_core::prelude::*;
use scarlet_ui_core::backend::{BackendFrame, CpuPaintBackend, PaintBackend};
use scarlet_ui_renderer_sgfx::SgfxPaintEncoder;
use sgfx_core::ir::{TextureFormat, TextureId};
use sgfx_backend_wgpu::{Context, Device, Resources};
use scarlet_ui_core::element::{ComponentElement, Element};
use scarlet_ui_core::state::Listenable;
use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

fn context() -> Option<Context> {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::from_env_or_default());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        force_fallback_adapter: true,
        ..Default::default()
    }))
    .or_else(|| pollster::block_on(instance.request_adapter(&Default::default())))
    .filter(|adapter| {
        adapter
            .get_downlevel_capabilities()
            .flags
            .contains(wgpu::DownlevelFlags::VIEW_FORMATS)
    });
    let device = adapter.and_then(|adapter| {
        pollster::block_on(adapter.request_device(&Default::default(), None)).ok()
    });
    if device.is_none() {
        assert!(
            std::env::var_os("SCARLET_REQUIRE_GPU_TESTS").is_none(),
            "GPU comparison requested but no usable WGPU adapter"
        );
        eprintln!("SKIP: no usable WGPU adapter; repainted pixels unverified");
    }
    device.map(|(device, queue)| Device::new(device, queue).create_context())
}

/// A window that is kept between frames.
struct Target {
    context: Context,
    encoder: SgfxPaintEncoder,
    resources: Resources,
    texture: TextureId,
    size: (u32, u32),
    scale: u32,
}

impl Target {
    fn new(context: &Context, scale: u32) -> Self {
        let pixels = |points: f32| (points as u32 * scale).div_ceil(1000);
        let size = (pixels(SIZE.width), pixels(SIZE.height));
        let encoder = SgfxPaintEncoder::new(size.0, size.1, false).unwrap();
        let texture = encoder.target_texture(0).unwrap();
        let mut resources = context.create_resources(encoder.resource_table());
        let image = context
            .create_image(size.0, size.1, TextureFormat::Bgra8Unorm)
            .unwrap();
        resources.map_image(texture, image).unwrap();
        Self {
            context: context.clone(),
            encoder,
            resources,
            texture,
            size,
            scale,
        }
    }

    fn pixels(&mut self) -> Vec<u8> {
        self.resources.read_texture(self.texture).unwrap()
    }
}

struct Backend {
    target: Rc<RefCell<Target>>,
    /// Whether recordings, their tiles and the last picture are kept.
    keeps: bool,
    /// The damage of every frame it was asked to draw.
    damages: Rc<RefCell<Vec<Option<Vec<DamageRect>>>>>,
}

impl PaintBackend for Backend {
    fn repairs_backdrops_locally(&self) -> bool {
        true
    }

    fn supports_retained_display_lists(&self) -> bool {
        self.keeps
    }

    fn resize(&mut self, _: Size, _: u32) {}

    fn render<'a>(
        &'a mut self,
        paint: &PaintContext<'_>,
        background: Color,
        _: Option<&[Rect]>,
        damage: Option<&[DamageRect]>,
    ) -> Result<BackendFrame<'a>> {
        self.damages.borrow_mut().push(damage.map(<[DamageRect]>::to_vec));
        let target = &mut *self.target.borrow_mut();
        let all = [(0, 0, target.size.0, target.size.1)];
        let areas = damage.filter(|_| self.keeps).unwrap_or(&all);
        target
            .encoder
            .encode_frame(
                &mut target
                    .context
                    .create_queue()
                    .executor(&mut target.resources),
                0,
                None,
                paint,
                background,
                target.scale,
                areas,
            )
            .unwrap();
        Ok(BackendFrame::External)
    }
}

/// The first frame with wrong pixels and where they are.
fn wrong(context: &Context, script: &Script, scale: u32) -> Option<String> {
    let host = |keeps| {
        let target = Rc::new(RefCell::new(Target::new(context, scale)));
        let backend = Backend {
            target: target.clone(),
            keeps,
            damages: Rc::default(),
        };
        (Host::new(&script.parts, scale, Box::new(backend)), target)
    };
    let (mut partial, shown) = host(true);
    let (mut whole, expected) = host(false);
    let is_clipped = script.parts.contains(&Part::Clip);
    let nothing: &[Change] = &[];
    let frames = script.frames.iter().map(Vec::as_slice);
    for (index, changes) in std::iter::once(nothing).chain(frames).enumerate() {
        for change in changes {
            partial.change(*change);
            whole.change(*change);
        }
        partial.pipeline.render_for_present().unwrap();
        whole.pipeline.request_redraw();
        whole.pipeline.render_for_present().unwrap();
        let (shown, expected) = (shown.borrow_mut().pixels(), expected.borrow_mut().pixels());
        let width = (SIZE.width as u32 * scale).div_ceil(1000) as usize;
        let differs = |at: &usize| {
            let point = |pixel: usize| (pixel as f32 + 0.5) * 1000.0 / scale as f32;
            shown[*at].abs_diff(expected[*at]) > TOLERANCE
                && !(is_clipped && is_on_corner(point(at / 4 % width), point(at / 4 / width)))
        };
        let places: Vec<_> = (0..shown.len())
            .filter(differs)
            .map(|at| (at / 4 % width, at / 4 / width))
            .collect();
        if let Some((x, y)) = places.first() {
            let worst = (shown.iter().zip(&expected)).map(|(a, b)| a.abs_diff(*b));
            let columns = places.iter().map(|(x, _)| *x);
            return Some(format!(
                "frame {index}: {} values from row {y} to {}, columns {} to {}, first at {x}, by up to {}",
                places.len(),
                places.last().unwrap().1,
                columns.clone().min().unwrap(),
                columns.max().unwrap(),
                worst.max().unwrap(),
            ));
        }
    }
    None
}

/// Whether a round corner of [`CLIP`] cuts this pixel. Where shapes on top of each
/// other are cut there, drawing each of them alone lets a little of the lower one
/// through, but not a tile with all of them.
fn is_on_corner(x: f32, y: f32) -> bool {
    let (clip, radius) = CLIP;
    let [across, down] = [
        (clip.left() + radius - x).max(x - clip.right() + radius),
        (clip.top() + radius - y).max(y - clip.bottom() + radius),
    ];
    across > 0.0 && down > 0.0 && (across.hypot(down) - radius).abs() < 1.0
}

/// Tiles and kept meshes round a little differently.
const TOLERANCE: u8 = 4;

/// More than this is run with STALE_FIRST, STALE_SEEDS and STALE_FRAMES.
#[test]
fn a_partial_frame_has_the_pixels_of_a_whole_one() {
    let Some(context) = context() else {
        return;
    };
    let number =
        |name: &str, other: u32| std::env::var(name).map_or(other, |value| value.parse().unwrap());
    let (first, count) = (number("STALE_FIRST", 1), number("STALE_SEEDS", 4));
    let frames = number("STALE_FRAMES", 20) as usize;
    let mut found = Vec::new();
    for seed in first..first + count {
        let scale = [1000, 1250, 1500, 2000][seed as usize % 4];
        let script = Script::random(seed, frames, false);
        if wrong(&context, &script, scale).is_none() {
            continue;
        }
        let script = script.reduce(&|script| wrong(&context, script, scale).is_some());
        let wrong = wrong(&context, &script, scale).unwrap();
        println!("seed {seed} at {scale}: {wrong}\n{script:?}");
        found.push(seed);
    }
    assert!(found.is_empty(), "wrong with {found:?}");
}

/// A kept mesh of a turned view had edges of another width than one of this
/// frame, if something in it was turned as well.
#[test]
fn edges_in_a_kept_turned_view_are_as_wide() {
    let Some(context) = context() else {
        return;
    };
    let script = Script {
        parts: vec![Part::Field, Part::Turned],
        frames: vec![vec![Change::Turn(84.0, 1.375)], vec![Change::Type('l')]],
    };
    assert_eq!(wrong(&context, &script, 1000), None);
}

/// Whether each value lies between those of the pixels around it. Edges are
/// softened a little differently by each way to draw them, but nothing may be left
/// next to one.
fn is_like(
    shown: &[u8],
    expected: &[u8],
    width: usize,
    tolerance: u8,
) -> core::result::Result<(), String> {
    let height = expected.len() / 4 / width;
    for at in 0..expected.len() {
        if shown[at].abs_diff(expected[at]) <= tolerance {
            continue;
        }
        let (x, y) = (at / 4 % width, at / 4 / width);
        let near = (y.saturating_sub(1)..(y + 2).min(height)).flat_map(|y| {
            let columns = x.saturating_sub(1)..(x + 2).min(width);
            columns.map(move |x| expected[(y * width + x) * 4 + at % 4])
        });
        let (least, most) = near.fold((255, 0), |(a, b), it| (it.min(a), it.max(b)));
        let is_between = shown[at] >= least.saturating_sub(tolerance)
            && shown[at] <= most.saturating_add(tolerance);
        if !is_between {
            return Err(format!(
                "({x}, {y}): {} not in {least} to {most}",
                shown[at]
            ));
        }
    }
    Ok(())
}

/// Clips to shapes look like those of the CPU, also where only what changed is
/// painted.
#[test]
fn clip_shapes_leave_no_pixels_and_look_as_on_the_cpu() {
    let Some(context) = context() else {
        return;
    };
    let mut wrongs = Vec::new();
    for (scale, analytic) in [1000, 1250, 1500, 2000]
        .into_iter()
        .flat_map(|scale| [(scale, false), (scale, true)])
    {
        let width = (SIZE.width as usize * scale as usize).div_ceil(1000);
        let new = |backend: Box<dyn PaintBackend>| {
            let clips = clips::Clips::new(false);
            let view = clips.view();
            (clips, Host::with(view, scale, backend))
        };
        let gpu = |keeps| {
            let mut target = Target::new(&context, scale);
            target.encoder.set_analytic_glass(analytic);
            let target = Rc::new(RefCell::new(target));
            let backend = Backend {
                target: target.clone(),
                keeps,
                damages: Rc::default(),
            };
            (new(Box::new(backend)), target)
        };
        let (mut partial, shown) = gpu(true);
        let (mut whole, expected) = gpu(false);
        let mut cpu = new(Box::new(CpuPaintBackend::new(SIZE, scale, Color::WHITE)));
        for frame in 0..clips::FRAMES {
            for (clips, host) in [&mut partial, &mut whole, &mut cpu] {
                clips::change(host, clips, frame);
            }
            partial.1.pipeline.render_for_present().unwrap();
            whole.1.pipeline.request_redraw();
            whole.1.pipeline.render_for_present().unwrap();
            cpu.1.pipeline.request_redraw();
            let on_cpu = cpu.1.pipeline.render().unwrap();
            let on_cpu: Vec<u8> = (on_cpu.as_slice().iter())
                .flat_map(|pixel| pixel.to_ne_bytes())
                .collect();
            let (shown, expected) = (shown.borrow_mut().pixels(), expected.borrow_mut().pixels());
            let what = [
                ("kept", is_like(&shown, &expected, width, 60)),
                ("CPU", is_like(&on_cpu, &expected, width, 60)),
            ];
            // The edge of glass is soft as well. Glass that is bent by its corners
            // differs in a few pixels, and half pixels are rounded differently.
            let glass = 98 * scale as usize / 1000 * width * 4;
            let far = |(a, b): (&u8, &u8)| a.abs_diff(*b) > 48;
            let count = (expected[glass..].iter().zip(&on_cpu[glass..])).filter(|it| far(*it));
            let count = count.count();
            let most = if analytic { 0 } else { 40 };
            if scale != 1250 && count > most {
                wrongs.push(format!(
                    "glass {scale} {analytic} frame {frame}: {count} values"
                ));
            }
            for (what, result) in what {
                if let Err(wrong) = result {
                    wrongs.push(format!("{what} {scale} {analytic} frame {frame}: {wrong}"));
                }
            }
        }
    }
    assert!(wrongs.is_empty(), "{wrongs:#?}");
}

/// A rounded clip that is turned and sits at a fractional place, repainted
/// after sub-pixel moves, a turn and a color change.
#[derive(Clone)]
struct TurnedClip {
    offset: State<f32>,
    turn: State<f32>,
    color: State<Color>,
}

impl View for TurnedClip {
    fn create_element(&self) -> Box<dyn Element> {
        Box::new(ComponentElement::new_with_builder(self.clone(), |view| {
            Box::new(
                Rectangle::new()
                    .fill(view.color.get())
                    .frame(120.0, 80.0)
                    .clip_shape(RoundedRectangle::new(18.0))
                    .rotation_effect(view.turn.get())
                    .offset(view.offset.get(), 7.7),
            )
        }))
    }

    fn listenables(&self) -> Vec<&dyn Listenable> {
        vec![&self.offset, &self.turn, &self.color]
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A frame that paints only what changed of a turned fractional clip has the
/// pixels of a whole one.
#[test]
fn turned_fractional_clips_match_when_repainted_partly() {
    let Some(context) = context() else {
        return;
    };
    let mut wrongs = Vec::new();
    for scale in [1000, 1500, 2000] {
        let make = |keeps: bool| {
            let target = Rc::new(RefCell::new(Target::new(&context, scale)));
            let backend = Backend {
                target: target.clone(),
                keeps,
                damages: Rc::default(),
            };
            let view = TurnedClip {
                offset: State::new(10.3),
                turn: State::new(20.0),
                color: State::new(Color::RED),
            };
            let states = view.clone();
            (
                Host::with(AnyView::new(view), scale, Box::new(backend)),
                target,
                states,
            )
        };
        let (mut partial, shown, by_partial) = make(true);
        let (mut whole, expected, by_whole) = make(false);
        let steps: Vec<&dyn Fn(&TurnedClip)> = vec![
            &|_| {},
            &|view: &TurnedClip| view.offset.set(10.7),
            &|view: &TurnedClip| view.turn.set(23.0),
            &|view: &TurnedClip| view.color.set(Color::BLUE),
            &|view: &TurnedClip| view.offset.set(13.9),
            &|view: &TurnedClip| view.turn.set(20.0),
        ];
        for (frame, step) in steps.iter().enumerate() {
            step(&by_partial);
            step(&by_whole);
            partial.pipeline.render_for_present().unwrap();
            whole.pipeline.request_redraw();
            whole.pipeline.render_for_present().unwrap();
            let (shown, expected) = (shown.borrow_mut().pixels(), expected.borrow_mut().pixels());
            let width = (SIZE.width as u32 * scale).div_ceil(1000) as usize;
            let (mut count, mut worst, mut first) = (0, 0u8, None);
            for (at, (a, b)) in shown.iter().zip(&expected).enumerate() {
                let diff = a.abs_diff(*b);
                if diff > TOLERANCE {
                    count += 1;
                    worst = worst.max(diff);
                    if first.is_none() {
                        first = Some((at / 4 % width, at / 4 / width));
                    }
                }
            }
            if count > 0 {
                wrongs.push(format!(
                    "scale {scale} frame {frame}: {count} values, first at {first:?}, worst {worst}"
                ));
            }
        }
    }
    assert!(wrongs.is_empty(), "{wrongs:#?}");
}

/// After grabbing and releasing a selection mark, scrolling at double scale
/// repaints like a whole frame (within the tile tolerance).
#[test]
fn selection_mark_repainted_partly_at_double_scale() {
    use scarlet_ui_core::event::{MouseButton, MouseEvent, ScrollSource, WheelPhase};
    use std::time::Duration;
    let Some(context) = context() else {
        return;
    };
    fn view() -> AnyView {
        let selected = State::new(2);
        let cell = |w: f32, h: f32, value: i32, label: &str| {
            Text::new(label.to_owned()).frame(w, h).selection_item(value)
        };
        let mark_row = HStack::new((
            cell(40.0, 24.0, 1, "One"),
            cell(60.0, 34.0, 2, "Two"),
            cell(100.0, 44.0, 3, "Three"),
        ))
        .spacing(6.0)
        .selection_mark(selected);
        let mut parts: Vec<Box<dyn View>> = vec![Box::new(mark_row)];
        for i in 0..10 {
            parts.push(Box::new(Text::new(format!("Row {i}")).frame(200.0, 30.0)));
        }
        AnyView::new(ScrollView::new(VStack::new(parts).spacing(4.0)))
    }
    fn send(host: &mut Host, event: MouseEvent) {
        host.pipeline.handle_event(&Event::Mouse(event));
    }
    fn step(host: &mut Host, index: usize) {
        match index {
            0 => {}
            1 => {
                send(host, MouseEvent::Moved { x: 76.0, y: 17.0 });
                send(host, MouseEvent::ButtonPressed { button: MouseButton::Left, x: 76.0, y: 17.0, click_count: 1 });
                send(host, MouseEvent::Moved { x: 150.0, y: 17.0 });
                send(host, MouseEvent::ButtonReleased { button: MouseButton::Left, x: 150.0, y: 17.0, click_count: 1 });
            }
            2.. => {
                let delta = [-7.5f32, -3.25, 2.5, -11.75][index - 2];
                send(host, MouseEvent::Wheel { x: 110.0, y: 90.0, delta_x: 0.0, delta_y: 0.0, phase: WheelPhase::Started, source: ScrollSource::Trackpad });
                send(host, MouseEvent::Wheel { x: 110.0, y: 90.0, delta_x: 0.0, delta_y: delta, phase: WheelPhase::Moved, source: ScrollSource::Trackpad });
            }
            _ => unreachable!(),
        }
        host.pipeline.advance_animations(Duration::from_millis(16));
    }
    let mut wrongs = Vec::new();
    for scale in [2000u32] {
        let make = |keeps: bool| {
            let target = Rc::new(RefCell::new(Target::new(&context, scale)));
            let backend = Backend {
                target: target.clone(),
                keeps,
                damages: Rc::default(),
            };
            (
                Host::with(view(), scale, Box::new(backend)),
                target,
            )
        };
        let (mut partial, shown) = make(true);
        let (mut whole, expected) = make(false);
        let width = (SIZE.width as u32 * scale).div_ceil(1000) as usize;
        for frame in 0..6 {
            step(&mut partial, frame);
            step(&mut whole, frame);
            partial.pipeline.render_for_present().unwrap();
            whole.pipeline.request_redraw();
            whole.pipeline.render_for_present().unwrap();
            let (shown, expected) = (shown.borrow_mut().pixels(), expected.borrow_mut().pixels());
            let (mut count, mut worst, mut first) = (0, 0u8, None);
            for (at, (a, b)) in shown.iter().zip(&expected).enumerate() {
                let diff = a.abs_diff(*b);
                // The mark's translucent body is composited through a tile
                // texture in the kept backend, which rounds by one step on
                // the first frame (197 values, worst 1, in CI). Guard the
                // suite tolerance like the other tile tests above.
                if diff > TOLERANCE {
                    count += 1;
                    worst = worst.max(diff);
                    if first.is_none() {
                        first = Some((at / 4 % width, at / 4 / width));
                    }
                }
            }
            if count > 0 {
                wrongs.push(format!(
                    "scale {scale} frame {frame}: {count} values, first at {first:?}, worst {worst}"
                ));
            }
        }
    }
    assert!(wrongs.is_empty(), "{wrongs:#?}");
}

/// The first frame of grabbing a selection mark, a held frame and the frames
/// in which its lens melts away damage only the mark, never the whole
/// target. A scroll right after the release leaves no pixels of the lens
/// behind. The scene has no other glass.
#[test]
fn selection_mark_glass_changes_damage_only_the_mark() {
    use scarlet_ui_core::event::{MouseButton, MouseEvent, ScrollSource, WheelPhase};
    use std::time::Duration;
    let Some(context) = context() else {
        return;
    };
    fn view() -> AnyView {
        let selected = State::new(2);
        let cell = |w: f32, h: f32, value: i32, label: &str| {
            Text::new(label.to_owned()).frame(w, h).selection_item(value)
        };
        let mark_row = HStack::new((
            cell(40.0, 24.0, 1, "One"),
            cell(60.0, 34.0, 2, "Two"),
            cell(100.0, 44.0, 3, "Three"),
        ))
        .spacing(6.0)
        .selection_mark(selected);
        let mut rows: Vec<Box<dyn View>> = Vec::new();
        for i in 0..10 {
            rows.push(Box::new(Text::new(format!("Row {i}")).frame(200.0, 30.0)));
        }
        let page = VStack::new((
            mark_row,
            ScrollView::new(VStack::new(rows).spacing(4.0)).frame(220.0, 120.0),
        ))
        .spacing(4.0);
        AnyView::new(page)
    }
    fn send(host: &mut Host, event: MouseEvent) {
        host.pipeline.handle_event(&Event::Mouse(event));
    }
    fn step(host: &mut Host, index: usize) {
        match index {
            0 => {}
            1 => {
                send(host, MouseEvent::Moved { x: 76.0, y: 17.0 });
                send(host, MouseEvent::ButtonPressed { button: MouseButton::Left, x: 76.0, y: 17.0, click_count: 1 });
            }
            4 => send(host, MouseEvent::Moved { x: 150.0, y: 17.0 }),
            5 => send(host, MouseEvent::ButtonReleased { button: MouseButton::Left, x: 150.0, y: 17.0, click_count: 1 }),
            6 => {
                send(host, MouseEvent::Wheel { x: 110.0, y: 90.0, delta_x: 0.0, delta_y: 0.0, phase: WheelPhase::Started, source: ScrollSource::Trackpad });
                send(host, MouseEvent::Wheel { x: 110.0, y: 90.0, delta_x: 0.0, delta_y: -12.0, phase: WheelPhase::Moved, source: ScrollSource::Trackpad });
            }
            _ => {}
        }
        host.pipeline.advance_animations(Duration::from_millis(16));
    }
    let mut wrongs = Vec::new();
    for scale in [1000u32, 2000] {
        let make = |keeps: bool| {
            let mut target = Target::new(&context, scale);
            target.encoder.set_analytic_glass(true);
            let target = Rc::new(RefCell::new(target));
            let damages = Rc::new(RefCell::new(Vec::new()));
            let backend = Backend {
                target: target.clone(),
                keeps,
                damages: damages.clone(),
            };
            (
                Host::with(view(), scale, Box::new(backend)),
                target,
                damages,
            )
        };
        let (mut partial, shown, damages) = make(true);
        let (mut whole, expected, _) = make(false);
        let width = (SIZE.width as u32 * scale).div_ceil(1000) as usize;
        let window_area = (SIZE.width as u64 * u64::from(scale) / 1000)
            * (SIZE.height as u64 * u64::from(scale) / 1000);
        for frame in 0..11 {
            step(&mut partial, frame);
            step(&mut whole, frame);
            partial.pipeline.render_for_present().unwrap();
            whole.pipeline.request_redraw();
            whole.pipeline.render_for_present().unwrap();
            let damage = damages
                .borrow()
                .last()
                .cloned()
                .flatten()
                .unwrap_or_default();
            let area: u64 = damage
                .iter()
                .map(|r| u64::from(r.2) * u64::from(r.3))
                .sum();
            match frame {
                // The first frame of the grab gains the glass, the third is
                // held, and the frames after the scroll lose it again.
                1 | 3 | 8 | 9 | 10 => {
                    if area == 0 || area * 3 > window_area {
                        wrongs.push(format!(
                            "scale {scale} frame {frame}: damage {damage:?} is not only the mark"
                        ));
                    }
                }
                _ => {}
            }
            let (shown, expected) =
                (shown.borrow_mut().pixels(), expected.borrow_mut().pixels());
            let (mut count, mut worst, mut first) = (0, 0u8, None);
            for (at, (a, b)) in shown.iter().zip(&expected).enumerate() {
                let diff = a.abs_diff(*b);
                if diff > TOLERANCE {
                    count += 1;
                    worst = worst.max(diff);
                    if first.is_none() {
                        first = Some((at / 4 % width, at / 4 / width));
                    }
                }
            }
            if count > 0 {
                wrongs.push(format!(
                    "scale {scale} frame {frame}: {count} values, first at {first:?}, worst {worst}"
                ));
            }
        }
    }
    assert!(wrongs.is_empty(), "{wrongs:#?}");
}
