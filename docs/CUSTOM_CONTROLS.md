# Controls of your own

Buttons and toggles can [look different](#buttons-and-toggles) and still act as
buttons and toggles.

`ValueControl` is a control for a number of which you only write the look: a knob,
a fader, a wheel to turn. It handles the mouse and a finger, the keys, the focus,
being disabled, and what screen readers read and change.

For one of several views there is a [mark](#a-choice-with-your-own-views) that glides
to the chosen one and can be picked up.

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
what is around the control. Several controls can be dragged at once, with
[a finger each](GESTURES.md#several-fingers).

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

## A choice with your own views

A `Picker` shows labels. Where the choices are views of your own, `selection_item`
makes each of them one, and `selection_mark` around them draws the background of the
chosen one:

```rust
use scarlet_ui_core::prelude::*;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Inbox,
    Drafts,
    Sent,
}

/// Call this in the body of a view.
fn pages(page: &State<Page>) -> impl View + Clone + use<> {
    let chosen = page.get();
    let pages = [(Page::Inbox, "Inbox"), (Page::Drafts, "Drafts"), (Page::Sent, "Sent")];
    let rows = pages.map(|(page, name)| {
        let is_chosen = page == chosen;
        Text::new(name)
            .color(if is_chosen { SystemColor::Primary } else { SystemColor::Text })
            .padding_insets(EdgeInsets::new(14.0, 9.0, 14.0, 9.0))
            .frame_width(160.0)
            .content_alignment(Alignment::Leading)
            .selection_item(page)
    });
    VStack::new(rows.to_vec())
        .spacing(4.0)
        .selection_mark(page.clone())
        .fill(SystemColor::Primary.with_opacity(0.16))
        .corner_radius(9.0)
        .accessibility_label("Pages")
}
```

- A press lifts the mark like a drop of glass, where it is. It follows the pointer
  over the items, and beside them as well, and letting go chooses the closest one.
  The selection is written then, so a label that shows it changes its color then.
- The arrow keys, Home and End move it too. Screen readers find a group of radio
  buttons, named by what is in the items. For pages, `accessibility_role` with
  `TabList` around the mark and `Tab` around each item says so.
- The items can be in a row, in a column or in several rows, such as in a
  `FlowStack`, and can have different sizes. In its own row the mark glides. In
  another one it appears.
- If no item has the value of the selection, there is no mark. With an `Option` as the
  value, `None` is a selection of nothing.
- An item has to let the mark through, so give it no opaque background. It must
  contain no button or other control.
- `disabled` around the mark turns all of it off. On one item, it keeps that one from
  being chosen: a click does nothing there, the arrow keys skip it, and a mark that is
  let go on it goes to the closest other item. Write it after `selection_item`.
- In a scroll view that scrolls along the items, a finger scrolls, and a tap
  chooses. The mouse can still move the mark.

The held mark is larger than its item. What clips it, such as a scroll view, has to
leave 8 pixels around the items, and 22 beside, 16 above and 28 below for all of the
shadow. Put the mark inside the scroll view and not around it. A view that is written
later in the same stack covers what reaches into it.

## Buttons and toggles

A `ButtonStyle` is a function from the state of a button to a view. The button keeps
everything else: the mouse and a finger, Return and Space, the focus, shortcuts,
repeating while it is held, and what screen readers say.

```rust
use scarlet_ui_core::prelude::*;
use std::time::Duration;

#[derive(Clone, PartialEq)]
struct Tinted {
    color: Color,
}

impl ButtonStyle for Tinted {
    fn body(&self, button: ButtonStyleConfig) -> Box<dyn View> {
        let fill = match (button.pressed, button.hovered) {
            (true, _) => 0.30,
            (_, true) => 0.20,
            _ => 0.12,
        };
        let ring = if button.focus_ring { 2.0 } else { 0.0 };
        Box::new(
            button
                .label
                .color(self.color)
                .padding_insets(EdgeInsets::new(16.0, 8.0, 16.0, 8.0))
                .background(self.color.with_opacity(fill))
                .clip_radius(12.0)
                .border_rounded(self.color, ring, 12.0)
                .scale_effect(if button.pressed { 0.96 } else { 1.0 })
                .opacity(if button.enabled { 1.0 } else { 0.4 })
                .animation(
                    Animation::spring(Duration::from_millis(250), 0.7),
                    (button.pressed, button.hovered),
                ),
        )
    }
}

fn transport() -> impl View + Clone + use<> {
    HStack::new((
        Button::new("Play"),
        Button::new("Stop").enabled(false),
        // This one looks like all other buttons.
        Button::new("Help").button_style(AutomaticButtonStyle),
    ))
    .button_style(Tinted { color: Color::rgb(98, 84, 222) })
}
```

`button_style` around one button or around a whole window sets the style for every
button inside, also in sheets and popovers that open from there. The closest one
counts. Buttons with `header_style` and the buttons of alerts keep their look.

| | |
| --- | --- |
| `label` | The icon and the title, a view to be placed. `color` and `font_size` change it, unless the button has its own; `title()` and `icon()` tell what is in it |
| `pressed`, `hovered` | What the pointer, a finger or a key does |
| `focused`, `focus_ring` | Whether the keys go here, and whether that has to be seen. The style draws the ring |
| `enabled` | Whether it can be used. The style has to show it if not |
| `automatic()` | The standard look in this state, to add something to it |

The body is asked again when one of these changes, and when the style or the colors
around it change. Then:

- Return the same views with other values in each state. An
  [`animation`](ANIMATIONS.md) in it moves from one state to the next, and turns around
  where it is if the state changes back. The color of a background or of the label, the
  opacity, `offset`, `scale_effect` and `frame` can move.
- Put no button or other control in it: a press on that would not reach the button.
- On a long page with glass, fade the colors of a disabled button with `with_opacity`
  rather than all of it with `.opacity`: a page with an `.opacity` other than 1 on it
  is not kept as one picture.
- Do not read a `State` in it. Put the value into the style: it is compared with
  `PartialEq`, and equal styles draw nothing again.

A `ToggleStyle` is the same for a toggle. Instead of a label it knows `is_on`:

```rust
use scarlet_ui_core::prelude::*;
use std::time::Duration;

#[derive(Clone, PartialEq)]
struct Lamp;

impl ToggleStyle for Lamp {
    fn body(&self, toggle: ToggleStyleConfig) -> Box<dyn View> {
        let color = if toggle.is_on { SystemColor::Warning } else { SystemColor::Border };
        let ring = if toggle.focus_ring { 2.0 } else { 0.0 };
        Box::new(
            Spacer::new()
                .frame(22.0, 22.0)
                .background(color)
                .clip_radius(11.0)
                .scale_effect(if toggle.pressed { 0.85 } else { 1.0 })
                .padding(3.0)
                .border_rounded(SystemColor::Primary, ring, 14.0)
                .opacity(if toggle.enabled { 1.0 } else { 0.4 })
                .animation(
                    Animation::ease_out(Duration::from_millis(150)),
                    (toggle.is_on, toggle.pressed),
                ),
        )
    }
}

let power = State::new(StateId::new(1), true);
let view = Toggle::new(power)
    .accessibility_label("Power")
    .toggle_style(Lamp);
```
