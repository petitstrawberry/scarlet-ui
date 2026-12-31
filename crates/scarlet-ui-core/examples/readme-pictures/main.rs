//! The pictures of the README and the film at its top. Every pixel is
//! painted by the library's own CPU renderer, each picture from one window.
//!
//! cargo run --release -p scarlet-ui-core --example readme-pictures -- /tmp/readme [a|c|tea|film]
//!
//! They are laid out for the fonts Inter and JetBrains Mono (Debian: fonts-inter,
//! fonts-jetbrains-mono). `SCARLET_INTER` and `SCARLET_MONO` name other folders.
//! The film needs the program ffmpeg.
mod glass;
mod parts;
mod silk;
mod tea;
mod wall;

use scarlet_ui_core::{
    event::{TouchChange, TouchFrame, TouchPhase},
    generate_state_id,
    graphics::set_default_font,
    pipeline::RenderingPipeline,
    prelude::*,
    renderer::PresentedFrame,
};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

pub const WIDTH: f32 = 1280.0;
pub const HEIGHT: f32 = 640.0;
/// The pixels for a point. `SCARLET_SCALE=1` is enough for a trial.
fn scale() -> u32 {
    number("SCARLET_SCALE", 2)
}

fn number(name: &str, usual: u32) -> u32 {
    let value = std::env::var(name).ok();
    value.and_then(|value| value.parse().ok()).unwrap_or(usual)
}

/// The frames of a film in a second.
pub const FRAMES: u32 = 60;

pub fn state<T: Clone + 'static>(value: T) -> State<T> {
    State::new(generate_state_id(), value)
}

/// A window that is only ever drawn into memory.
pub struct Studio {
    pipeline: RenderingPipeline,
    serial: u64,
    size: Size,
    /// The last picture that was asked for.
    shown: Vec<u8>,
}

impl Studio {
    pub fn new(scheme: ColorScheme, content: impl View + Clone + 'static) -> Self {
        let window = Window::new("Picture", content)
            .decorated(false)
            .color_scheme(scheme)
            .size(Size::new(WIDTH, HEIGHT));
        Self::of(window)
    }

    pub fn of(window: Window<impl View + Clone + 'static>) -> Self {
        let size = window.get_window_size();
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_scale_milli(scale() * 1000);
        pipeline.set_root(window.create_element());
        pipeline.layout_initial();
        let mut studio = Self {
            pipeline,
            serial: 0,
            size,
            shown: Vec::new(),
        };
        studio.wait(2000);
        studio
    }

    pub fn wait(&mut self, milliseconds: u64) {
        for _ in 0..milliseconds.div_ceil(16) {
            self.pipeline.advance_animations(Duration::from_millis(16));
        }
        let _ = self.pipeline.render_for_present().unwrap();
    }

    pub fn advance(&mut self, elapsed: Duration) {
        self.pipeline.advance_animations(elapsed);
    }

    /// An event, which the next frame answers to.
    pub fn send_mouse(&mut self, event: MouseEvent) {
        self.pipeline.handle_event(&Event::Mouse(event));
    }

    pub fn mouse(&mut self, event: MouseEvent) {
        self.send_mouse(event);
        let _ = self.pipeline.render_for_present().unwrap();
    }

    pub fn press(&mut self, x: f32, y: f32) {
        self.mouse(MouseEvent::Moved { x, y });
        self.mouse(MouseEvent::ButtonPressed {
            button: MouseButton::Left,
            x,
            y,
            click_count: 1,
        });
    }

    pub fn release(&mut self, x: f32, y: f32) {
        self.mouse(MouseEvent::ButtonReleased {
            button: MouseButton::Left,
            x,
            y,
            click_count: 1,
        });
    }

    pub fn click(&mut self, x: f32, y: f32) {
        self.press(x, y);
        self.wait(48);
        self.release(x, y);
        self.wait(600);
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        self.mouse(MouseEvent::Moved { x, y });
    }

    /// One of several fingers, beside the mouse.
    pub fn send_touch(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) {
        self.serial += 1;
        let time = self.serial * 16_000_000;
        let change = TouchChange::new(1, self.serial, time, id, phase, x, y, None, None);
        let frame = TouchFrame::new(1, self.serial, time, vec![change]);
        self.pipeline.handle_event(&Event::TouchFrame(frame));
    }

    pub fn touch(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) {
        self.send_touch(id, phase, x, y);
        let _ = self.pipeline.render_for_present().unwrap();
    }

    /// The size of the picture and the red, green, blue and opacity of each pixel.
    fn pixels(&mut self) -> (u32, u32, &[u8]) {
        if self.shown.is_empty() {
            self.pipeline.request_redraw();
        }
        // Without a new frame, the last one is still shown.
        if let PresentedFrame::Cpu { buffer, .. } = self.pipeline.render_for_present().unwrap() {
            let bytes = |pixel: &u32| {
                let [opacity, red, green, blue] = pixel.to_be_bytes();
                [red, green, blue, opacity]
            };
            self.shown.clear();
            self.shown.extend(buffer.as_slice().iter().flat_map(bytes));
        }
        let [width, height] = [self.size.width, self.size.height].map(|side| side as u32 * scale());
        (width, height, &self.shown)
    }

    fn save(&mut self, path: &Path) {
        let (width, height, pixels) = self.pixels();
        let mut rows = Vec::with_capacity(pixels.len() + height as usize);
        for row in pixels.chunks(width as usize * 4) {
            rows.push(0);
            rows.extend(row);
        }
        std::fs::write(path, png(width, height, &rows)).unwrap();
        println!("{} {width}x{height}", path.display());
    }
}

/// The film as MP4 with all frames, and as animated WebP with every other one and
/// 1280 pixels wide. Both are written by the program ffmpeg. For a trial,
/// `SCARLET_STEP=4` draws only every fourth frame.
fn save_film(folder: &Path, look: &str, scheme: ColorScheme) {
    let size = format!("{}x{}", WIDTH as u32 * scale(), HEIGHT as u32 * scale());
    let step = number("SCARLET_STEP", 1);
    let rate = (FRAMES / step).to_string();
    let film = folder.join(format!("readme-film-{look}.mp4"));
    let small = folder.join(format!("readme-film-{look}.webp"));
    let words = |line: &'static str| line.split_whitespace();
    let encoder = Command::new("ffmpeg")
        .args(words("-loglevel error -y -f rawvideo -pix_fmt rgba"))
        .args(["-s", &size, "-r", &rate, "-i", "-"])
        .args(words("-vf scale=out_color_matrix=bt709:out_range=tv"))
        .args(words("-c:v libx264 -pix_fmt yuv420p -crf 16"))
        .args(words("-colorspace bt709 -color_primaries bt709"))
        .args(words("-color_trc bt709 -movflags +faststart"))
        .arg(&film)
        .args(words("-vf fps=30,scale=1280:-1:flags=lanczos"))
        .args(words("-c:v libwebp_anim -quality 92"))
        .args(words("-compression_level 6 -loop 0"))
        .arg(&small)
        .stdin(Stdio::piped())
        .spawn();
    let mut encoder = match encoder {
        Ok(encoder) => encoder,
        Err(error) => return eprintln!("No film, as ffmpeg does not run: {error}"),
    };
    let mut input = encoder.stdin.take().unwrap();
    glass::film(scheme, |frame, studio| {
        if frame % step == 0 {
            input.write_all(studio.pixels().2).expect("ffmpeg reads");
        }
    });
    drop(input);
    if encoder.wait().is_ok_and(|status| status.success()) {
        println!("{}\n{}", film.display(), small.display());
    }
}

/// A PNG file without compression. `rows` have a filter byte in front of each.
fn png(width: u32, height: u32, rows: &[u8]) -> Vec<u8> {
    let table: Vec<u32> = (0..256u32)
        .map(|n| {
            (0..8).fold(n, |c, _| {
                if c & 1 == 1 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                }
            })
        })
        .collect();
    let crc = |data: &[u8]| {
        !data.iter().fold(!0u32, |c, byte| {
            table[((c ^ u32::from(*byte)) & 255) as usize] ^ (c >> 8)
        })
    };
    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |name: &[u8; 4], data: &[u8]| {
        let body = [&name[..], data].concat();
        file.extend((data.len() as u32).to_be_bytes());
        file.extend(&body);
        file.extend(crc(&body).to_be_bytes());
    };
    let size = [width.to_be_bytes(), height.to_be_bytes()].concat();
    chunk(b"IHDR", &[&size[..], &[8, 6, 0, 0, 0]].concat());
    let mut stream = vec![0x78, 0x01];
    let blocks = rows.chunks(65535);
    let last = blocks.len() - 1;
    for (index, block) in blocks.enumerate() {
        let length = block.len() as u16;
        stream.push(u8::from(index == last));
        stream.extend(length.to_le_bytes());
        stream.extend((!length).to_le_bytes());
        stream.extend(block);
    }
    let (a, b) = rows.iter().fold((1u32, 0u32), |(a, b), byte| {
        let a = (a + u32::from(*byte)) % 65521;
        (a, (b + a) % 65521)
    });
    stream.extend(((b << 16) | a).to_be_bytes());
    chunk(b"IDAT", &stream);
    chunk(b"IEND", &[]);
    file
}

/// A font from a folder. Without it the pictures are drawn as well, but not in the
/// letters that they were laid out for.
fn font(folder: &str, name: &str) -> Option<&'static [u8]> {
    let path = format!("{folder}/{name}");
    match std::fs::read(&path) {
        Ok(bytes) => Some(Box::leak(bytes.into_boxed_slice())),
        Err(error) => {
            eprintln!("Drawn with another font, as there is no {path}: {error}");
            None
        }
    }
}

fn set_fonts() {
    let folder = |name, usual: &str| std::env::var(name).unwrap_or_else(|_| usual.into());
    let inter = folder("SCARLET_INTER", "/usr/share/fonts/opentype/inter");
    let mono = folder("SCARLET_MONO", "/usr/share/fonts/truetype/jetbrains-mono");
    if let Some(regular) = font(&inter, "Inter-Regular.otf") {
        set_default_font(regular).expect("a font");
    }
    let weight = |weight| FontVariant::new().weight(weight);
    for (variant, folder, name) in [
        (weight(FontWeight::Medium), &inter, "Inter-Medium.otf"),
        (weight(FontWeight::Semibold), &inter, "Inter-SemiBold.otf"),
        (weight(FontWeight::Bold), &inter, "InterDisplay-Bold.otf"),
        (
            weight(FontWeight::Heavy),
            &inter,
            "InterDisplay-ExtraBold.otf",
        ),
        (FontVariant::new().italic(), &inter, "Inter-Italic.otf"),
        (
            weight(FontWeight::Regular).monospaced(),
            &mono,
            "JetBrainsMono-Regular.ttf",
        ),
        (
            weight(FontWeight::Bold).monospaced(),
            &mono,
            "JetBrainsMono-Bold.ttf",
        ),
    ] {
        if let Some(font) = font(folder, name) {
            set_default_font_variant(variant, FontStack::new(font).expect("a font"));
        }
    }
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let folder = arguments.next().expect("a folder for the pictures");
    let only: Vec<String> = arguments.collect();
    std::fs::create_dir_all(&folder).unwrap();
    set_fonts();
    for (scheme, look) in [(ColorScheme::Light, "light"), (ColorScheme::Dark, "dark")] {
        type Picture = fn(ColorScheme) -> Studio;
        let pictures: [(&str, Picture); 3] = [
            ("a", glass::picture),
            ("c", wall::picture),
            ("tea", tea::picture),
        ];
        let wanted = |name: &str| only.is_empty() || only.iter().any(|only| only == name);
        for (name, picture) in pictures {
            if wanted(name) {
                let path = Path::new(&folder).join(format!("readme-{name}-{look}.png"));
                picture(scheme).save(&path);
            }
        }
        if wanted("film") || only.contains(&format!("film-{look}")) {
            save_film(Path::new(&folder), look, scheme);
        }
    }
}
