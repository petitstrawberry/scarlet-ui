//! Application command queue for scene-level window actions.

use alloc::vec::Vec;

use crate::os::Mutex;
use crate::scene::SceneWindowKey;

/// Scene-level command emitted by user callbacks and consumed by the runner.
pub enum ApplicationCommand {
    /// Open a declared scene window only if no instance of its key is open.
    OpenWindow(SceneWindowKey),
    /// Open an additional runtime instance for a declared scene window.
    OpenNewWindow(SceneWindowKey),
    /// Dismiss all runtime instances of a declared scene window.
    DismissWindow(SceneWindowKey),
}

#[cfg(not(test))]
fn commands() -> &'static Mutex<Vec<ApplicationCommand>> {
    static COMMANDS: Mutex<Vec<ApplicationCommand>> = Mutex::new(Vec::new());
    &COMMANDS
}

/// Unit tests run in parallel, so each test thread observes only itself.
#[cfg(test)]
fn commands() -> &'static Mutex<Vec<ApplicationCommand>> {
    std::thread_local! {
        static COMMANDS: &'static Mutex<Vec<ApplicationCommand>> =
            std::boxed::Box::leak(std::boxed::Box::new(Mutex::new(Vec::new())));
    }
    COMMANDS.with(|commands| *commands)
}

fn queue(command: ApplicationCommand) {
    commands().lock().push(command);
    crate::activity::wake_application();
}

/// Request that a declared scene window be opened.
///
/// When the runner handles this command, an already-open instance makes it a
/// no-op; it does not focus that instance. An undeclared key is also a no-op.
///
/// # Arguments
///
/// * `key` - Stable scene window key declared by `Application::scenes()`.
///
/// # Returns
///
/// Nothing. This queues a request, not an acknowledgment of window creation.
pub fn open_window(key: impl Into<SceneWindowKey>) {
    queue(ApplicationCommand::OpenWindow(key.into()));
}

/// Request that a new runtime instance of a declared scene window be opened.
///
/// Unlike [`open_window`], this does not reuse an already-open instance with
/// the same scene key. It is intended for document windows, dialogs, and
/// other application windows that may be opened more than once.
///
/// # Arguments
///
/// * `key` - Stable scene window key declared by `Application::scenes()`.
///
/// # Returns
///
/// Nothing. The runner creates a fresh runtime identity when it handles the
/// request; an undeclared key is a no-op.
pub fn open_new_window(key: impl Into<SceneWindowKey>) {
    queue(ApplicationCommand::OpenNewWindow(key.into()));
}

/// Request that a declared scene window be dismissed.
///
/// The runner closes every instance with this key, bypassing
/// `Application::on_window_close_requested`. A missing key is a no-op.
///
/// # Arguments
///
/// * `key` - Stable scene window key declared by `Application::scenes()`.
///
/// # Returns
///
/// Nothing. This queues a request, not an acknowledgment from the window system.
pub fn dismiss_window(key: impl Into<SceneWindowKey>) {
    queue(ApplicationCommand::DismissWindow(key.into()));
}

fn attention() -> &'static Mutex<Vec<SceneWindowKey>> {
    #[cfg(not(test))]
    {
        static ATTENTION: Mutex<Vec<SceneWindowKey>> = Mutex::new(Vec::new());
        &ATTENTION
    }
    #[cfg(test)]
    {
        std::thread_local! {
            static ATTENTION: &'static Mutex<Vec<SceneWindowKey>> =
                std::boxed::Box::leak(std::boxed::Box::new(Mutex::new(Vec::new())));
        }
        ATTENTION.with(|attention| *attention)
    }
}

/// Ask the user to look at a window, without bringing it to the front.
///
/// How this looks is up to the system: the icon of the application bounces or
/// the entry of the window in the task bar blinks, until the window is used. In
/// a browser the title of the page is marked while the page is in the
/// background. A window that has the focus already does not need it.
///
/// Every open window with this key is meant. A missing key is a no-op, and so
/// is the whole request where windows cannot do this, such as on Scarlet.
/// [`PlatformWindow::request_attention`](crate::PlatformWindow::request_attention)
/// tells whether they can.
///
/// # Arguments
///
/// * `key` - Stable scene window key declared by `Application::scenes()`.
pub fn request_attention(key: impl Into<SceneWindowKey>) {
    attention().lock().push(key.into());
    crate::activity::wake_application();
}

pub(crate) fn take_attention_requests() -> Vec<SceneWindowKey> {
    core::mem::take(&mut *attention().lock())
}

/// Open a web or mail address in the user's default application.
///
/// Only `https:`, `http:` and `mailto:` addresses are opened, so that text from
/// elsewhere cannot start programs or show local files. No command line takes
/// part in this, so nothing in the address has a special meaning.
///
/// A browser opens a new tab, and only soon after something the user did. It
/// may block all but the first of several addresses opened at once.
///
/// # Returns
///
/// Whether the system was asked to open it. This does not wait for the
/// application. Always `false` on platforms without such a service, among them
/// Scarlet.
pub fn open_url(address: &str) -> bool {
    can_open(address) && open(address)
}

fn can_open(address: &str) -> bool {
    let scheme = address.split_once(':').map_or("", |(scheme, _)| scheme);
    ["https", "http", "mailto"]
        .iter()
        .any(|known| scheme.eq_ignore_ascii_case(known))
        && !address.chars().any(|c| c.is_control() || c.is_whitespace())
}

#[cfg(all(
    not(test),
    feature = "std",
    any(target_os = "macos", windows, all(unix, not(target_os = "scarlet")))
))]
fn open(address: &str) -> bool {
    use std::process::{Command, Stdio};
    let mut command = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        let mut command = Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else {
        Command::new("xdg-open")
    };
    let child = command
        .arg(address)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match child {
        Ok(mut child) => {
            // Collect its exit status, so that no zombie is left behind.
            std::thread::spawn(move || child.wait());
            true
        }
        Err(_) => false,
    }
}

#[cfg(all(not(test), feature = "std", target_arch = "wasm32"))]
fn open(address: &str) -> bool {
    #[wasm_bindgen::prelude::wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = window, js_name = open)]
        fn open_window(address: &str, target: &str, features: &str);
    }
    if address
        .get(..7)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("mailto:"))
    {
        // The mail program opens and the page stays. A new tab would be left
        // behind empty.
        open_window(address, "_self", "");
    } else {
        open_window(address, "_blank", "noopener,noreferrer");
    }
    true
}

#[cfg(any(
    test,
    not(feature = "std"),
    not(any(
        target_arch = "wasm32",
        target_os = "macos",
        windows,
        all(unix, not(target_os = "scarlet"))
    ))
))]
fn open(_address: &str) -> bool {
    false
}

#[cfg(test)]
mod open_url_tests {
    #[test]
    fn only_web_and_mail_addresses_are_opened() {
        for address in [
            "https://example.com/a?b=c#d",
            "HTTP://example.com",
            "mailto:a@example.com",
        ] {
            assert!(super::can_open(address), "{address}");
        }
        for address in [
            "",
            "example.com",
            "/etc/passwd",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "-https://example.com",
            "https://example.com/ --flag",
            "https://example.com/\n",
        ] {
            assert!(!super::can_open(address), "{address}");
        }
    }
}

pub(crate) fn take_application_commands() -> Vec<ApplicationCommand> {
    core::mem::take(&mut *commands().lock())
}
