//! A frame that paints only what changed has the same pixels as one that paints
//! everything.

mod random_scene;

use random_scene::{Change, Host, Part, SIZE, Script, clips};
use scarlet_ui_core::platform::DamageRect;
use scarlet_ui_core::prelude::*;
use scarlet_ui_core::backend::{BackendFrame, CpuPaintRenderer, PaintBackend};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// How a backend wants its frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Pictures of parts of the window are kept as pixels.
    Pictures,
    /// Commands for each frame.
    Commands,
    /// Recordings that are kept and compared with those of the last frame.
    Recordings,
}

/// Keeps its pixels between frames and replaces only what is damaged.
struct Pixels {
    mode: Mode,
    renderer: Rc<RefCell<CpuPaintRenderer>>,
    painted: Rc<Cell<u64>>,
}

impl PaintBackend for Pixels {
    fn supports_retained_display_lists(&self) -> bool {
        self.mode == Mode::Recordings
    }

    fn uses_cpu_picture_cache(&self) -> bool {
        self.mode == Mode::Pictures
    }

    fn resize(&mut self, size: Size, scale: u32) {
        self.renderer.borrow_mut().resize(size, scale);
    }

    fn render<'a>(
        &'a mut self,
        context: &PaintContext<'_>,
        background: Color,
        damage: Option<&[Rect]>,
        physical: Option<&[DamageRect]>,
    ) -> Result<BackendFrame<'a>> {
        let mut renderer = self.renderer.borrow_mut();
        renderer.set_background_color(background);
        renderer.execute_with_damage(context, damage);
        let buffer = renderer.buffer();
        let all = u64::from(buffer.width()) * u64::from(buffer.height());
        let part = |areas: &[DamageRect]| {
            let areas = areas.iter().map(|area| u64::from(area.2 * area.3));
            areas.sum()
        };
        self.painted
            .set(self.painted.get() + physical.map_or(all, part));
        Ok(BackendFrame::External)
    }
}

struct Window {
    host: Host,
    mode: Mode,
    pixels: Rc<RefCell<CpuPaintRenderer>>,
    painted: Rc<Cell<u64>>,
}

impl Window {
    fn new(parts: &[Part], mode: Mode, scale: u32) -> Self {
        Self::of(mode, scale, |backend| Host::new(parts, scale, backend))
    }

    fn of(mode: Mode, scale: u32, host: impl FnOnce(Box<dyn PaintBackend>) -> Host) -> Self {
        let pixels = CpuPaintRenderer::new(SIZE, scale, Color::WHITE);
        let pixels = Rc::new(RefCell::new(pixels));
        let painted = Rc::new(Cell::new(0));
        let backend = Pixels {
            mode,
            renderer: pixels.clone(),
            painted: painted.clone(),
        };
        Self {
            host: host(Box::new(backend)),
            mode,
            pixels,
            painted,
        }
    }

    /// Forget everything that was painted.
    fn clear(&mut self) {
        let backend = Pixels {
            mode: self.mode,
            renderer: self.pixels.clone(),
            painted: self.painted.clone(),
        };
        self.host.pipeline.set_paint_backend(Box::new(backend));
        self.host.pipeline.request_redraw();
    }

    fn frame(&mut self) -> Vec<u32> {
        self.host.pipeline.render_for_present().unwrap();
        self.pixels.borrow().buffer().as_slice().to_vec()
    }
}

/// What is turned is sampled from a picture of the part that is painted, so its
/// colors are rounded a little differently.
fn is_same(shown: u32, expected: u32) -> bool {
    let (shown, expected) = (shown.to_ne_bytes(), expected.to_ne_bytes());
    (shown.iter().zip(expected)).all(|(shown, expected)| shown.abs_diff(expected) <= 2)
}

/// The first frame with wrong pixels and where they are.
fn wrong(script: &Script, mode: Mode, scale: u32, painted: &mut u64) -> Option<String> {
    let mut partial = Window::new(&script.parts, mode, scale);
    let mut whole = Window::new(&script.parts, mode, scale);
    let width = (SIZE.width as u32 * scale).div_ceil(1000) as usize;
    let mut result = None;
    let nothing: &[Change] = &[];
    for (index, changes) in std::iter::once(nothing)
        .chain(script.frames.iter().map(Vec::as_slice))
        .enumerate()
    {
        for change in changes {
            partial.host.change(*change);
            whole.host.change(*change);
        }
        let shown = partial.frame();
        whole.clear();
        let expected = whole.frame();
        let mut around = (usize::MAX, usize::MAX, 0, 0);
        let mut count = 0;
        for at in (0..shown.len()).filter(|&at| !is_same(shown[at], expected[at])) {
            let (x, y) = (at % width, at / width);
            around = (
                around.0.min(x),
                around.1.min(y),
                around.2.max(x + 1),
                around.3.max(y + 1),
            );
            count += 1;
        }
        if count > 0 {
            let (left, top, ..) = around;
            let (shown, expected) = (shown[top * width + left], expected[top * width + left]);
            result = Some(format!(
                "frame {index}: {count} pixels in {around:?}, first {shown:x} for {expected:x}"
            ));
            break;
        }
    }
    *painted += partial.painted.get();
    result
}

fn check(seed: u32, frames: usize, mode: Mode, scale: u32, painted: &mut u64) -> Option<String> {
    // Windows with no other glass for the modes that can have it, too.
    let plain = mode == Mode::Pictures || seed / 8 % 2 == 1;
    let script = Script::random(seed, frames, plain);
    wrong(&script, mode, scale, painted)?;
    let fails = |script: &Script| wrong(script, mode, scale, &mut 0).is_some();
    let script = script.reduce(&fails);
    let wrong = wrong(&script, mode, scale, &mut 0).unwrap();
    Some(format!(
        "seed {seed}, {mode:?} at {scale}: {wrong}\n{script:?}"
    ))
}

/// More than this is run with STALE_FIRST, STALE_SEEDS and STALE_FRAMES, one mode
/// alone with STALE_MODE. A script that fails is cut down to what it needs for that.
#[test]
fn a_partial_frame_has_the_pixels_of_a_whole_one() {
    let number =
        |name: &str, other: u32| std::env::var(name).map_or(other, |value| value.parse().unwrap());
    let (first, count) = (number("STALE_FIRST", 1), number("STALE_SEEDS", 4));
    let frames = number("STALE_FRAMES", 15) as usize;
    let only = std::env::var("STALE_MODE").unwrap_or_default();
    let modes = [Mode::Pictures, Mode::Commands, Mode::Recordings];
    let mut found = Vec::new();
    for mode in modes
        .into_iter()
        .filter(|mode| format!("{mode:?}").contains(&only))
    {
        let mut painted = 0;
        for seed in first..first + count {
            let scale = [1000, 1250, 1500, 2000][seed as usize % 4];
            if let Some(wrong) = check(seed, frames, mode, scale, &mut painted) {
                println!("{wrong}");
                found.push((mode, seed));
            }
        }
        println!("{mode:?}: painted {painted} pixels");
    }
    assert!(found.is_empty(), "wrong pixels with {found:?}");
}

/// Scripts that once left wrong pixels, cut down to one cause each.
#[test]
fn what_left_wrong_pixels_before() {
    use Change::*;
    let mut wrongs = Vec::new();
    let mut run = |cause, parts: &[Part], frames: Vec<Vec<Change>>, mode, scale| {
        let parts = parts.to_vec();
        if let Some(wrong) = wrong(&Script { parts, frames }, mode, scale, &mut 0) {
            wrongs.push(format!("{cause}: {wrong}"));
        }
    };
    let frames = vec![vec![Move(34.0)], vec![Move(28.0)]];
    run(
        "content outside of its parent",
        &[],
        frames,
        Mode::Commands,
        1000,
    );
    let frames = vec![vec![Row(0, 5, true)], vec![Advance(32)]];
    let parts = [Part::Narrow];
    run(
        "content of a parent without width",
        &parts,
        frames,
        Mode::Recordings,
        1500,
    );
    let frames = vec![
        vec![Move(17.5)],
        vec![Row(6, 9, false)],
        vec![Row(2, 7, true)],
        vec![Reverse(true)],
        vec![Advance(48)],
        vec![Advance(16)],
    ];
    run(
        "one row too many was cleared",
        &[],
        frames,
        Mode::Recordings,
        1250,
    );
    let frames = vec![vec![Turn(41.0, 1.125)], vec![Fade(0.25)]];
    let parts = [Part::Turned];
    run(
        "one column too many was drawn",
        &parts,
        frames,
        Mode::Commands,
        1250,
    );
    let frames = vec![
        vec![Row(8, 3, false)],
        vec![Reverse(false)],
        vec![Fade(0.75)],
    ];
    let parts = [Part::Clip];
    run(
        "a pixel that a clip cuts",
        &parts,
        frames,
        Mode::Recordings,
        1250,
    );
    let frames = vec![vec![Color(4)]];
    let parts = [Part::Plain];
    run(
        "a picture between two pixels",
        &parts,
        frames,
        Mode::Pictures,
        1250,
    );
    let frames = vec![vec![Row(11, 3, true)], vec![Advance(48)]];
    run(
        "a move inside of a picture",
        &parts,
        frames,
        Mode::Pictures,
        1000,
    );
    let parts = [Part::Nested, Part::Plain, Part::Glimpse];
    run(
        "pictures between two pixels when glass comes",
        &parts,
        vec![vec![Popover], vec![Popover]],
        Mode::Pictures,
        1500,
    );
    let frames = vec![vec![Row(11, 2, true)], vec![Move(30.5)], vec![Popover]];
    let parts = [Part::Plain, Part::Glimpse];
    run(
        "content outside of a picture when glass comes",
        &parts,
        frames,
        Mode::Pictures,
        1000,
    );
    let frames = vec![vec![Scroll(112.0, 40.0, 0.0, -0.5)]];
    let parts = [Part::Sticky, Part::Clip, Part::Plain];
    run("a clip around a clip", &parts, frames, Mode::Pictures, 1000);
    let frames = vec![
        vec![Row(9, 11, false)],
        vec![Row(9, 13, true)],
        vec![Advance(16)],
        vec![Row(1, 5, false)],
        vec![Row(5, 12, true), Row(9, 13, false)],
        vec![Row(6, 4, false)],
    ];
    run(
        "a view that is back at once",
        &[],
        frames,
        Mode::Recordings,
        2000,
    );
    let frames = vec![
        vec![Row(2, 6, false)],
        vec![Row(4, 6, true)],
        vec![Row(5, 2, false), Size(6, 36.0, 15.0)],
        vec![Row(12, 5, true)],
        vec![Row(5, 1, false), Row(8, 2, false)],
        vec![Row(3, 8, true)],
        vec![Reverse(true), Row(7, 9, true)],
        vec![Reverse(true)],
        vec![Row(12, 12, true)],
        vec![Row(2, 7, true), Reverse(true)],
        vec![Advance(16)],
        vec![Advance(16)],
        vec![Reverse(false)],
        vec![Advance(16)],
        vec![Advance(16)],
        vec![Move(24.0)],
    ];
    run(
        "a change in a pixel that a clip cuts",
        &[],
        frames,
        Mode::Commands,
        1250,
    );
    let frames = vec![vec![Row(11, 3, true)], vec![Size(11, 43.0, 14.0)]];
    let parts = [Part::Plain];
    run(
        "another size of a picture in a picture",
        &parts,
        frames,
        Mode::Pictures,
        1000,
    );
    let frames = vec![vec![Row(1, 5, false)], vec![Move(6.25)]];
    run(
        "one row too many of a shadow",
        &[],
        frames,
        Mode::Recordings,
        1250,
    );
    let frames = vec![
        vec![Row(9, 4, false)],
        vec![Row(4, 10, false)],
        vec![Row(9, 9, true)],
        vec![Turn(84.0, 0.75)],
        vec![Move(39.5)],
        vec![Row(13, 0, false), Reverse(false)],
        vec![Color(0)],
    ];
    let parts = [Part::Turned];
    run(
        "an edge just where it is sampled",
        &parts,
        frames,
        Mode::Commands,
        1500,
    );
    let frames = vec![
        vec![Move(33.5)],
        vec![Scroll(121.0, 60.0, 0.0, -24.5)],
        vec![Move(26.25)],
    ];
    let parts = [Part::Nested, Part::Plain];
    run(
        "a move after the content was scrolled",
        &parts,
        frames,
        Mode::Pictures,
        1500,
    );
    assert!(wrongs.is_empty(), "{wrongs:#?}");
}

/// Neither in frames that paint only what changed nor in those of kept pictures.
#[test]
fn clip_shapes_leave_no_pixels_and_look_the_same_in_every_mode() {
    let mut wrongs = Vec::new();
    for scale in [1000, 1250, 1500, 2000] {
        for mode in [Mode::Pictures, Mode::Commands, Mode::Recordings] {
            // Pictures between pixels are rounded to them, unlike commands.
            let rounds = mode == Mode::Pictures && scale % 1000 != 0;
            let whole_mode = if rounds { mode } else { Mode::Commands };
            let new = |mode_of_window| {
                let clips = clips::Clips::new(mode == Mode::Pictures);
                let view = clips.view();
                let host = |backend| Host::with(view, scale, backend);
                (clips, Window::of(mode_of_window, scale, host))
            };
            let (mut partial, mut whole) = (new(mode), new(whole_mode));
            for frame in 0..clips::FRAMES {
                for (clips, window) in [&mut partial, &mut whole] {
                    clips::change(&mut window.host, clips, frame);
                }
                whole.1.clear();
                let (shown, expected) = (partial.1.frame(), whole.1.frame());
                let width = (SIZE.width as u32 * scale).div_ceil(1000) as usize;
                let differs: Vec<_> = (0..shown.len())
                    .filter(|&at| !is_same(shown[at], expected[at]))
                    .map(|at| (at % width, at / width))
                    .collect();
                if let Some(first) = differs.first() {
                    let count = differs.len();
                    wrongs.push(format!(
                        "{mode:?} at {scale}, frame {frame}: {count} pixels, first {first:?}"
                    ));
                }
            }
        }
    }
    assert!(wrongs.is_empty(), "{wrongs:#?}");
}
