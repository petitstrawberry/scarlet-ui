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
let place = State::new(StateId::new(1), (0, 0));
canvas.on_mouse_move(move |x: i32, y: i32| place.set((x, y)));

if let Event::Mouse(MouseEvent::Wheel { delta_y, .. }) = event {
    if delta_y != 0 {
        offset -= delta_y as f32;
    }
}
```

Now:

```rust
let place = State::new(StateId::new(1), (0.0, 0.0));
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
- `TouchChange` and `TouchFrame` are still `PartialEq`, but no longer `Eq`.
- `ScrollVelocityTracker` of `scarlet-scroll-motion` takes places in `f32`.

A platform of your own passes on the fractions it has, and leaves out what is
not finite; a debug build panics on such an event. The C interface of
`scarlet-ui-window-c` still takes whole pixels.
