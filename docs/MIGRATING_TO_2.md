# Migrating to 2.0

What is gone since 1.0, and what to write instead.

## The legacy Scarlet runtime

The feature `legacy-scarlet-std` is gone from every crate, and with it the
support for `no_std` applications that get their runtime from the `scarlet-std`
crate. ScarletUI always uses Rust's own `std`, on Scarlet too.

Before:

```toml
scarlet-ui = { path = "crates/scarlet-ui", default-features = false, features = ["legacy-scarlet-std", "platform-sws"] }
```

Now:

```toml
scarlet-ui = { path = "crates/scarlet-ui", default-features = false, features = ["std", "platform-sws"] }
```

In the application, remove `#![no_std]` and `extern crate scarlet_std as std;`,
and build it for a Scarlet target with `std`, such as `aarch64-unknown-scarlet`
or `riscv64gc-unknown-scarlet`.

Applications that already use `std` change nothing. The feature `std` is still
accepted, but turns on nothing: leaving it out has no effect.

## States and their ids

`State::new(value)` creates a state with an id of its own. It used to take the
id first; code that needs a chosen id, such as tests and tools, calls
`State::with_id(id, value)` instead. `State::initial(id)` keeps its explicit
id; `State::default()` and `State::new(T::default())` create a state with a new
id.

`#[derive(View)]` no longer implements `Default`. Write the `Default` or the
constructor that the component needs, for example:

```rust
use scarlet_ui::prelude::*;

#[derive(View, Clone)]
struct Counter {
    count: State<i32>,
}

impl Default for Counter {
    fn default() -> Self {
        Self { count: State::new(0) }
    }
}

impl Counter {
    fn body(&self) -> Text {
        Text::new(self.count.get().to_string())
    }
}
```

A `Default` derived by the application on its own gives each state its own id.
It used to number the fields from 0 in every type, so `StateId::new(0)` no
longer names the first one. Compare with the `id()` of the state instead.

A `Slider` or a `Select` keeps for itself whether it is dragged or open. Two of
them for one state do not share that, and one that is removed and later
described anew is neither dragged nor open. `Slider::get_dragging` and
`Select::expanded` belong to the description that they are called on, and to its
clones: describe the control once more, and the new description has a state of
its own. To watch a drag from outside, pass a state that you keep to
`Slider::dragging_state`.

## Views and applications

The prelude has the derives and the macros `vstack!`, `hstack!`, `zstack!`,
`scenes!`, `navigation!`, `if_view!` and `match_view!`. `use scarlet_ui::prelude::*;`
is enough, and `scarlet-ui-macros` can go from `Cargo.toml`. Importing them by name
still works.

`#[derive(View)]` describes the content with the method `body`. A component with
`#[view(body = content)]` keeps working; without the attribute, rename the method.

An application no longer has to be a `View`. One that derived `View` only for its
states, without a body, does not compile any more. Derive `ApplicationState`:

```rust
use scarlet_ui::prelude::*;

#[derive(ApplicationState, Clone)]
struct Notes {
    title: State<String>,
}

impl Application for Notes {
    fn scenes(&self) -> impl Scene {
        WindowGroup::new("main", Window::new(self.title.get(), Text::new("Hello")))
    }
}
```

An `impl View` by hand for the same purpose becomes an `impl ApplicationState`, and
`listenables` its method `states`. An application that is shown as a view too keeps
its `View` and needs nothing else.

## Pointer coordinates

The places and distances in events of the mouse, the wheel and touch are `f32`
instead of `i32`. They are still in logical pixels, in the coordinates of the
view that gets them, but they are no longer rounded: on a display with a scale
of 2, the pointer moves in steps of half a pixel, and a slow touchpad scrolls by
less than a pixel at a time. This changes the fields of `MouseEvent`,
`TouchChange` and `TouchGesture`, and what the callbacks of `on_mouse_move` and
`on_mouse_delta` get.

Before:

```rust
let place = State::new((0, 0));
canvas.on_mouse_move(move |x: i32, y: i32| place.set((x, y)));

if let Event::Mouse(MouseEvent::Wheel { delta_y, .. }) = event {
    if delta_y != 0 {
        offset -= delta_y as f32;
    }
}
```

Now:

```rust
let place = State::new((0.0, 0.0));
canvas.on_mouse_move(move |x: f32, y: f32| place.set((x, y)));

if let Event::Mouse(MouseEvent::Wheel { delta_y, .. }) = event {
    if delta_y != 0.0 {
        offset -= delta_y;
    }
}
```

Where a whole pixel or a cell is needed, use `x.floor() as i32`. A cast alone
rounds towards zero, which puts -0.5 into the pixel 0.

What to look for besides the types:

- A callback of `on_mouse_move` can run more often, once for each place and not
  only for each whole pixel.
- The parts of a wheel distance come as they are, and nobody collects them into
  whole pixels. Code that takes a step for each event, or ignores small ones,
  has to add the distances up first.
- `ScrollView::exclusive_wheel_axis_lock_values` returns a least distance of 0
  instead of 1 unless it is set. A distance of 1 that is set in the application
  now also ignores a slow touchpad.
- `ScrollSource` has `Notches` as well: a wheel in a browser that turned by whole
  notches. A `match` needs an arm for it, and it can be that of `Unknown`.
- `TouchChange` and `TouchFrame` are still `PartialEq`, but no longer `Eq`.
- `ScrollVelocityTracker` of `scarlet-scroll-motion` takes places in `f32`.

A platform of your own passes on the fractions it has, and leaves out what is
not finite; a debug build panics on such an event. The C interface of
`scarlet-ui-window-c` still takes whole pixels.

## The distance of a wheel

On the desktop, one notch of a mouse wheel scrolls by 60 pixels. It was 8 in a
`ScrollView`, a list or a table, and 32 in a `TextView`. In a browser, the browser
says how far to go, as before. Only if it counts in lines, each is 20 pixels in all
views, where it was 8 or 32.

The events of `ScrollSource::Wheel` have 60 for a notch instead of 32, and
`ScrollView` multiplies them by 1 instead of 0.25 unless told otherwise. So where an
application sets `wheel_sensitivity` or `wheel_scale`, the same number goes almost
twice as far with a wheel. Touchpads and distances in pixels from browsers move by
the same as before. Only X11 and Windows do not tell touchpads from wheels, so there
touchpads go further as well.

- If it was there to make the wheel faster, remove it.
- If the wheel is to move as far as before, multiply it by 32 / 60. This makes
  touchpads and browsers slower as well.
- `wheel_scale_value()` returns 1 if nothing was set.

Code that handles `MouseEvent::Wheel` gets the larger distances too. If it counts
lines of 32, it has to count 60 for a notch now.

A `Select` scrolls by as many rows as the distance has, and not by one for each
event. The columns of a time go on by one value for each notch, also if a finer wheel
reports it in parts.

Turning a wheel up over the options of a `Select` now brings the rows above, as in
every other view that scrolls.

## Controls that keep their width

Date, time and stepper controls take the width of the widest text that they can show,
so they can be wider than before, and what is beside them no longer moves. A `frame`
gives them another width. The function that writes the text for a `Stepper`, a
`TimeFormat` or a `CalendarFormat` is called with other values than the current one.

`FontVariant` has the new field `monospaced_digits`. Code that names all fields has to
name this one too. `FontVariant::new()` with its methods works as before.

## Gesture recognisers

`TapGestureRecognizer`, `DragGestureRecognizer`, `LongPressGestureRecognizer`,
`GestureManager`, `GestureRecognizer` and `Gesture` of the module `event` are gone.
Nothing in ScarletUI used them, and an application had to give them every event
itself. Use the modifiers `on_tap_gesture`, `on_drag_gesture` and
`on_long_press_gesture` instead. [Gestures](GESTURES.md) describes them.

## Render objects

The extension trait `ElementRenderObject` is now named `RenderObject`, as in
the architecture guide. Import `RenderObject` from the prelude or from
`element` instead.

A render object paints only with `paint` and `paint_overlay`. They return
nothing now; an object that has nothing to show draws nothing:

```rust
fn paint<'a>(&'a self, ctx: &mut PaintContext<'a>, origin: Point) {
    ctx.fill_rect(Rect::new(origin, self.size), self.color);
}
```

Gone from `RenderObject` are `render`, `get_buffer`, `clear_buffer`,
`buffer_origin` and `requires_buffer_render_for_paint`. An object
that makes pixels by itself does so in `prepare_paint`, keeps them in a `Buffer`
of its own, and draws that in `paint` with `PaintContext::draw_buffer_ref`.

With them went the path that put buffers of elements together:

- the modules `compositor` and `render`; `DamageRect` is in `platform`;
- `render`, `get_buffer` and `clear_buffers` of `Element`;
- `Renderer`, `CpuRenderer`, `Frame` and `FrameSize`. To get the pixels of a
  tree, call `RenderingPipeline::render`; to draw paint commands into a buffer,
  use `backend::CpuPaintRenderer`;
- `set_paint_enabled` and `window_buffer` of `RenderingPipeline`;
- `draw_buffer` and `draw_buffer_rect` of `PaintContext`. Use
  `draw_buffer_ref` or `draw_temporary_buffer`, or the same names with `_rect`.

`WgpuRenderer::new` of `scarlet-ui-renderer-wgpu` takes no arguments. It presents
finished pictures and draws no views.

## `Element` is implemented by the library only

Other crates can call the methods of `Element`, but not implement it. A type that
handed its calls on to another element missed every method that was added later.
Instead of an element of your own, use

- a modifier or a component, to put something around a view;
- `RenderElement::with_children` and a `RenderObject`, to place children and to
  paint around them;
- a `Layout`, if only the places of the children matter.

## Types that can grow

Enums and structs that may gain variants or fields in 2.x are marked
`#[non_exhaustive]`. A `match` over such an enum needs a `_` arm, and a struct
is created through its constructor, `Default` or a builder instead of a struct
literal. The exhaustive enums without the attribute are complete on purpose,
such as axis choices, gesture phases and light and dark.

`Alignment` and `TextAlignment` are among them, and so are `GlyphSource`, which
is now made with `GlyphSource::new(advance, rasterize)`, and `GlyphCoverage`, whose
fields are set on a `GlyphCoverage::default()`.

Among them are `KeyCode`, `KeyEvent`, `SurfaceRole`, `NavigationPresentation`,
`WindowPlacement` and other choices of a look or a behavior. `TextStyleSpan`,
`TextDiagnosticSpan`, `TextInlayHint` and `FileDialogFilter` are made with `new`.

## The objects behind the views

The render objects of the built-in views, such as `ButtonRenderObject` and
`TextRenderObject`, are in `backend::objects` and no longer in `views`. A test
that looks for one imports it from there. `TextViewRenderObject` stays where it
was. To make a control of your own, use a style, a `ValueControl` or a
`RenderObject`, not one of these.

Also in `backend` now: `PipelineOwner`, `StateRegistry`, `PipelineId`,
`MountContext`, `DirtyFlags`, `DirtyPhase`, `ScrollAnchor`, `HitResult` and
`TouchArena`. The functions `mark_element_*` and `generate_element_id` are
private. A `State` or the result of `update` and `handle_event` tells what has
to be drawn again.

## Paths are a type of their own

`Path` is a struct and no longer another name for `Vec<Point>`. `fill_path`,
`stroke_path` and `stroke_line` still take points as a `Vec`, an array or a
slice. The functions that made paths are now constructors:

| Before | Now |
| --- | --- |
| `path_rect(rect)` | `Path::rect(rect)` |
| `path_rounded_rect(rect, radius)` | `Path::rounded_rect(rect, radius)` |
| `path_circle(center, radius)` | `Path::circle(center, radius)` |
| `path_triangle(a, b, c)` | `Path::triangle(a, b, c)` |

To change the points, do it before they become a `Path`. `PaintCommand` of the
module `backend` has them as a `Vec<Point>`.

## New paths for drawing and renderers

The module `renderer` is gone. What draws is in `drawing`, and what a renderer is
made of in `backend`. The modules below keep everything else.

| Items | Older path | New path |
| --- | --- | --- |
| `PaintContext`, `Path` | `renderer` | `drawing` |
| `PaintBackend`, `BackendFrame`, `CpuPaintBackend`, `CpuPaintRenderer`, `DisplayList`, `PaintCommand`, `PaintBuffer`, `BufferHandle`, `PaintExtension`, `PaintDependencies`, `PaintRegion` | `renderer` | `backend` |
| `GlyphRasterKey`, `RasterizedGlyph`, `rasterize_text` and its variants | `graphics` | `backend` |
| `IconMaskKey`, `RasterizedIcon`, `rasterize_icon` | `icon` | `backend` |
| `ElementTree` | `element` | `backend` |
| `EventDispatcher` | `event` | `backend` |
| `TextViewLayout`, `VisualLine` | `views::text_view` | `backend::text` |
| `PresentedFrame` | `renderer` | `pipeline` |
| `RendererBackendKind`, `CompositorBackendKind` | `renderer` | `platform` |

What moved to `backend` also left the root and the prelude. `RendererBackendKind`
and `CompositorBackendKind` left the prelude only. `PaintContext` stays in it.

`backend` may change in any 2.x release. The [draft of the 2.0
contract](2.0-contract.md) says what that means.

The methods of `PaintContext` that draw stay as they are. Those that read or join
recordings, such as `commands`, `buffers` and `append`, and those that draw a
display list or an extension are in the trait `backend::RecordedPaint`. Import it
where you call them:

```rust
use scarlet_ui::backend::RecordedPaint;
```

## Platform windows

An implementation of `PlatformWindow` needs only `poll_event`, `present`,
`set_title`, `size`, `resize`, `close`, `surface_id` and `as_any_mut`. Everything
else has a default. `minimize`, `maximize`, `restore`, `set_fullscreen`,
`request_move`, `move_window` and `get_screen_size` return
`Error::WindowOperationUnsupported` there; remove methods that did nothing.

The constructors `new` and `create_window_with_type` are no part of the trait, as
`PlatformBackend::create_window` makes the windows. `create_popup`,
`destroy_popup`, `set_workarea` and `set_window_type` are methods of
`SWSPlatformWindow`, the only window that had them.

## Errors of fonts

`FontStack::new`, `set_default_font` and the other functions that take the data
of a font return `FontError`. It was the error type of the font library before.

## Corners that a clip cuts off

A view with `clip_radius` no longer takes clicks, touches and hover for its content
in the corners that it cuts off. They go to what is behind. Before, only the view
itself left its corners out, but a button inside it could still be pressed there. To
keep the whole rectangle, put the action around the clip:

```rust
picture.clip_radius(24.0).on_click(open)
```

The prelude has the new names `Shape`, `Circle`, `Capsule` and `RoundedRectangle`.
If another `*` import brings the same name, import the one that you want by name.

## `focusable` in a disabled view

A view with `focusable` inside a view with `.disabled(true)` no longer takes the
focus, like the standard controls. If it had the focus, its state becomes
`false`, and enabling it does not bring the focus back. The same holds for
`Table`, and for `ListView` and `GridView` with `keyboard_selection`. To keep the
focus on a view, disable only what is inside it:

```rust
content.disabled(true).focusable(focused)
```

## `on_key` around a disabled view

An `on_key` around a disabled control, or inside a `.disabled(true)` view, is
no longer called. Before, keys the control did not use reached it anyway, so a
disabled control could still act on keys through the handler around it. To keep
receiving keys while a control is disabled, put `on_key` around a wider view
that contains an enabled control with the focus.

## `focused` and `initial_focus` on views

Every view has the methods `focused` and `initial_focus`, see [Focus](FOCUS.md). If
a trait of your own has a method with one of these names, the compiler asks which
one is meant: call it as `YourTrait::focused(view)`.

## Leaving a segmented picker

A press on a `Picker` with `PickerStyle::Segmented` picks its pill up. While the
button or the finger is down, the pill follows, also beside the picker, and letting go
chooses the closest option. Before, leaving the picker gave the press up. A finger that
rests on an option for a while now chooses it when it is lifted.

## Fonts of text grids

A `TextGrid` without a font of its own uses the monospaced default font, and no longer
the default font of other texts. Set one with
`set_default_font_variant(FontVariant::new().monospaced(), font)`, or give the grid a font.

## Navigation pages and safe areas

Fixed and mixed content of a `NavigationView` destination now stays inside the
safe area by default, clear of system edges and floating navigation chrome. A
destination that should paint edge to edge, such as a map or full-width image,
opts out with `NavigationLink::content_safe_area(SafeAreaEdges::NONE)`. Pages
whose root is a `ScrollView`, `ListView`, `GridView`, `TreeView`, a
`Refreshable` around one, or `ContentShell` — including through transparent
wrappers such as `key`, `on_geometry_change`, `tint`, or `Either` — keep their
full-bleed viewport and consume safe-area reservations as content insets, as
before; fixed content no longer needs an outer
`.safe_area_padding(SafeAreaEdges::ALL)`.

An application-defined page component is treated as fixed content even when
its body returns a `ScrollView`. Use
`NavigationLink::content_safe_area(SafeAreaEdges::NONE)` on that destination to
restore the full-bleed viewport; the inner scroll view still consumes the
safe-area reservations. A page that handles its own safe area ignores the
link's edges; configure partial edges with `ScrollView::content_safe_area` or
`safe_area_padding` instead, and note that `GeometryProxy::safe_area_insets()`
reports zero for handled edges inside that page.

Because fixed content is now laid out inside the safe rectangle, a page
background such as `VStack { .. }.background(color)` covers only that rectangle
instead of the canvas behind floating chrome. Put the background on the
`NavigationView` itself, or use a link with `SafeAreaEdges::NONE` and give the
page `content.safe_area_padding(SafeAreaEdges::ALL).background(color)`.

## Pages of tabs and navigation

Two pages of a `TabView` or a `NavigationView` are always different views, even
when they have the same type. A page that is opened starts at its top, and none of
its controls has the keyboard focus. Before, a page of the same type kept the
scroll position of the page before it, and a control could get the focus because
one at the same place of the other page had it. An application that gave its pages
a `key` for this no longer needs it. What a page has to remember belongs into the
state of the application, as before.

## The press of a draggable view

A view with `draggable` now answers to the press like a button: it swells by up
to 4 points, or 8 for a finger, and gets a little lighter until it is let go. A
view that already showed the press in its own way no longer has to. A clip close
around the view cuts off what reaches beyond its bounds, so leave a few points of
padding there. The rows of a `ListView` with `reorderable` only swell once they
are lifted. See [Drag and drop](DRAG_AND_DROP.md#what-the-user-sees).

## Text with modifiers in a fixed frame

A `frame` of a given width or height now places a `Text` or `RichText` with
`padding`, `background` or the like around it as it places the text alone: in the
center. The text was at the top left, and its background filled the frame. Say
where it belongs, and put a background that fills the frame around the frame:

```rust,ignore
Text::new(name)
    .padding(8.0)
    .frame(200.0, 40.0)
    .content_alignment(Alignment::Leading)
    .background(SystemColor::Surface)
```

## The current line of a `TextView`

The band behind the caret line is now a translucent wash of the text color
instead of the secondary background. In the light palette the old color lay
almost on the background, so the band was hard to see and merged with the
border. Set `current_line_color` to keep a color of your own.
