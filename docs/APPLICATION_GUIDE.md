# Application guide

Practical application, window and input behavior. The [architecture](ARCHITECTURE.md)
and [application contract](1.0-contract.md) remain the normative references.

## Application Model


Window decoration defaults are selected by the backend: winit uses system
frames and titlebars, while SWS uses ScarletUI decorations. The selection is
resolved when a scene is built, so windows created before `app.run()` also
receive the backend policy. Explicit `WindowDecoration::CUSTOM`, `SYSTEM`,
and `NONE` choices remain authoritative.

Window children receive the content area's layout constraints. To track the
available viewport, expand the content with `.frame(f32::INFINITY, f32::INFINITY)`
and observe it with `.on_geometry_change(|geometry| geometry.size(), ...)`.
Geometry callbacks run after layout and report only changed values. Do not
subtract titlebar heights from `PlatformWindow::size()`: that is the platform
surface size, including client-rendered chrome and any shadow outsets, whereas
the child geometry already excludes those. Native decorations are outside the
winit client surface. Min/max sizes and resizability are forwarded to winit.

Platform resize notifications update layout and presentation through
`PlatformWindow::apply_resize`; winit does not echo their size back to the OS.
`PlatformWindow::resize` remains the explicit application request. SWS keeps
its existing backing-buffer negotiation through the default implementation.
The runner also reconciles the native extent with the rendered extent each
tick, covering native restoration or resize changes whose notification was
not delivered. Losing window focus cancels stale view capture without synthesizing a click.

On macOS, the application runner stays inside winit's native event loop and
finishes resize layout and presentation before the native redraw callback
returns. This preserves AppKit's live-resize tracking and avoids stretching a
stale frame after the mouse is released. Other backends retain the polling
runner. New scenes created during callbacks use the active event loop.

SWS windows support native gamepad events and optional menu navigation.
See [gamepad input](GAMEPAD_INPUT.md) for game controls, reset handling,
and per-window policy.

`Application::scenes()` is the application UI entry point. `#[derive(View)]`
collects the application's State dependencies; scene-only applications do not
need a component body method. Reusable View components select their child
builder explicitly with `#[view(body = method_name)]`, as the counter in the [root README](../README.md) does
with `content()`. Mounting a derived View without that attribute is a
configuration error, not an alternate way to enter the application's scenes.

Each scene declaration produces a top-level `Window`. At runtime, ScarletUI
creates one `WindowSlot` per opened window:

```text
Application::scenes()
  -> Scene declarations
  -> ApplicationRunner
  -> Box<dyn PlatformBackend>
  -> WindowSlot { WindowId, PipelineId, RenderingPipeline, PlatformWindow }
```

Application code should not choose or name a platform implementation. It imports
the normal ScarletUI prelude, declares views and scenes, and calls `app.run()`.

The normative runtime and reconciliation model is documented in
[ScarletUI Architecture](ARCHITECTURE.md).
The [1.0 application and extension contract](1.0-contract.md) specifies
public features, Scene/Window lifetime, launch/open/close behavior and platform
extension responsibilities using the current implementation.

Give a button or another view a [keyboard shortcut](KEYBOARD.md) with
`ViewExt::keyboard_shortcut`.

Use `ViewExt::on_event_capture` on a container to handle keys before a
focused descendant, such as a `TextField`, receives them. Its callback runs
only during capture, from the root to the target's parent. Returning `true`
stops target and bubble dispatch; returning `false` lets the control handle
the event normally. Events dispatched only to the target, such as IME commits
and focus changes, do not invoke capture handlers. `on_event` keeps its target
and bubble behavior.

Frame admission, safe discard, and application recovery follow the
[frame-failure contract](FRAME_FAILURES.md). `Application::on_render_error`
reports transient capacity pressure, rejected frames, and recovery-required GPU
failures separately; a discarded frame is never reported as presented.

## Timers and background work

An application sleeps until something happens. There is no hook that polls:
start a timer for work that depends on time, and hand results over from the
thread that produced them. All of these callbacks run on the UI thread, so they
must not block.

| Need | Use |
|---|---|
| Do something once, later | `after(delay, callback)` |
| Do something repeatedly | `every(interval, callback)` |
| Deliver a worker's result | `run_on_ui_thread(callback)` |
| Receive a dialog or clipboard result | `on_complete(callback)` on the handle |
| Draw a new frame after each frame | `Application::on_frame_presented` |

`after` and `every` return a `TimerHandle`. Dropping its last clone cancels the
timer, so keep it with the data it works on, or call `detach()` to let the timer
run as long as the application does:

```rust,ignore
every(Duration::from_secs(1), move || clock.set(now())).detach();
```

Replacing a stored handle restarts the wait. This searches once typing has
paused for 180 ms:

```rust,ignore
let model = self.clone();
self.search_timer.set(Some(after(Duration::from_millis(180), move || {
    model.search();
})));
```

A worker keeps its own thread and passes the finished value on:

```rust,ignore
std::thread::spawn(move || {
    let result = load(&path);
    run_on_ui_thread(move || model.loaded(result));
});
```

- A frame the renderer rejects is neither presented nor retried. To keep drawing
  a frame after each frame, continue from `Application::on_render_error` too.
- A timer never runs early, but runs late while the UI thread is busy. `every`
  skips the periods it missed.
- Callbacks need `Send`, because all of these functions can be called from any
  thread, including menu callbacks. Share the model through `State` or `Arc`.
- Setting a `State` from another thread also works and updates the windows.
  Prefer `run_on_ui_thread` when several values change together.

`Application::on_window_sync` runs for each window in every cycle. After
changing something it reads that is not a `State`, or when it has to repeat a
failed window request, call `wake_application()`. No other cycle may come until
the next event. In a browser this is needed after changing such data in a
JavaScript callback or a future, too.

### Replacing `on_idle`

`Application::on_idle` no longer exists. It ran every 16 ms, which kept idle
applications busy. Move the code that took a finished result into the callback
that delivers the result, and code that compared times into a timer.

## Common Views

- `Text`, [`RichText`, `MarkdownView`](RICH_TEXT.md)
- `Button`
- `Toggle`, `Slider`, `Select`, and the other [controls for forms](CONTROLS.md)
- [`Drawing`](DRAWING.md), `CanvasView`
- [`ScrollView`](SCROLLING.md)
- [`ListView`, `GridView`, `LazyVStack`](LISTS.md), [`Table`](TABLES.md)
- [`Image`](IMAGES.md)
- `Rectangle`
- `Spacer`
- `Divider`
- `Window`
- `VStack`, `HStack`, `ZStack`, and `FlowStack`, which begins a new line where the first is full
- `GeometryReader`, whose content depends on the room there is
- `NavigationView`, `NavigationLink`

### Sharing space in stacks

A `VStack` or an `HStack` divides its height or width in this order:

1. Views with a size of their own, such as a `Text` or a view with a fixed
   `frame`, get what they need.
2. Views that fill the space share the rest equally: a `ScrollView`, a
   `ListView`, a `Table`, a `TextView`, a `GeometryReader`, and a view with a
   `frame` of `f32::INFINITY`. If there is a `Spacer` as well, a frame with
   `max_height` or `max_width` around such a view limits its share, and the
   others get what it leaves. A frame that is `f32::INFINITY` along the stack
   ignores a limit of its own.
3. Each `Spacer` gets an equal part of what is left then. That can be nothing.

```rust
vstack![
    ScrollView::new(messages), // all the height above the button
    Spacer::new(),             // nothing
    Button::new("Send"),
]
```

So a `Spacer` is of use between views with a size of their own. For a gap next to
a view that fills the space, use `spacing`, `padding`, or
`Spacer::new().frame_height(12.0)`.

### Parts of a view in functions of their own

A function or method that describes a part of a view returns
`impl View + Clone`. `Clone` lets the caller use modifiers on the result.

```rust
use scarlet_ui_core::prelude::*;
use scarlet_ui_core::{NavigationLink, NavigationView};

#[derive(Clone)]
struct Library {
    albums: State<Vec<String>>,
}

impl Library {
    fn title(&self) -> impl View + Clone {
        Text::new("Library").text_style(TextStyle::Headline)
    }

    fn count(albums: &[String]) -> impl View + Clone + use<> {
        Text::new(format!("{} albums", albums.len()))
    }

    fn page(&self) -> impl View + Clone {
        let albums = self.albums.get();
        VStack::new((self.title(), Self::count(&albums)))
    }

    fn content(&self) -> impl View + Clone {
        let library = self.clone();
        NavigationView::new([NavigationLink::new("Library", move || {
            AnyView::new(library.page())
        })])
    }
}
```

Rust assumes that the returned view borrows from every reference among the
arguments, `self` included. That matters where the view outlives what was
borrowed. The compiler then reports that `albums` does not live long enough, or
that a lifetime may not. There are two ways out:

- `count` gets a reference to `albums`, which ends with `page`. `+ use<>` says
  that the view borrows nothing. A function with a type parameter names it:
  `+ use<V>`.
- `library` belongs to the closure of the link, and the page leaves the closure.
  `AnyView::new` makes a view that borrows nothing, so that `page` and the methods
  it calls need no `use<>`.

### Different views in one place

`AnyView` holds a view of any type, for an `if` with two kinds of content or a
function that returns one of several panels:

```rust
use scarlet_ui_core::prelude::*;

fn tracks(names: &[&str]) -> AnyView {
    if names.is_empty() {
        AnyView::new(Text::new("No tracks").tone(TextTone::Secondary))
    } else {
        let rows: Vec<_> = names.iter().map(|name| Text::new(*name).key(*name)).collect();
        AnyView::new(VStack::new(rows))
    }
}
```

It adds nothing to the tree. When the type of the content changes, the content is
replaced and its state is gone. A stack also takes a `Vec<Box<dyn View>>`, a list of
views of different types.

An application that has an `AnyView` of its own and imports it with `*` next to
the prelude gets the error E0659. Import it by name, or use this one.
