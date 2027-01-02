# Platform and backend guide

Choose build features and understand the renderer and backend boundaries.
Run commands from the repository root.

## Platform Features

Applications explicitly select one platform feature per build. The feature pulls
in the matching backend crate; `scarlet-ui-core` itself never depends on
`sws-client`, `sws-protocol`, `winit`, or `softbuffer`.

| Feature | Target | Notes |
|---------|--------|-------|
| `platform-sws` | Scarlet OS / SWS | Pulls in `scarlet-ui-platform-sws`, which uses `sws-client` and `sws-protocol`. |
| `platform-winit` | native desktop | Pulls in `scarlet-ui-platform-winit`, which uses `winit` and `softbuffer`. |

The default feature set enables the portable API without selecting a platform:

```toml
default = ["std"]
```

For native desktop builds, depend on ScarletUI with `platform-winit`:

```toml
[target.'cfg(not(target_os = "scarlet"))'.dependencies]
scarlet-ui = { path = "crates/scarlet-ui", default-features = false, features = ["std", "platform-winit"] }
```

For Scarlet OS builds, use `platform-sws`:

```toml
[target.'cfg(target_os = "scarlet")'.dependencies]
scarlet-ui = { path = "crates/scarlet-ui", default-features = false, features = ["std", "platform-sws"] }
```

`platform-sws` and `platform-winit` are mutually exclusive. ScarletUI always uses
`std`; the `std` feature turns on nothing and is only kept so that it can be named.

### SGFX dependency

The SGFX renderer and platform backends use the standalone
[SGFX repository](https://github.com/petitstrawberry/sgfx). Applications that also
use SGFX directly should depend on that repository:

```toml
[dependencies]
sgfx = { git = "https://github.com/petitstrawberry/sgfx" }
```

`Cargo.lock` records the resolved commits; no `rev` pin or compatibility patch
for the old Scarlet SGFX source is needed.

When migrating an existing lockfile, also update the external Adreno backend
so it no longer imports SGFX core from Scarlet:

```bash
cargo update -p sgfx-backend-scarlet-adreno
cargo tree --locked --invert sgfx-core
```

The second command fails if the graph still contains multiple SGFX core
sources. CI repeats this check for the host and both Scarlet targets.

SGFX is the internal execution IR used by this renderer. Its Rust interfaces
are updated and rebuilt with the consuming renderer/platform adapters using a
compatible source and lockfile set; SGFX does not promise a separate 1.x Rust
API freeze. See the [SGFX execution contract](https://github.com/petitstrawberry/sgfx/blob/main/docs/1.0-contract.md).
ScarletUI's application-facing API and frame-failure contract remain separate.
The direct SGFX renderer can remain in use, while a future Vulkan renderer can
use the application's Vulkan graphics boundary instead.

## Crate Layout

```text
apps / user bins
  |
  v
scarlet-ui
  |-- re-exports scarlet-ui-core
  |-- ApplicationRunExt::run()
  |-- scarlet-ui-platform-sws    [feature: platform-sws]
  |   |-- scarlet-ui-core
  |   |-- sws-client
  |   `-- sws-protocol
  `-- scarlet-ui-platform-winit  [feature: platform-winit]
      |-- scarlet-ui-core
      |-- winit
      `-- softbuffer

scarlet-ui-core
  |-- View / Element / Scene / Pipeline
  |-- rendering and preview core
  |-- PlatformBackend trait
  |-- PlatformWindow trait
  `-- WindowCreateRequest
```

Dependency direction is intentionally one-way:

```text
scarlet-ui-platform-sws  ----.
                             v
apps --> scarlet-ui ---> scarlet-ui-core
                             ^
scarlet-ui-platform-winit ---'
```

`scarlet-ui-core` owns the UI implementation and backend traits. Platform crates
only implement those traits. The `scarlet-ui` facade preserves the app-facing
`scarlet_ui` crate name and selects the backend crate from features.

## Platform Integration

Platform code lives behind `PlatformBackend` and `PlatformWindow`. These traits
are public so backend crates can implement them, but they are runner boundaries,
not normal application APIs. They create windows, poll events, present buffers,
route text input, and handle window controls.

A `PlatformWindow` whose `waker` returns a handle lets the runner wait for
seconds at a time. Everything the platform wants noticed must then end
`wait_for_event`: events, a changed size, scale or safe area, and any deadline
of the platform's own. Unfinished work that no event announces, such as a
failed request to repeat, is reported by `has_pending_work`.

For a text field that the application focuses, the runner calls
`request_software_keyboard` right before `sync_text_input`. A platform for touch
screens opens its keyboard then. The default does nothing, and the keyboard opens
only as the platform decides by itself.

A platform with an event loop of its own takes the callback of
`ApplicationRunner::into_tick`. The callback returns how long nothing is due:
zero if the next frame is wanted, and `Duration::MAX` if only an event or the
waker can change anything. A backend that runs such a loop itself does it in
`PlatformBackend::run_event_loop`, whose callback returns the same.

The desktop backend works this way. Its loop waits for the system without a limit
when nothing is due, and exactly until the next timer otherwise. When you add
something to it that no event of a window announces, call `wake_application`, or
tell the time in `due_at` if it waits for one. `has_pending_work` keeps the loop
going round about every 16 ms, for what can only be found by asking: files that
are dragged over a window, and a screen reader that is just connecting. On macOS
open dialogs are asked in this way too, and the loop goes round once more before it
rests. An application with no window waits on the waker of this backend instead,
until a wake or a timer ends the wait. On X11 it looks a few times in the second
after a frame. A host that calls
`into_tick` with this backend has no waker, because it cannot wait for the events,
and is asked back every 16 ms.

The browser backend does the same. A page asks for animation frames only while
something changes, starts one timeout when only a timer is due, and does neither
when nothing is. Input, a changed size, scale or safe area, and everything that
calls the waker ask for the next frame. A page built with shared memory for
threads has no waker and keeps its frames, because another thread cannot ask for
one.

A host that drives a `RenderingPipeline` itself makes the request for its window
from what the root `Window` asks for, and changes what it wants different:

```rust,ignore
let info = pipeline.layout_initial();
let mut request = WindowCreateRequest::from_window(&info);
request.size_limits = WindowSizeLimits::fixed(info.size);
let window = backend.create_window(request)?;
```

The limits for the size are not part of `WindowInfo`, so without the third line
the window can be resized to any size. `WindowCreateRequest::new` makes a request
without a `Window`.

Most applications should not construct a `PlatformWindow` directly. Use
`Window`, `WindowGroup`, `open_window`, `dismiss_window`, and `app.run()`.

SWS-specific applications may use lifecycle hooks and downcast the
`dyn PlatformWindow` only when they intentionally depend on SWS-specific
capabilities.

## Settings of the User

`SystemPreferences::current()` has what the user chose for all applications. What a
platform does not tell is `None`, or an empty list of languages.

| | Color scheme | Reduced motion | Languages | First weekday, clock |
| --- | --- | --- | --- | --- |
| macOS | Live | Live | Live | Live |
| Windows | Live | When a window gets the focus | When a window gets the focus | When a window gets the focus |
| Linux | Live, from the desktop portal | Live, from the desktop portal | At the start | At the start |
| Browser | Live | Live | Live | Live, but some browsers do not tell the weekday |
| Scarlet | No | No | No | No |

- On Windows, reduced motion is "Animation effects" turned off.
- On Linux, languages come from `LANGUAGE`, `LC_ALL`, `LC_MESSAGES` and `LANG`, and the
  week and the clock from the locale in `LC_ALL`, `LC_TIME` or `LANG`, if it is
  installed and the C library is that of GNU. GNOME's own choice of the clock is
  followed live.
- The portal is asked by a thread of its own, so a slow or missing one does not hold
  up the start. The first frame can be light in this case. The thread belongs to the
  feature `portal` of `scarlet-ui-platform-winit`, which `platform-winit` turns on.

A component that reads the preferences while it describes its content is described
again when they change, and `Application::on_system_preferences_changed` is called.
Nothing is asked while an application is idle.

```rust
let preferences = SystemPreferences::current();
let texts = match preferences.language_of(&["en", "ja"]) {
    Some(1) => JAPANESE,
    _ => ENGLISH,
};
```

Only reduced motion applies by itself: see [Animations](ANIMATIONS.md#reduced-motion).
For the scheme see [Colors](COLORS.md#the-scheme-of-the-system), for calendars
[Controls](CONTROLS.md#dates).

A platform backend reports the settings with `update_system_preferences`, from any
thread and only when something can have changed:

```rust
update_system_preferences(|preferences| {
    preferences.color_scheme = Some(ColorScheme::Dark);
});
```

## Browser Samples

The experimental WebGPU backend runs the counter and the shared Widget Factory
in a browser, including the SGFX canvas and shared menus. See the
[Samples build and run guide](../samples/README.md) for a release-mode static
package, browser requirements and current limitations. The existing native
Widget Factory uses the same view definitions.
