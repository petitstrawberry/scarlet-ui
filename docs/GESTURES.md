# Gestures

Three modifiers tell a view what the user does with it, for the mouse and for a
finger alike:

| | Runs |
| --- | --- |
| `on_drag_gesture(gesture, action)` | From the first movement of a drag until its end |
| `on_tap_gesture(count, action)` | For every `count` clicks or taps in a row |
| `on_long_press_gesture(gesture, action)` | Once, while the view is held down without moving |

For what a single click does, use a `Button` or `on_click`. For moving a value
into another view, use [drag and drop](DRAG_AND_DROP.md).

## Dragging

```rust
use scarlet_ui_core::prelude::*;

/// A strip whose width follows the pointer.
fn strip(width: &State<f32>) -> impl View + Clone + use<> {
    let (shown, width) = (width.get(), width.clone());
    Rectangle::new()
        .fill(SystemColor::Primary)
        .frame(shown, 40.0)
        .on_drag_gesture(DragGesture::new(), move |drag| match drag.phase {
            GesturePhase::Cancelled => width.set(drag.size.width),
            _ => width.set((drag.size.width + drag.translation.dx).max(40.0)),
        })
}
```

Every drag is `Started` once, `Moved` any number of times, and then either `Ended`
or `Cancelled`, once. Before it is `Ended`, the last place has been told with
`Moved`.

- `start` and `location` are in the coordinates that the view had when the drag
  began, and `translation` is the way between them. So the view can move, grow or
  scroll with its own drag. `size` is the size it had then.
- `modifiers` are the keys that are down. Pressing or releasing one during a drag
  is told as `Moved`.
- `click_count` is 2 for a drag that began with a double click.

A drag begins after 5 logical pixels, and is told the whole way from the press.
`minimum_distance` changes that. With 0 it begins with the press itself, which
suits an area where a click also means something, like the ruler of a timeline:

```rust
use scarlet_ui_core::prelude::*;

let place = State::new(StateId::new(1), 0.0_f32);
let ruler = Rectangle::new().on_drag_gesture(
    DragGesture::new().minimum_distance(0.0),
    move |drag| place.set((drag.location.x / drag.size.width).clamp(0.0, 1.0)),
);
```

If a button inside the view is pressed, even such a drag waits for a movement, so
that the button can still be clicked.

A drag is `Cancelled` by Escape, another mouse button, a second finger on the same
view, when the window loses the focus, and when the view is removed, disabled or
covered by a sheet. Put back what the drag has changed. The rest of that press does
nothing.

### With a finger

A finger needs 8 pixels to drag. In a scroll view it must either drag or scroll,
and `axis` says which:

| | A finger that moves sideways | up or down |
| --- | --- | --- |
| `TouchDragAxis::Both` | drags | drags |
| `TouchDragAxis::Horizontal` | drags | scrolls |
| `TouchDragAxis::Vertical` | scrolls | drags |

`Both` is the default. If the scroll view is inside the view with the gesture,
`Both` leaves the finger to it. The mouse drags in every direction, whatever the
axis is.

### Several fingers

A finger belongs to the view that it comes down on until it is lifted, if that view
can be dragged, clicked, held or scrolled, or takes the keyboard. So people move two faders at once, hold
a button while they drag, or scroll a list beside all that. Nothing has to be turned
on, and the actions of each view hear only of their own finger.

- **Two fingers on the same view** drag, tap and hold nothing there. What the first
  one did is cancelled, and `on_event` gets `TouchGesture::Pinch` for both. Other
  views do not notice. In a `RangeSlider`, each of the two moves a thumb, and a third
  one ends what the first one does.
  Two fingers on two buttons that lie on a drawing with `on_event` do not pinch it.
- **A finger that moves on a button** drags or scrolls what is around the button,
  and belongs to that view from then on. If another finger is there already, they
  are two on the same view.
- **A scroll view does not begin to scroll** while a finger drags a control in it.
  One that scrolls already goes on, but does not run on by itself at the end.
- **Escape** cancels the drag gestures of all fingers and of the mouse, as a key
  cannot tell which one is meant. So does a window that loses the focus.
- The mouse goes beside the fingers in the same way. It has one press at a time.
- Only one item is [dragged and dropped](DRAG_AND_DROP.md) at a time.

Each control takes the keyboard focus when it is touched, so the keys go to the last
one.

## Several clicks or taps

```rust
use scarlet_ui_core::prelude::*;

let zoom = State::new(StateId::new(1), 2.0_f32);
let map = Text::new("Map").on_tap_gesture(2, move |_| zoom.set(1.0));
```

Nothing waits to see whether more clicks follow. If a view has an action for one
click and one for two, a double click runs the first, the first again, and then
the second. Four clicks are two double clicks.

A row of a [list](LISTS.md) can have one: the click still selects the row.

## Holding

```rust
use scarlet_ui_core::prelude::*;

let editing = State::new(StateId::new(1), false);
let title = Text::new("Title")
    .on_long_press_gesture(LongPressGesture::new(), move |_| editing.set(true));
```

It runs after half a second, without waiting for the release, and nothing else
follows from that press: no click, no tap and no drag. `minimum_duration` and
`maximum_distance` change when it counts.

On a `draggable` view a finger lifts the item after 0.4 seconds, so a long press
there needs a shorter time.

## Following the pointer without a press

`on_pointer_hover` tells a view where the pointer is over it and which modifier keys
are held, also when a key goes down or up while the pointer stands still:

```rust
use scarlet_ui_core::prelude::*;

/// Where a click with Alt, or Option, would cut the clip.
fn clip(cut: &State<Option<f32>>) -> impl View + Clone + use<> {
    let (at, cut) = (cut.get(), cut.clone());
    let line = at.map(|at| {
        Rectangle::new()
            .fill(SystemColor::Error)
            .frame(1.0, 60.0)
            .offset(at, 0.0)
    });
    ZStack::new((Rectangle::new().frame(300.0, 60.0), line))
        .alignment(Alignment::TopLeading)
        .on_pointer_hover(move |hover| {
            cut.set(match hover {
                HoverPhase::Active(hover) if hover.modifiers.alt => Some(hover.position.x),
                _ => None,
            });
        })
}
```

- `HoverPhase::Active` comes when the pointer enters, when it moves, when the keys
  change, and when the view moves below the pointer, by scrolling for example.
- `HoverPhase::Ended` comes once, when the pointer leaves the view or the window, when
  the view goes away, and when a sheet or a menu covers it.
- It only watches. The views inside and around it get all their events, and it hears of
  the pointer whatever they do with one. A disabled view is told as well.
- A pressed button changes nothing: the hover goes to what is below the pointer. During
  a drag gesture it stays with the views where the drag began, and during drag and drop
  nothing is hovered.
- A finger does not hover.
- The keys are known only while the window has the keyboard. When it loses that, none
  is held.

For the keys while a view has the focus, wherever the pointer is, use
[`on_modifiers_changed`](KEYBOARD.md#modifier-keys).

## Which view gets the pointer

- Of two gestures of one kind, the view closest to the pointer has it. Taps of
  different counts do not exclude each other.
- Different kinds go together on one view, in any order. Whatever happens first
  wins: a movement begins the drag, time the long press, and a release the tap. A
  drag with a distance of 0 is always first.
- A button, a toggle, a link or an `on_click` inside the view keeps its click.
  Dragging or holding it is for the gesture around it, and then it is not clicked.
- A slider and a scroll bar use the press for themselves, and with a mouse so do a
  text field and selectable text. Gestures around them do not hear of it. A finger
  that moves on a text drags the view around it.
- A drag gesture uses the press of the mouse. What is around it and acts on the
  press, such as a list that selects several rows, does not hear of it. In a row,
  put the gesture on a handle and not on the whole row.
- An `on_click` around a tap gesture runs as well.
- Between a drag gesture and a `draggable`, the inner one has the mouse. If the
  `draggable` is the inner one, a finger that moves at once makes the gesture, and
  one that rests first lifts the item. If the gesture is, it has the finger too.

## Keyboard and screen readers

Gestures are for the pointer only. Offer what they do in another way as well, such
as a button, a [shortcut](KEYBOARD.md) or a menu command.
