# Focus

The control that has the focus gets the keys. A click, a touch and Tab move it, and
so can the application: to the next field after Return, or to the field that is
wrong. For Tab and shortcuts see [Keyboard](KEYBOARD.md).

## A form

A `FocusState` holds which of several controls has the focus. Name the controls in
an enum, and mark each one with `focused`:

```rust
use scarlet_ui_core::prelude::*;

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Name,
    Password,
}

#[derive(Clone, Default)]
struct SignIn {
    name: State<String>,
    password: State<String>,
    focus: FocusState<Field>,
}

impl SignIn {
    fn body(&self) -> impl View + Clone + use<> {
        let next = self.focus.clone();
        let (by_key, by_button) = (self.clone(), self.clone());
        VStack::new((
            TextField::new(self.name.clone())
                .placeholder("Name")
                .on_submit(move || next.set(Field::Password))
                .focused(self.focus.on(Field::Name))
                .initial_focus(),
            TextField::new(self.password.clone())
                .placeholder("Password")
                .secure(true)
                .on_submit(move || by_key.submit())
                .focused(self.focus.on(Field::Password)),
            Button::new("Sign In").on_click(move || by_button.submit()),
        ))
        .spacing(8.0)
    }

    fn submit(&self) {
        if self.name.get().is_empty() {
            self.focus.set(Field::Name);
        } else if self.password.get().is_empty() {
            self.focus.set(Field::Password);
        } else {
            // Sign in.
        }
    }
}

let form = SignIn::default();
let view = form.body();
form.submit();
assert!(form.focus.is(&Field::Name));
```

The value is always right, also when a person moves the focus. `None` means that
none of these controls has it. Another control of the window may.

With `#[derive(View)]`, write `#[view(untracked)]` on the `FocusState` unless the
body reads it. Each change of the focus describes the component again otherwise. The
controls are up to date in both cases.

## Which one to use

| Want | Write |
| --- | --- |
| Know or move the focus of one control or list | `.focused(binding)` with a `State<bool>` |
| The same for one of several | `FocusState<Field>` and `.focused(focus.on(Field::Name))` |
| Focus a control when it appears | `.initial_focus()`, or `FocusState::starting_at(field)` |
| Know whether the focus is anywhere in a panel | `.focused(binding)` on the panel |
| Let a view of your own take keys | `.focusable(binding)` |

`focused` comes after the methods of the control, such as `placeholder`. It works for
every control, a [`ValueControl`](CUSTOM_CONTROLS.md) included, and for lists with
`keyboard_selection(true)`. It never makes a view able to take the focus.

`initial_focus` acts each time the view appears. Do not use it in the rows of a long
list, since rows appear again while the list scrolls. `autofocus` of the text fields
still works. It does not tell where the focus is, scrolls nowhere and opens no
software keyboard.

## What happens when

- **The focus moves before the next frame is painted**, and before the next key is
  handled. What a handler sets last counts, whatever the click itself did to the
  focus.
- Return that is held down acts once: it goes on by one field, not to the end of the
  form. The same holds for Escape.
- Code can focus what Tab can reach. Of a panel, that is the first such control in it.
  Asking for a panel that has the focus inside changes nothing.
- A control that is **not there yet, disabled, or behind a sheet or an alert** gets
  the focus once it can. The value keeps reading what was asked for. If a person moves
  the focus while a control is disabled, the request is dropped. A click has no effect
  on a request for a control that is not there or is covered.
- A field that asks for the focus takes it from another field of the same
  `FocusState` at once, even if it has to wait itself.
- **When the control goes away or is disabled**, the focus goes to the closest view
  around it that takes keys, or to nothing. The value becomes `None`.
- When a **sheet** closes, the focus returns to where it was, and the value follows. A
  request made meanwhile comes first.
- A row of a long list that is **out of view may not exist**. Scroll to it as well.
- Setting `None` takes the focus from a marked control. If something else has the
  focus, nothing changes.
- Setting a value never brings a window to the front. While the window is not active,
  the value and the focus stay.
- The control is scrolled into view, one frame later.
- A field that gives up the focus by itself, with `blur_on_submit` or for Escape, does
  so after its callback. To keep it there, do not use `blur_on_submit`.

Use each value for one control at a time, and one `FocusState` for each window. With
two controls for one value the last one gets the focus.

## Software keyboards

On a touch screen, a text field that the application focuses opens the software
keyboard as a tapped one does. Giving up the focus closes it. If a person closes the
keyboard, the field loses the focus, and the value becomes `None`.

A browser opens its keyboard only while it handles a tap. The field has to be there
already when the handler of the tap asks for it. One that the handler inserts, or one
that a timer focuses, gets the caret, and the keyboard opens with the next tap on it.
`automatic_software_keyboard(false)` turns all of this off for a field.

## Render objects

An object of your own takes part with the methods `accepts_focus`, `has_focus` and
`focus_changed` of `ElementRenderObject`. See
[keys for a render object](KEYBOARD.md). A view with `focused` around it then reports
and moves its focus like that of any other control.
