//! Destroys a window from outside, as `xkill` or a failing window manager does.
//!
//! Any client of an X server can do that. Without one there is nothing to test.
#[cfg(all(target_os = "linux", feature = "sgfx"))]
mod x11 {
    use raw_window_handle::RawWindowHandle;
    use scarlet_ui_core::platform::PlatformWindow;
    use scarlet_ui_core::prelude::*;
    use scarlet_ui_core::state::Listenable;
    use scarlet_ui_core::{ApplicationRunner, WindowContext};
    use scarlet_ui_platform_winit::WinitBackend;
    use std::time::Duration;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt;

    #[derive(Clone)]
    struct Victim {
        frame: State<u32>,
        shut_down: bool,
    }

    impl ApplicationState for Victim {
        fn states(&self) -> Vec<&dyn Listenable> {
            vec![&self.frame]
        }
    }

    impl Application for Victim {
        fn scenes(&self) -> impl Scene {
            let content = Text::new(format!("Frame {}", self.frame.get()));
            let window = Window::new("Victim", content).size(Size::new(300.0, 200.0));
            WindowGroup::new("main", window)
        }

        fn on_window_created(&mut self, _: &WindowContext, window: &mut dyn PlatformWindow) {
            let id = match window.raw_window_handle() {
                Some(RawWindowHandle::Xlib(handle)) => handle.window as u32,
                Some(RawWindowHandle::Xcb(handle)) => handle.window.get(),
                other => panic!("not a window of X11: {other:?}"),
            };
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(1));
                let (connection, _) = x11rb::connect(None).expect("the X server");
                connection.destroy_window(id).expect("the request");
                connection.flush().expect("the X server");
                std::thread::sleep(Duration::from_secs(20));
                eprintln!("the application did not notice that its window is gone");
                std::process::exit(1);
            });
        }

        fn on_frame_presented(&mut self, _: &WindowContext) {
            // Something to draw at any time, also when the window goes.
            self.frame.update(|frame| *frame += 1);
        }

        fn on_shutdown(&mut self) {
            self.shut_down = true;
        }
    }

    pub fn run() {
        // Respect the filter of `cargo test`, as a harness would.
        let mut filters = std::env::args()
            .skip(1)
            .filter(|word| !word.starts_with('-'));
        if filters
            .next()
            .is_some_and(|word| !"destroyed_window".contains(&word))
        {
            println!("skipped");
            return;
        }
        if std::env::var_os("DISPLAY").is_none() {
            println!("skipped without an X server");
            return;
        }
        let mut app = Victim {
            frame: State::new(0),
            shut_down: false,
        };
        ApplicationRunner::new(Box::new(WinitBackend::new()))
            .run(&mut app)
            .expect("the application ends as after any other closed window");
        assert!(app.shut_down);
        println!("ended after {} frames", app.frame.get());
    }
}

fn main() {
    #[cfg(all(target_os = "linux", feature = "sgfx"))]
    x11::run();
}
