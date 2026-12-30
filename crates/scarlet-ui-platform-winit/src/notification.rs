//! Notifications of the system. Each one is sent from a thread of its own,
//! because the answer can take a while.
use scarlet_ui_core::notification::{
    Notification, NotificationError, NotificationHandle, NotificationResult,
};

/// `app_id` is the identifier that the application gave its windows.
pub(crate) fn show(app_id: String, notification: Notification, receipt: NotificationHandle) {
    let thread = std::thread::Builder::new().name("notification".into());
    let failed = receipt.clone();
    let started =
        thread.spawn(move || system::show(&app_id, &notification, |r| receipt.complete(r)));
    if let Err(error) = started {
        failed.complete(Err(NotificationError::Platform(error.to_string())));
    }
}

/// The desktop's own service, on the session bus.
#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd"
))]
mod system {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::Duration;
    use zbus::blocking::{Connection, connection::Builder};
    use zbus::zvariant::Value;

    const SERVICE: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";
    /// The service may have to be started first.
    const PATIENCE: Duration = Duration::from_secs(10);

    /// Stays open: some desktops remove the notifications of an application
    /// that leaves the bus.
    static BUS: Mutex<Option<Connection>> = Mutex::new(None);

    pub(super) fn show(
        app_id: &str,
        notification: &Notification,
        report: impl FnOnce(NotificationResult),
    ) {
        report(send_on_session_bus(app_id, notification));
    }

    fn send_on_session_bus(app_id: &str, notification: &Notification) -> NotificationResult {
        let mut bus = BUS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let connection = match &*bus {
            Some(connection) => connection.clone(),
            None => {
                let connection = Builder::session()
                    .and_then(|builder| builder.method_timeout(PATIENCE).build())
                    .map_err(|error| {
                        NotificationError::Unsupported(format!("no session bus: {error}"))
                    })?;
                bus.insert(connection).clone()
            }
        };
        let result = send(&connection, app_id, notification);
        if matches!(result, Err(NotificationError::Platform(_))) {
            // It may be the connection that is broken.
            *bus = None;
        }
        result
    }

    pub(super) fn send(
        connection: &Connection,
        app_id: &str,
        notification: &Notification,
    ) -> NotificationResult {
        let capabilities = connection
            .call_method(Some(SERVICE), PATH, Some(SERVICE), "GetCapabilities", &())
            .map_err(failure)?;
        let has_markup = capabilities
            .body()
            .deserialize::<Vec<String>>()
            .is_ok_and(|known| known.iter().any(|name| name == "body-markup"));
        let body = if has_markup {
            escape(&notification.body)
        } else {
            notification.body.clone()
        };
        let program = std::env::current_exe().ok();
        let program = program
            .as_deref()
            .and_then(|path| path.file_stem())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut hints = HashMap::new();
        if !app_id.is_empty() {
            hints.insert("desktop-entry", Value::from(app_id));
        }
        let replaces = 0_u32;
        let actions: &[&str] = &[];
        // The service decides how long it stays.
        let timeout = -1_i32;
        let arguments = (
            program.as_str(),
            replaces,
            "",
            notification.title.as_str(),
            body.as_str(),
            actions,
            &hints,
            timeout,
        );
        connection
            .call_method(Some(SERVICE), PATH, Some(SERVICE), "Notify", &arguments)
            .map_err(failure)?;
        Ok(())
    }

    fn failure(error: zbus::Error) -> NotificationError {
        const NOBODY: [&str; 2] = [
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "org.freedesktop.DBus.Error.NameHasNoOwner",
        ];
        match &error {
            zbus::Error::MethodError(name, _, _) if NOBODY.contains(&name.as_str()) => {
                NotificationError::Unsupported("no notification service is running".into())
            }
            _ => NotificationError::Platform(error.to_string()),
        }
    }

    /// Such a service would take these for formatting and links.
    fn escape(text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::io::BufRead;
        use std::process::{Child, Command, Stdio};
        use std::sync::mpsc;
        use zbus::zvariant::OwnedValue;

        /// A session bus of the test's own.
        struct Bus(Child, String);

        impl Bus {
            fn start() -> Option<Self> {
                let mut child = Command::new("dbus-daemon")
                    .args(["--session", "--nofork", "--print-address"])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()?;
                let mut address = String::new();
                std::io::BufReader::new(child.stdout.take()?)
                    .read_line(&mut address)
                    .ok()?;
                Some(Self(child, address.trim().into()))
            }

            fn connect(&self) -> Builder<'_> {
                Builder::address(self.1.as_str()).unwrap()
            }
        }

        impl Drop for Bus {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        struct Desktop {
            capabilities: Vec<String>,
            shown: mpsc::SyncSender<(String, String, String)>,
        }

        #[zbus::interface(name = "org.freedesktop.Notifications")]
        impl Desktop {
            fn get_capabilities(&self) -> Vec<String> {
                self.capabilities.clone()
            }

            #[allow(clippy::too_many_arguments)]
            fn notify(
                &self,
                _app: String,
                _replaces: u32,
                _icon: String,
                summary: String,
                body: String,
                _actions: Vec<String>,
                hints: HashMap<String, OwnedValue>,
                _timeout: i32,
            ) -> u32 {
                let entry = String::try_from(hints["desktop-entry"].clone()).unwrap();
                self.shown.send((entry, summary, body)).unwrap();
                1
            }
        }

        #[test]
        fn the_desktop_gets_the_texts_as_they_are() {
            let Some(bus) = Bus::start() else {
                println!("skipped: there is no dbus-daemon");
                return;
            };
            let client = bus.connect().build().unwrap();
            let notification = Notification::new("<b>$(id)</b>").body("a <i> & `b`\n-c");
            assert!(matches!(
                send(&client, "org.example", &notification),
                Err(NotificationError::Unsupported(_))
            ));
            for (capabilities, body) in [
                (vec!["body".to_string()], "a <i> & `b`\n-c"),
                (vec!["body-markup".to_string()], "a &lt;i&gt; &amp; `b`\n-c"),
            ] {
                let (shown, seen) = mpsc::sync_channel(1);
                let desktop = Desktop {
                    capabilities,
                    shown,
                };
                let server = bus
                    .connect()
                    .serve_at(PATH, desktop)
                    .unwrap()
                    .name(SERVICE)
                    .unwrap()
                    .build()
                    .unwrap();
                assert_eq!(send(&client, "org.example", &notification), Ok(()));
                let expected = ("org.example", "<b>$(id)</b>", body);
                let (entry, summary, body) = seen.try_recv().unwrap();
                assert_eq!((&*entry, &*summary, &*body), expected);
                server.close().unwrap();
            }
        }
    }
}

/// AppKit only shows notifications of signed application bundles, and refuses
/// the programs that `cargo run` starts. The scripting tool of the system can
/// show them for everyone, though under its own name.
#[cfg(target_os = "macos")]
mod system {
    use super::*;
    use std::process::{Command, Stdio};

    pub(super) fn show(
        _: &str,
        notification: &Notification,
        report: impl FnOnce(NotificationResult),
    ) {
        // The texts are arguments and never become part of the script. The
        // word before them keeps them from being taken for options.
        let result = Command::new("/usr/bin/osascript")
            .args(["-e", "on run argv"])
            .args([
                "-e",
                "display notification (item 3 of argv) with title (item 2 of argv)",
            ])
            .args(["-e", "end run", "show"])
            .args([&notification.title, &notification.body])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        report(match result {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(NotificationError::Platform(format!("osascript: {status}"))),
            Err(error) => Err(NotificationError::Platform(error.to_string())),
        });
    }
}

/// The notification area of the task bar, which needs no installed application.
#[cfg(windows)]
mod system {
    use super::*;
    use windows_sys::Win32::UI::Shell::{
        NIF_ICON, NIF_INFO, NIF_TIP, NIIF_NONE, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
        Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE,
        IDI_APPLICATION, LoadIconW, MSG, SetTimer, WM_TIMER,
    };

    /// How long the icon stays that Windows shows the notification for.
    const ICON_FOR_MS: u32 = 10_000;

    pub(super) fn show(
        _: &str,
        notification: &Notification,
        report: impl FnOnce(NotificationResult),
    ) {
        let failed = |what: &str| {
            let error = std::io::Error::last_os_error();
            NotificationError::Platform(format!("{what}: {error}"))
        };
        let class = wide("Static");
        // SAFETY: The class name ends with a zero and outlives the call.
        let window = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        if window.is_null() {
            return report(Err(failed("CreateWindowEx")));
        }
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window,
            uID: 1,
            uFlags: NIF_ICON | NIF_INFO | NIF_TIP,
            // SAFETY: This icon belongs to the system.
            hIcon: unsafe { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) },
            dwInfoFlags: NIIF_NONE,
            ..Default::default()
        };
        copy(&mut data.szTip, &notification.title);
        if notification.body.is_empty() {
            // Without this text nothing would be shown at all.
            copy(&mut data.szInfo, &notification.title);
        } else {
            copy(&mut data.szInfoTitle, &notification.title);
            copy(&mut data.szInfo, &notification.body);
        }
        // SAFETY: `data` is complete, and `window` lives until its icon is gone.
        // This thread handles the messages of the window meanwhile.
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
                report(Err(failed("Shell_NotifyIcon")));
            } else {
                report(Ok(()));
                let mut message = MSG::default();
                if SetTimer(window, 1, ICON_FOR_MS, None) != 0 {
                    while GetMessageW(&mut message, window, 0, 0) > 0 && message.message != WM_TIMER
                    {
                        DispatchMessageW(&message);
                    }
                }
                Shell_NotifyIconW(NIM_DELETE, &data);
            }
            DestroyWindow(window);
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// As much of `text` as fits with a zero after it, in whole characters.
    fn copy(to: &mut [u16], text: &str) {
        let mut used = 0;
        for c in text.chars() {
            let next = used + c.len_utf16();
            if next >= to.len() {
                break;
            }
            c.encode_utf16(&mut to[used..next]);
            used = next;
        }
        to[used..].fill(0);
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn long_texts_end_with_a_whole_character() {
            let mut place = [7; 4];
            super::copy(&mut place, "ab\u{1f600}");
            assert_eq!(place, [97, 98, 0, 0]);
            super::copy(&mut place, "a\u{1f600}b");
            assert_eq!(place, [97, 0xd83d, 0xde00, 0]);
        }
    }
}
