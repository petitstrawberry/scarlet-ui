# Controls of your own

`ValueControl` is a control for a number of which you only write the look: a knob,
a fader, a wheel to turn. It handles the mouse and a finger, the keys, the focus,
being disabled, and what screen readers read and change.

```rust
use scarlet_ui_core::prelude::*;

fn knob(level: &State<f32>) -> impl View + Clone + use<> {
    ValueControl::new(level.clone(), -60.0..=6.0)
        .snap(0.5)
        .reset_to(0.0)
        .value_text(|level| format!("{level:.1} dB"))
        .content(|state| {
            let shown = (state.fraction as f32, state.dragging, state.focus_ring);
            Drawing::of(shown, |ctx, size, &(fraction, dragging, focus_ring)| {
                let palette = ColorPalette::current();
                let center = Point::new(size.width / 2.0, size.height / 2.0);
                let radius = size.width.min(size.height) / 2.0 - 4.0;
                // Three quarters of a circle, open at the bottom.
                let (start, sweep) = (135.0_f32.to_radians(), 270.0_f32.to_radians());
                let ring = if focus_ring { palette.primary() } else { palette.border() };
                ctx.stroke_arc(center, radius, start, sweep, 4.0, ring);
                ctx.stroke_arc(center, radius, start, sweep * fraction, 4.0, palette.primary());
                if dragging {
                    ctx.fill_circle(center, radius - 6.0, palette.border());
                }
            })
            .frame(40.0, 40.0)
        })
        .accessibility_label("Level")
}
```

The value is a `State` or a `Binding` of any integer or floating point type. A value
outside the range is shown at the nearest end, and showing it does not change it.

## What the content knows

The closure of `content` gets a `ValueControlState` and returns any view:

| | |
| --- | --- |
| `value`, `fraction` | The value within the range, and where it is, from 0 to 1 |
| `dragging`, `hovered` | What the pointer does |
| `focused`, `focus_ring` | Whether the keys go here, and whether that has to be seen |
| `enabled` | Whether it can be changed |

It runs again when one of these changes. With `Drawing::of` and only what you show,
a change of anything else draws nothing.

The content is only there to be looked at. Put no button or other control in it: that
would take the press away from the control, and screen readers would not find it.

The control is as large as its content. Without content it takes the space it is
offered and draws nothing, so that it can lie over something else.

## What the user can do

| Input | What it does |
| --- | --- |
| Dragging | Changes the value, with Shift ten times finer |
| Up, Right, Down, Left | One step, with Shift a fine one |
| Page Up, Page Down | Ten steps |
| Home, End | The ends of the range |
| Double click or tap | What `reset_to` or `reset_with` says |
| Escape while dragging | Brings the old value back |

The wheel scrolls what is around the control.

A step is a hundredth of the range and a fine step a tenth of that; for integers both
are 1. `step` and `fine_step` change them. `snap` allows only whole steps, counted
from the start of the range, for every kind of input.

`map_key` gives a key another meaning. `None` leaves it as it is:

```rust
use scarlet_ui_core::prelude::*;

let tempo = State::new(StateId::new(1), 120.0_f64);
let control = ValueControl::new(tempo, 20.0..=300.0)
    .reset_to(120.0)
    .map_key(|key, modifiers, tempo| match key {
        KeyCode::Home => Some(ValueKey::Reset),
        KeyCode::Up if modifiers.shift => Some(ValueKey::Set(tempo * 2.0)),
        _ => None,
    });
```

## How a drag counts

`DragMapping` says how the way of the pointer becomes a value:

| | |
| --- | --- |
| `vertical(travel)`, `horizontal(travel)` | The whole range takes `travel` pixels, wherever the drag begins. A press alone changes nothing |
| `vertical_track(top, bottom)`, `horizontal_track(leading, trailing)` | The value is where the pointer is, with this much left out at the ends. A press or a tap sets it at once |

`vertical(120.0)` is the default. A finger that moves in the other direction scrolls
what is around the control.

For a track, `hit_area` can limit the control to a part of its space. The pointer
reaches what is behind it elsewhere:

```rust
use scarlet_ui_core::prelude::*;

fn fader(gain: &State<f32>) -> impl View + Clone + use<> {
    ValueControl::new(gain.clone(), 0.0..=1.0)
        .drag(DragMapping::vertical_track(6.0, 6.0))
        .hit_area(|at, size| (at.x - size.width / 2.0).abs() <= 12.0)
        .content(|state| {
            Drawing::of(state.fraction as f32, |ctx, size, fraction| {
                let palette = ColorPalette::current();
                let x = size.width / 2.0;
                let y = size.height - 6.0 - fraction * (size.height - 12.0);
                let track = Rect::from_xywh(x - 2.0, 4.0, 4.0, size.height - 8.0);
                ctx.fill_rounded_rect(track, 2.0, palette.border());
                let thumb = Rect::from_xywh(x - 12.0, y - 5.0, 24.0, 10.0);
                ctx.fill_rounded_rect(thumb, 5.0, palette.primary());
            })
        })
        .frame(60.0, 160.0)
}
```

Put `hit_area` on the control and the frame outside it. Modifiers around the control
are not limited by it.

## Values that are not spread evenly

`scale` places the values: a function that gives the place from 0 to 1, and one that
undoes it. A frequency, where every octave takes the same way:

```rust
use scarlet_ui_core::prelude::*;

let frequency = State::new(StateId::new(1), 440.0_f64);
let octaves = 10.0;
let control = ValueControl::new(frequency, 20.0..=20_480.0).scale(
    move |frequency| (frequency / 20.0).log2() / octaves,
    move |place| 20.0 * (place * octaves).exp2(),
);
```

Without a `step`, the keys then go a hundredth of the way, but with integers still 1.

## Your model and undoing

- `on_change` hears each value that was written.
- `on_edit` hears when changes that belong together begin and end: `EditPhase::Started`,
  and then `Ended` or `Cancelled`. A drag is one such change, however often it writes,
  and so is a key. Make one step to undo from it.
- `set_with` gives new values to a function instead of the binding, for a model that
  checks or rounds them. The control shows what the binding says. A drag counts from
  where it began, so rounding does not hold it up.
- `restoring` keeps more than the number for a drag that is cancelled, such as a text
  as the user typed it:

```rust
use scarlet_ui_core::prelude::*;

/// A control for the number in a text field.
fn control(text: &State<String>) -> ValueControl<f64> {
    let kept = text.clone();
    let number = text.bind_map(
        |text| text.parse().unwrap_or(0.0),
        |text, number: f64| *text = format!("{number:.2}"),
    );
    ValueControl::new(number, 0.0..=1.0).restoring(move || {
        let (text, before) = (kept.clone(), kept.get());
        move || text.set(before)
    })
}
```

A drag is cancelled by everything that [cancels a drag gesture](GESTURES.md#dragging),
also when the control is disabled or removed. Then the old value is written back.

## Screen readers

They find one slider with its value and its range, and can change it. Its name comes
from `accessibility_label` around the control, and `value_text` says the value in words
or with its unit. More and less do what the keys Up and Down do, with what `map_key`
makes of them.
