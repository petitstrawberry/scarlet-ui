# Sheets, alerts, popovers, tooltips and toasts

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

A popover is a small sheet next to the view that presents it, and a tooltip
explains a view while the pointer rests on it:

```rust
let options = Button::new("Options")
    .on_click(move || open.set(true))
    .popover(shown, || Text::new("Details").padding(12.0))
    .popover_edge(Edge::Trailing)
    .help("Change how the list is shown");
```

## Layout

The presenting view keeps its place and size. The modal belongs to the window: no
scroll view or clip around the presenter affects it. A sheet is centered at the
size its content asks for, at most the window less a 16 pixel margin; put long
content in a `ScrollView`. The surface adds no padding of its own. The window
behind is dimmed, except for a title bar drawn by ScarletUI, whose buttons keep
working. A view outside any `Window` cannot present.

A popover appears below its view, or on the side given to `popover_edge`, and on
the opposite side where that has more room. It is centered on the view as far as
the window allows, stays 8 pixels inside it, and follows the view when that moves.
The window behind is not dimmed.

An alert has a fixed width. Two short buttons share a row with the cancelling one
first; otherwise buttons are stacked with it last. Without buttons there is "OK".

## Appearance

Sheets, alerts, popovers and tooltips are glass: what is behind shows as soft
colors, and text on them stays legible whatever that is. `panel_style` changes
them, together with menus and the options of a `Select`, for everything that a
view or a `Window` contains:

```rust
// Opaque, for example where many of them open on a slow device.
Window::new("Notes", content).panel_style(SurfaceStyle::solid(SystemColor::Surface));

// Only this one lets more through.
let clearer = GlassMaterial::panel().opacity(0.6);
delete.panel_style(SurfaceStyle::bubble_glass().material(clearer));
```

`GlassMaterial::panel()` has the colors of the view that is being described, so
make it in the body of a component if those can change. Shape and shadow stay
those of each kind. Glass in a menu that is a window of the operating system is
opaque, as nothing behind it can be read. See [Glass](GLASS_MATERIAL.md) for
what it costs and `set_glass_quality` to limit it everywhere.

## Dismissal

| | Sheet, popover | Alert |
|---|---|---|
| Set the state | yes | yes |
| Escape | yes | the cancel button, or the only one |
| Click outside | yes | no |
| Enter | no | the default button |

`interactive_dismiss_disabled(true)` leaves a sheet or popover to its own controls, for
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
Nothing in a new modal is focused, unless a control in it has
[`initial_focus`](FOCUS.md); the first Tab goes to its first control. When it is
dismissed, focus returns to where it was. Keys that no control inside uses
are offered to `on_key` handlers in the modal, never to those behind it. The same
holds for [shortcuts](KEYBOARD.md#shortcuts), which also give a sheet a button for
Enter.

Modals can present further ones. The most recently presented is on top and is the
only one taking input. Dismissing one also dismisses those presented from inside it.

Assistive technology sees the topmost modal as a dialog or an alert, without the
content it covers. An alert is named by its title; name a sheet with
`presentation_label`.

## Tooltips

`help` shows its text after the pointer has rested on the view for 0.6 seconds,
or at once when it comes from a view whose tooltip is visible. The next key,
click or scroll removes it until the pointer comes to another view. Where helped
views nest, the innermost answers. Long text wraps.

A tooltip never takes input or focus. Its text is also the accessibility hint of
the view, which is how keyboard and touch users can reach it, so do not put
anything there that the view does not make clear by itself.

## Animation and cost

Sheets and alerts fade and scale in for 180 ms and out again, popovers and
tooltips fade in 110 ms; input behind a dismissed modal
returns at once. Change the state inside `without_animation` to skip this.

The content closure runs when the modal is shown and again whenever the
presenting view is described anew. State read by views inside the modal updates
it as usual. A view whose modal is not shown costs one state subscription, and one
with a tooltip not even that.

## Toasts

A toast says something that needs no answer, above the bottom of the window. Give
the content of the window a list of them once, and add to it from anywhere:

```rust
let toasts = State::new(StateId::new(3), Vec::new());
let messages = toasts.clone();

let content = Button::new("Delete")
    .on_click(move || {
        messages.update(|list| {
            list.push(Toast::new("Moved to the bin").action("Undo", restore));
        });
    })
    .toasts(toasts);
```

`Toast::success`, `Toast::warning` and `Toast::error` have a mark. Several toasts
are stacked, the newest at the bottom, and are above sheets and alerts. Each leaves
the list by itself after 4 seconds, or 8 with an action; `duration` changes that, and
with `Duration::MAX` it stays until it is closed. The time does not run out while
the pointer is on the toast. A long text wraps.

Toasts take clicks only where they are and never take focus by themselves, but Tab
reaches their buttons. Assistive technology announces them when it has finished
speaking, and errors at once. What an action does should also be possible
elsewhere, as the toast goes away.
