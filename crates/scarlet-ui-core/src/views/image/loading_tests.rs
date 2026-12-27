use super::*;
use crate::pipeline::RenderingPipeline;
use crate::renderer::PresentedFrame;
use crate::views::{Either, Rectangle, Window};
use crate::{VStack, ViewExt};
use core::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const PNG: &[u8] = include_bytes!("testdata/rgb8.png");
const SIDE: u32 = 60;
const GRAY: u32 = 0xffe2_e5eb;

/// The tests share the workers, and one of them keeps all of them busy.
fn alone() -> MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Run what other threads hand over until `done`.
#[track_caller]
fn wait(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "waited too long");
        std::thread::sleep(Duration::from_millis(1));
        crate::schedule::run_due();
    }
}

fn is_loading(image: &Image) -> bool {
    matches!(image.phase(), ImagePhase::Loading)
}

fn error(image: &Image) -> String {
    match image.phase() {
        ImagePhase::Failed(error) => error.to_string(),
        _ => panic!("no error"),
    }
}

/// An image whose bytes come when they are sent.
fn gated(key: &str) -> (Image, Sender<&'static [u8]>) {
    let (send, receive) = channel();
    (Image::load_with(key, move || receive.recv()), send)
}

struct Host(RenderingPipeline);

impl Host {
    fn new(content: impl View + Clone) -> Self {
        let mut pipeline = RenderingPipeline::new();
        pipeline.set_root(
            Window::new("Test", content)
                .decorated(false)
                .size(Size::new(SIDE as f32, SIDE as f32))
                .create_element(),
        );
        pipeline.layout_initial();
        Self(pipeline)
    }

    /// Present what has changed, if anything, and return the pixel.
    fn pixel(&mut self, x: u32, y: u32) -> Option<u32> {
        match self.0.render_for_present().unwrap() {
            PresentedFrame::Cpu { buffer, .. } => buffer.get_pixel(x, y),
            _ => None,
        }
    }
}

#[test]
fn a_view_shows_the_picture_when_it_is_read() {
    let _alone = alone();
    let (image, send) = gated("view");
    let mut host = Host::new(image.clone().fit_mode(ImageFit::Fill).frame(60.0, 60.0));
    assert_eq!(host.pixel(30, 30), Some(GRAY));
    send.send(PNG).unwrap();
    wait(|| !is_loading(&image));
    let bitmap = BitmapImage::from_bytes(PNG).unwrap();
    let shown = host.pixel(30, 30).expect("the view asks for a new frame");
    assert_eq!(shown, bitmap.pixels()[3 * 9 + 4]);
}

#[test]
fn a_picture_without_a_frame_takes_its_size() {
    let _alone = alone();
    let (image, send) = gated("size");
    let below = Rectangle::new().fill(Color::rgb(255u8, 0u8, 0u8));
    let mut host = Host::new(
        VStack::new((image.clone(), below.frame(20.0, 10.0)))
            .spacing(0.0)
            .alignment(crate::Alignment::Leading),
    );
    let red = 0xffff_0000;
    assert_eq!(host.pixel(2, 3), Some(red));
    send.send(PNG).unwrap();
    wait(|| !is_loading(&image));
    assert_ne!(host.pixel(10, 3), Some(red));
    host.0.request_redraw();
    assert_eq!(host.pixel(10, 12), Some(red));
}

#[test]
fn building_a_view_again_does_not_read_again() {
    let _alone = alone();
    let reads = Arc::new(AtomicUsize::new(0));
    let ui = std::thread::current().id();
    let load = || {
        let reads = Arc::clone(&reads);
        Image::load_with("again", move || {
            assert_ne!(std::thread::current().id(), ui);
            reads.fetch_add(1, Ordering::SeqCst);
            Ok::<_, ImageError>(PNG)
        })
    };
    let mut image = load();
    for _ in 0..3 {
        image = load();
    }
    wait(|| !is_loading(&image));
    let tinted = load().tint(Color::rgb(1u8, 2u8, 3u8));
    let ImagePhase::Ready(ready) = tinted.phase() else {
        panic!("shared with the image that is there");
    };
    assert_eq!(ready.tint, tinted.tint);
    assert!(ready.current_source().same_source(&image.current_source()));
    assert_eq!(reads.load(Ordering::SeqCst), 1);

    // Nothing is kept for images that are gone.
    drop((image, tinted, ready));
    assert!(!LOADS.lock().contains_key(&Key::Custom("again".into())));
    let image = load();
    assert!(is_loading(&image));
    wait(|| !is_loading(&image));
    assert_eq!(reads.load(Ordering::SeqCst), 2);
}

#[test]
fn phases_choose_what_is_shown() {
    let _alone = alone();
    let color = |name| match name {
        "loading" => Color::rgb(0u8, 0u8, 255u8),
        _ => Color::rgb(255u8, 0u8, 0u8),
    };
    for (bytes, expected) in [(PNG, None), (b"no picture".as_slice(), Some(0xffff_0000))] {
        let (image, send) = gated("phases");
        let view = image.clone().fit_mode(ImageFit::Fill).phases(move |phase| {
            match phase {
                ImagePhase::Ready(image) => Either::A(image),
                ImagePhase::Loading => Either::B(Rectangle::new().fill(color("loading"))),
                ImagePhase::Failed(_) => Either::B(Rectangle::new().fill(color("failed"))),
            }
            .frame(60.0, 60.0)
        });
        let mut host = Host::new(view);
        assert_eq!(host.pixel(30, 30), Some(0xff00_00ff));
        send.send(bytes).unwrap();
        wait(|| !is_loading(&image));
        let picture = BitmapImage::from_bytes(PNG).unwrap().pixels()[3 * 9 + 4];
        assert_eq!(host.pixel(30, 30), Some(expected.unwrap_or(picture)));
    }
}

#[test]
fn failures_are_reported_and_leave_the_workers_alive() {
    let _alone = alone();
    let missing = Image::load("/no/such/picture.png");
    let refused = Image::load_with("refused", || Err::<Vec<u8>, _>("refused"));
    let panics: Vec<_> = (0..2 * WORKERS)
        .map(|index| {
            Image::load_with(
                alloc::format!("panic {index}"),
                || -> Result<Vec<u8>, String> { panic!("expected in this test") },
            )
        })
        .collect();
    let fine = Image::load_with("fine", || Ok::<_, ImageError>(PNG));
    wait(|| !is_loading(&missing) && !is_loading(&refused) && !is_loading(&fine));
    wait(|| !panics.iter().any(is_loading));
    assert_eq!(error(&missing), "the file cannot be read");
    assert_eq!(error(&refused), "refused");
    assert_eq!(error(&panics[0]), "reading the picture panicked");
    assert!(matches!(fine.phase(), ImagePhase::Ready(_)));
    wait(|| QUEUE.lock().workers == 0);
}

#[test]
fn what_nobody_waits_for_is_not_read() {
    let _alone = alone();
    wait(|| QUEUE.lock().workers == 0);
    let (busy, gates): (Vec<_>, Vec<_>) = (0..WORKERS)
        .map(|index| gated(&alloc::format!("busy {index}")))
        .unzip();
    let reads = Arc::new(AtomicUsize::new(0));
    let load = |key: &str| {
        let reads = Arc::clone(&reads);
        Image::load_with(key, move || {
            reads.fetch_add(1, Ordering::SeqCst);
            Ok::<_, ImageError>(PNG)
        })
    };
    drop(load("scrolled by"));
    let shown = load("shown");
    assert_eq!(QUEUE.lock().workers, WORKERS);
    for gate in gates {
        gate.send(PNG).unwrap();
    }
    wait(|| !is_loading(&shown) && !busy.iter().any(is_loading));
    assert_eq!(reads.load(Ordering::SeqCst), 1);
}

#[test]
fn large_pictures_are_halved_before_they_are_shown() {
    let bitmap = |side: u32| BitmapImage::from_bgra(vec![0; (side * 2) as usize], side, 2);
    for (side, halves) in [(512, 0), (513, 1), (4000, 3)] {
        let bitmap = bitmap(side);
        bitmap.prepare(PREPARED_SIDE);
        assert_eq!(bitmap.derived.lock().halves.len(), halves, "{side}");
    }
}
