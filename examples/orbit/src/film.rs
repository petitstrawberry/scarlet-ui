//! Runs the real application without a window and takes pictures of it.
//!
//! `ORBIT_FILM` names a script with one step per line, which is the time in
//! milliseconds, a verb and its arguments:
//!
//! ```text
//! 3500 shot opening
//! 3600 move 680 800
//! 3700 click 680 800
//! 4000 key Space
//! ```

use crate::ui::Orbit;
use scarlet_ui::{
    application::ApplicationRunner,
    buffer::Buffer,
    platform::DamageRect,
    event::{KeyCode, KeyModifiers, ScrollSource, WheelPhase},
    platform::{PlatformBackend, PlatformWindow, WindowCreateRequest},
    prelude::*,
    backend::{BackendFrame, PaintBackend}, drawing::PaintContext,
};
use scarlet_ui_renderer_sgfx::SgfxPaintEncoder;
use sgfx_core::ir::TextureFormat;
use sgfx_backend_wgpu::{Context, Device, Resources};
use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};

/// What the script and the window share.
#[derive(Default)]
struct Studio {
    events: RefCell<VecDeque<Event>>,
    shots: RefCell<Vec<String>>,
    /// Names of pictures to take of the coming frames, one each.
    burst: RefCell<VecDeque<String>>,
    frames: Cell<u32>,
    drawing: Cell<Duration>,
    slowest: Cell<Duration>,
    failures: Cell<u32>,
}

struct Projector {
    context: Context,
    encoder: SgfxPaintEncoder,
    resources: Resources,
    scale: u32,
    studio: Rc<Studio>,
    /// Whole frames alternate between two targets, as in a window.
    slot: usize,
}

impl Projector {
    fn target(context: &Context, width: u32, height: u32) -> (SgfxPaintEncoder, Resources) {
        let mut encoder = SgfxPaintEncoder::new(width, height, true).unwrap();
        encoder.set_analytic_glass(true);
        let mut resources = context.create_resources(encoder.resource_table());
        for slot in 0..2 {
            let image = context.create_image(width, height, TextureFormat::Bgra8Unorm).unwrap();
            resources.map_image(encoder.target_texture(slot).unwrap(), image).unwrap();
        }
        (encoder, resources)
    }

    fn new(size: Size, scale: u32, studio: Rc<Studio>) -> Self {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::from_env_or_default());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("an adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor { required_limits: adapter.limits(), ..Default::default() },
            None,
        ))
        .unwrap();
        let context = Device::new(device, queue).create_context();
        let (encoder, resources) =
            Self::target(&context, size.width as u32 * scale / 1000, size.height as u32 * scale / 1000);
        Self { context, encoder, resources, scale, studio, slot: 1 }
    }

    fn save(&mut self, name: &str) {
        let pixels = self.resources.read_texture(self.encoder.target_texture(self.slot).unwrap()).unwrap();
        let (width, height) = (self.encoder.width(), self.encoder.height());
        // A bitmap file with its rows from top to bottom.
        let mut file = b"BM".to_vec();
        file.extend((54 + pixels.len() as u32).to_le_bytes());
        file.extend(0u32.to_le_bytes());
        file.extend(54u32.to_le_bytes());
        file.extend(40u32.to_le_bytes());
        file.extend((width as i32).to_le_bytes());
        file.extend((-(height as i32)).to_le_bytes());
        file.extend(1u16.to_le_bytes());
        file.extend(32u16.to_le_bytes());
        file.extend([0; 24]);
        file.extend(pixels);
        std::fs::write(format!("{name}.bmp"), file).unwrap();
    }
}

impl PaintBackend for Projector {
    fn repairs_backdrops_locally(&self) -> bool {
        true
    }
    fn supports_retained_display_lists(&self) -> bool {
        true
    }
    fn resize(&mut self, size: Size, scale: u32) {
        self.scale = scale;
        let (width, height) = (size.width as u32 * scale / 1000, size.height as u32 * scale / 1000);
        if (width, height) != (self.encoder.width(), self.encoder.height()) {
            (self.encoder, self.resources) = Self::target(&self.context, width, height);
        }
    }
    fn render<'a>(
        &'a mut self,
        paint: &PaintContext<'_>,
        background: Color,
        _: Option<&[Rect]>,
        damage: Option<&[DamageRect]>,
    ) -> scarlet_ui::Result<BackendFrame<'a>> {
        let began = Instant::now();
        let full = [(0, 0, self.encoder.width(), self.encoder.height())];
        if damage.is_none() {
            self.slot = 1 - self.slot;
        }
        let queue = self.context.create_queue();
        let result = self.encoder.encode_frame(
            &mut queue.executor(&mut self.resources),
            self.slot,
            None,
            paint,
            background,
            self.scale,
            damage.unwrap_or(&full),
        );
        if let Err(error) = result {
            eprintln!("render failed: {error}");
            self.studio.failures.set(self.studio.failures.get() + 1);
        }
        let took = began.elapsed();
        self.studio.frames.set(self.studio.frames.get() + 1);
        self.studio.drawing.set(self.studio.drawing.get() + took);
        self.studio.slowest.set(self.studio.slowest.get().max(took));
        let shots: Vec<_> = self.studio.shots.borrow_mut().drain(..).collect();
        let next = self.studio.burst.borrow_mut().pop_front();
        for name in shots.into_iter().chain(next) {
            self.save(&name);
        }
        Ok(BackendFrame::External)
    }
}

struct Screen {
    size: Size,
    scale: u32,
    studio: Rc<Studio>,
}

type Done = scarlet_ui::Result<()>;

impl PlatformWindow for Screen {
    fn new(_: &str, _: &str, _: Size) -> scarlet_ui::Result<Self> {
        unreachable!()
    }
    fn poll_event(&mut self) -> Option<Event> {
        let event = self.studio.events.borrow_mut().pop_front();
        if let Some(Event::Resize { width, height }) = &event {
            self.size = Size::new(*width as f32, *height as f32);
        }
        event
    }
    fn output_scale_milli(&self) -> u32 {
        self.scale
    }
    fn take_paint_backend(&mut self) -> scarlet_ui::Result<Option<Box<dyn PaintBackend>>> {
        Ok(Some(Box::new(Projector::new(self.size, self.scale, self.studio.clone()))))
    }
    fn present(&mut self, _: &Buffer) {}
    fn set_title(&mut self, _: &str) {}
    fn size(&self) -> Size {
        self.size
    }
    fn resize(&mut self, width: u32, height: u32) -> Done {
        self.size = Size::new(width as f32, height as f32);
        Ok(())
    }
    fn close(&mut self) -> Done {
        Ok(())
    }
    fn minimize(&mut self) -> Done {
        Ok(())
    }
    fn maximize(&mut self) -> Done {
        Ok(())
    }
    fn set_fullscreen(&mut self, _: bool) -> Done {
        Ok(())
    }
    fn restore(&mut self) -> Done {
        Ok(())
    }
    fn request_move(&mut self) -> Done {
        Ok(())
    }
    fn create_popup(&mut self, _: Point, _: Size) -> scarlet_ui::Result<u32> {
        Ok(1)
    }
    fn destroy_popup(&mut self, _: u32) -> Done {
        Ok(())
    }
    fn set_workarea(&mut self, _: i32, _: i32, _: u32, _: u32) -> Done {
        Ok(())
    }
    fn create_window_with_type(&mut self, _: &str, _: &str, _: Size, _: u32) -> scarlet_ui::Result<Self> {
        unreachable!()
    }
    fn move_window(&mut self, _: i32, _: i32) -> Done {
        Ok(())
    }
    fn set_window_type(&mut self, _: u32, _: u32) -> Done {
        Ok(())
    }
    fn get_screen_size(&mut self) -> scarlet_ui::Result<(u32, u32)> {
        Ok((1920, 1200))
    }
    fn surface_id(&self) -> u32 {
        1
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn set_resizable(&mut self, _: bool) -> Done {
        Ok(())
    }
    fn set_opaque(&mut self, _: bool) -> Done {
        Ok(())
    }
    fn set_menu_titles(&mut self, _: &str) -> Done {
        Ok(())
    }
}

struct Set {
    size: Size,
    scale: u32,
    studio: Rc<Studio>,
}

impl PlatformBackend for Set {
    fn output_scale_milli(&mut self) -> u32 {
        self.scale
    }
    fn create_window(&mut self, _: WindowCreateRequest) -> scarlet_ui::Result<Box<dyn PlatformWindow>> {
        Ok(Box::new(Screen { size: self.size, scale: self.scale, studio: self.studio.clone() }))
    }
}

fn number(name: &str, default: f32) -> f32 {
    std::env::var(name).ok().and_then(|value| value.parse().ok()).unwrap_or(default)
}

#[test]
fn film() {
    let Ok(script) = std::env::var("ORBIT_FILM") else {
        return;
    };
    let script = std::fs::read_to_string(script).unwrap();
    let steps: Vec<Vec<&str>> = script
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>())
        .filter(|step| !step.is_empty())
        .collect();
    let folder = std::env::var("ORBIT_SHOTS").unwrap_or_else(|_| ".".into());

    if let Ok(font) = std::env::var("ORBIT_FONT") {
        scarlet_ui::graphics::set_default_font(std::fs::read(font).unwrap().leak()).unwrap();
    }

    let studio = Rc::new(Studio::default());
    let size = Size::new(number("ORBIT_WIDTH", 1360.0), number("ORBIT_HEIGHT", 860.0));
    let set = Set { size, scale: number("ORBIT_SCALE", 1000.0) as u32, studio: studio.clone() };
    let loading = Instant::now();
    let app = Orbit::new();
    let model = app.model.clone();
    let mut tick = ApplicationRunner::new(Box::new(set)).into_tick(app).unwrap();
    println!("loaded in {:?}", loading.elapsed());

    let began = Instant::now();
    let mut steps = steps.into_iter().peekable();
    let mut busy = Duration::ZERO;
    while steps.peek().is_some() || !studio.shots.borrow().is_empty() || !studio.burst.borrow().is_empty() {
        while steps
            .peek()
            .is_some_and(|step| began.elapsed() >= Duration::from_millis(step[0].parse().unwrap()))
        {
            let step = steps.next().unwrap();
            let at = |i: usize| step[i].parse::<f32>().unwrap();
            let send = |event| studio.events.borrow_mut().push_back(event);
            let mouse = |event| send(Event::Mouse(event));
            let press = |x, y, click_count| MouseEvent::ButtonPressed { button: MouseButton::Left, x, y, click_count };
            let release = |x, y, click_count| MouseEvent::ButtonReleased { button: MouseButton::Left, x, y, click_count };
            match step[1] {
                "shot" => studio.shots.borrow_mut().push(format!("{folder}/{}", step[2])),
                "burst" => studio
                    .burst
                    .borrow_mut()
                    .extend((0..at(3) as usize).map(|i| format!("{folder}/{}_{i:02}", step[2]))),
                "move" => mouse(MouseEvent::Moved { x: at(2), y: at(3) }),
                "down" => mouse(press(at(2), at(3), 1)),
                "up" => mouse(release(at(2), at(3), 1)),
                "click" => {
                    mouse(MouseEvent::Moved { x: at(2), y: at(3) });
                    mouse(press(at(2), at(3), 1));
                    mouse(release(at(2), at(3), 1));
                }
                "menu" => {
                    let (button, x, y) = (MouseButton::Right, at(2), at(3));
                    mouse(MouseEvent::Moved { x, y });
                    mouse(MouseEvent::ButtonPressed { button, x, y, click_count: 1 });
                    mouse(MouseEvent::ButtonReleased { button, x, y, click_count: 1 });
                }
                "wheel" => mouse(MouseEvent::Wheel {
                    delta_x: 0.0,
                    delta_y: at(4),
                    x: at(2),
                    y: at(3),
                    phase: WheelPhase::Moved,
                    source: ScrollSource::Wheel,
                }),
                "key" => {
                    let keycode = match step[2] {
                        "Space" => KeyCode::Space,
                        "Left" => KeyCode::Left,
                        "Right" => KeyCode::Right,
                        "Up" => KeyCode::Up,
                        "Down" => KeyCode::Down,
                        "Enter" => KeyCode::Enter,
                        "Escape" => KeyCode::Escape,
                        letter => KeyCode::Char(letter.chars().next().unwrap()),
                    };
                    let command = step.get(3) == Some(&"command");
                    let modifiers = KeyModifiers {
                        super_key: command && cfg!(target_os = "macos"),
                        control: command && !cfg!(target_os = "macos"),
                        ..Default::default()
                    };
                    send(Event::Keyboard(KeyEvent::Pressed { keycode, modifiers }));
                    send(Event::Keyboard(KeyEvent::Released { keycode, modifiers }));
                }
                "type" => step[2].chars().for_each(|c| send(Event::Keyboard(KeyEvent::Char { c }))),
                "resize" => send(Event::Resize { width: at(2) as u32, height: at(3) as u32 }),
                "visit" => model.select(Some(at(2) as usize)),
                "stats" => {
                    let frames = studio.frames.replace(0).max(1);
                    println!(
                        "{:>6} ms: {frames} frames, drawing {:?}, slowest {:?}, whole tick {:?}, {} failures, load {:?}, {:?} {:?} {:?} route {:?}",
                        step[0],
                        studio.drawing.replace(Duration::ZERO) / frames,
                        studio.slowest.replace(Duration::ZERO),
                        std::mem::take(&mut busy) / frames,
                        studio.failures.get(),
                        model.world().load,
                        model.selected.get(),
                        model.voyage.get(),
                        model.star.get(),
                        model.route.get().iter().map(|stop| stop.body).collect::<Vec<_>>(),
                    );
                }
                verb => panic!("unknown step {verb}"),
            }
        }
        let start = Instant::now();
        let Some(wait) = tick().unwrap() else { break };
        busy += start.elapsed();
        std::thread::sleep(wait.min(Duration::from_millis(4)));
    }
    assert_eq!(studio.failures.get(), 0);
}
