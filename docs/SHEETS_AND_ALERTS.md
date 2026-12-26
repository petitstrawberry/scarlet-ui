# Sheets and alerts

A sheet presents any view above the window until it is dismissed. An alert asks
a short question that has to be answered. Both are driven by a `State` and can be
attached to any view inside a `Window`, usually the control that opens them:

```rust
use scarlet_ui_core::prelude::*;

let editing = State::new(StateId::new(1), false);
let open = editing.clone();
let done = editing.clone();

let edit = Button::new("Edit...")
    .on_click(move || open.set(true))
    .sheet(editing, move || {
        let done = done.clone();
        VStack::new((
            Text::new("Details"),
            Button::new("Done").on_click(move || done.set(false)),
        ))
        .spacing(12.0)
        .padding(24.0)
    })
    .presentation_label("Edit details");
```

```rust
let asking = State::new(StateId::new(2), false);
let ask = asking.clone();

let delete = Button::new("Delete...")
    .on_click(move || ask.set(true))
    .alert(
        asking,
        Alert::new("Delete this file?")
            .message("This cannot be undone.")
            .button(AlertButton::cancel("Cancel"))
            .button(AlertButton::destructive("Delete", || delete_file())),
    );
```

When the modal is about something, keep that in the state instead of a flag.
Dismissing sets it back to `None`:

```rust
let list = files.alert_item(deleting, |file: File| {
    Alert::new(format!("Delete {}?", file.name))
        .button(AlertButton::cancel("Cancel"))
        .button(AlertButton::destructive("Delete", move || file.delete()))
});
```

`sheet_item` does the same for sheets.

## Layout

The presenting view keeps its place and size. The modal belongs to the window: no
scroll view or clip around the presenter affects it. A sheet is centered at the
size its content asks for, at most the window less a 16 pixel margin; put long
content in a `ScrollView`. The surface adds no padding of its own. The window
behind is dimmed, except for a title bar drawn by ScarletUI, whose buttons keep
working. A view outside any `Window` cannot present.

An alert has a fixed width. Two short buttons share a row with the cancelling one
first; otherwise buttons are stacked with it last. Without buttons there is "OK".

## Dismissal

| | Sheet | Alert |
|---|---|---|
| Set the state | yes | yes |
| Escape | yes | the cancel button, or the only one |
| Click outside | yes | no |
| Enter | no | the default button |

`interactive_dismiss_disabled(true)` leaves a sheet to its own controls, for
example while it holds unsaved input. `on_dismiss` runs after either kind was
dismissed, whatever dismissed it, but not when the presenting view itself goes
away; the modal then goes with it.

The default button is the one marked with `default_action()`, else the only one
that neither cancels nor destroys. A destructive button is never chosen by Enter
unless marked. Each button first dismisses the alert and then runs its action, so
the action can present the next modal. A key that opened or closed a modal does
not act again until it was released.

## Input and focus

A modal takes the pointer, keyboard and gamepad input of its window. Tab stays
inside it.
Nothing in a new modal is focused; the first Tab goes to its first control. When
it is dismissed, focus returns to where it was. Keys that no control inside uses
are offered to `on_key` handlers in the modal, never to those behind it.

Modals can present further ones. The most recently presented is on top and is the
only one taking input. Dismissing one also dismisses those presented from inside it.

Assistive technology sees the topmost modal as a dialog or an alert, without the
content it covers. An alert is named by its title; name a sheet with
`presentation_label`.

## Animation and cost

Modals fade and scale in for 180 ms and out again; input behind a dismissed modal
returns at once. Change the state inside `without_animation` to skip this.

The content closure runs when the modal is shown and again whenever the
presenting view is described anew. State read by views inside the modal updates
it as usual. A view whose modal is not shown costs one state subscription.
