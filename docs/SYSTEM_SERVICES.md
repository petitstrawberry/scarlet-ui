# Services of the system

What an application asks of the desktop or the browser around it. Files that are
dropped onto a window are described under [Drag and drop](DRAG_AND_DROP.md), and
choosing files under [Asynchronous file dialogs](FILE_DIALOGS.md).

| | Windows | macOS | Linux | Browser | Scarlet |
| --- | --- | --- | --- | --- | --- |
| `remember_frame` | yes | yes | yes, on Wayland without the position | no effect | no effect |
| `Notification` | yes | yes, in the name of Script Editor | yes, with a notification service | yes, with permission | unsupported |
| `request_attention` | yes | yes | yes, if the window manager shows it | marks the title | no effect |
| `open_url` | yes | yes | yes, with `xdg-open` | yes | unsupported |

## Remembering a window

```rust
Window::new("Notes", content)
    .app_id("org.example.notes")
    .remember_frame("main")
    .size(Size::new(800.0, 600.0))
```

The window opens the next time with the size and at the place it was left, and
maximized if it was. `size` and `placement` are for the first time. Give each
window its own key, and the application an `app_id` of its own, because both name
the file:

| | Folder |
| --- | --- |
| Linux | `$XDG_STATE_HOME`, or `~/.local/state` |
| macOS | `~/Library/Application Support` |
| Windows | `%LOCALAPPDATA%` |

Below it is `<app_id>/windows/window-<key>`. Deleting it is safe.

- The file is written when the window has been resting for a second, and when it
  closes. It is replaced at once, so it is never found half written.
- A window whose title bar would not be on any monitor is placed by the system
  instead. It is never larger than its monitor, and keeps to `size_limits`. A
  window that cannot be resized only gets its place back.
- While a window is maximized, the frame it returns to is kept. Minimized and
  fullscreen windows leave the file as it is.
- If two windows with the same key are open, the second one only takes the size.
- In a browser and on Scarlet the application does not place its windows, so
  there is nothing to remember.

A custom `PlatformBackend` gets the key through `create_remembered_window`.

## Notifications

```rust
Button::new("Export").on_click(move || {
    Notification::new("Export finished")
        .body("holiday.mp4 is ready")
        .show()
        .on_complete(|shown| {
            if let Err(reason) = shown {
                println!("not shown: {reason}");
            }
        });
})
```

Both texts are shown as they are: they are never read as formatting or as part
of a command. `on_complete` runs later on the UI thread, and may be left out.

- `Ok` means that the system took the notification. It does not tell whether the
  user saw it, for example while notifications are silenced.
- `NotificationError::Denied`: the user does not allow them.
- `NotificationError::Unsupported`: there is no way to show them. Show the
  message in the window instead.

A **browser** asks the user for permission the first time, and only soon after a
click or a key. So show the first one from a button and not when the page opens.
Browsers on phones have none for pages like this.

**Linux** uses `org.freedesktop.Notifications` on the session bus. Without a
session bus or a service that shows them, the result is `Unsupported`.

**Windows** shows them through the notification area of the task bar, where the
icon of a program is seen for ten seconds. Longer texts are cut off after 63
characters of the title and 255 of the body.

**macOS** only shows notifications of signed application bundles through its own
interface. So that they also work without one, `osascript` shows them. They
appear in the name of Script Editor, the user allows or silences them there, and
clicking one opens it. The result cannot tell if they are silenced.

Nothing is reported when a notification is clicked.

The feature `notifications` of `scarlet-ui-platform-winit` holds this. The
`platform-winit` feature of `scarlet-ui` turns it on.

## Asking for attention

`request_attention("main")` asks the user to look at the window with this key
without bringing it to the front: its icon bounces or its entry in the task bar
blinks, until the window is used. In a browser the title of the page starts with
a dot until the page is looked at. Do this for something the user waits for, not
for news.

`PlatformWindow::request_attention` does the same in `Application` hooks and
returns whether the system was asked.

## Opening addresses

`open_url` opens `https:`, `http:` and `mailto:` addresses in the application the
user has for them, and nothing else. It never uses a command line that would
read parts of the address as commands, so an address from elsewhere is safe to
pass on.

In a browser it opens a new tab, or the mail program. Browsers only allow that
soon after a click or a key, and most allow one tab for each. If there are
several addresses, let the user open them one by one.
