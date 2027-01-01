# Keyboard

People can use a window without a pointer: Tab moves between controls, shortcuts
reach a view from anywhere, and lists follow the arrow keys.

## Moving with Tab

Tab goes to the next control in the order of the description, Shift+Tab to the
previous one. Controls that are scrolled out of view are included, and are
scrolled into view when they get the focus. Disabled controls, those without a
size and those covered by a sheet or an alert are left out.

The focused control is marked with an outline from the first Tab until the next
click or touch. A button that was only clicked has the focus without the outline.
Text fields and lists show every focus.

Of a virtual list, the rows near the visible ones take part. More of them come up
as Tab moves on.

To move the focus from code, or to know where it is, see [Focus](FOCUS.md).

## Shortcuts

`keyboard_shortcut` uses a control with a key, wherever the focus is:

```rust
Button::new("Save")
    .on_click(save)
    .keyboard_shortcut(Shortcut::primary('s'))

TextField::new(query).keyboard_shortcut(Shortcut::primary('f'))
```

Buttons, links and views with `on_click` are pressed, toggles are switched, and
text fields and selects get the focus. In a container it is the first control that
can be used.

`on_shortcut` does something that has no control:

```rust
Player::new().on_shortcut(Shortcut::key(KeyCode::Space), toggle_playing)
```

| Shortcut | Keys |
| --- | --- |
| `Shortcut::primary('s')` | Command+S on macOS, Ctrl+S elsewhere |
| `Shortcut::primary('s').shift()` | The same with Shift; there are `.alt()` and `.control()` too |
| `Shortcut::key(KeyCode::F(5))` | F5 |
| `Shortcut::key(KeyCode::Left).with_primary()` | Command or Ctrl with the arrow key |
| `Shortcut::DEFAULT_ACTION` | Enter, for the main button of a window or sheet |
| `Shortcut::CANCEL_ACTION` | Escape |

- The focused view gets the key first, then those around it. A shortcut is for
  what they leave. While text is edited, shortcuts of plain letters, of arrow
  keys and of Backspace or Delete rest.
- Enter in a `TextField` is left to shortcuts, and to the default button of an
  alert, unless the field has `on_submit` or `blur_on_submit`.
- A shortcut is used once however long the key is held. On macOS, repeats with
  Command do count.
- It rests while its view is disabled, under a sheet or an alert, or not part of
  the window. Inside a sheet, a shortcut for Enter or Escape comes before what
  these keys mean for the sheet.
- If several views have the same shortcut, the first that can be used takes it.
- `accessibility_hidden` hides a control from `keyboard_shortcut` as well. Use
  `on_shortcut` there.

In a browser, the page keeps the keys that a mounted view has as its shortcut, and
all others stay with the browser. Some, such as Ctrl+T and Ctrl+W, are never given
to a page.

A menu item shows a shortcut but does not listen for it, except in the menu bar of
macOS. Give it the same one, so that both agree:

```rust
const SAVE: Shortcut = Shortcut::primary('s');

MenuItem::new("Save").shortcut(SAVE)
```

To take a key before the focused view does, use `on_event_capture`.

## Modifier keys

`on_modifiers_changed` tells which modifier keys are held while the focus is on a view
or inside it:

```rust
TextView::new(document, selection)
    .on_modifiers_changed(move |held| links_open.set(held.primary()))
```

When the focus comes in while a key is held, that is a change as well. When it leaves,
or the window loses the keyboard, the action gets the empty set, so no view keeps showing
a key that was released elsewhere. The focused view still gets all its keys.

For the keys at the pointer, wherever the focus is, use
[`on_pointer_hover`](GESTURES.md#following-the-pointer-without-a-press).

## Lists and grids

```rust
ListView::new(songs, selected, 32.0, song_row)
    .keyboard_selection(true)
    .on_activate(move |index| play(index))
```

The list becomes one stop for Tab, and takes the focus on a click. Then the arrow
keys, Home, End, Page Up and Page Down move the selection and keep it in view, and
Enter calls `on_activate`. A `GridView` moves by its rows and columns, as many as
fit at the moment.

This is for rows that are not controls themselves. A button in a row is a stop of
its own, and has the focus after a click on it.

With `multiple_selection`, Shift extends the selection, Ctrl or Command and A
selects everything and Escape nothing. While `selecting` is on, the arrow keys add
the items they reach to those that are selected. In a `TreeView` the right and left arrow keys
show and hide what an item contains, and go to the first item in it or the one
around it. See [Lists and grids](LISTS.md#selecting-several-items) and
[Trees](TREES.md).

`Table` and `TreeView` do this by themselves. Views that take keys in another way can use
`focusable` with `on_key`. While something around them is `disabled`, they do not
take the focus, and one that had it sets its state to `false`. An `on_key` around
it rests as well while it is disabled, even for keys it does not use.

## Keys for a render object

A view gets keys with `focusable` and `on_key` around it. An
`RenderObject` that is a control by itself can do without them:

| Method | |
| --- | --- |
| `accepts_focus` | Whether it can have the focus now. Tab and a press reach it then. |
| `has_focus` | Whether it has the focus. |
| `focus_changed(focused, visible)` | The focus came or went. Keep it for `has_focus`, and draw it if `visible`, which means that people move with Tab. Return whether to draw again. |

While it has the focus, `handle_event` gets the keys in `Phase::Target`. Those for
which it returns `false` go on to the views around it and to shortcuts. Tab and
Shift+Tab always move on.

- `focus_changed` is also called when only `visible` changes. If it sets a state,
  compare first, as setting an equal value notifies too.
- An object that stops accepting the focus, because it is disabled for example,
  has to say `false` in `has_focus` as well. `disabled` around the view does not
  do this for it: read `IsEnabled::current()` where the object is made and
  updated. Forget the focus then, or it is back once the object is enabled.
- Take a new description in `update`. An object that is made again instead gets
  the focus again, with `visible` as `false` if its element stays.
- An object that is removed while it has the focus is only told if its removal is
  animated.
- Do not put `focusable` around such an object. The two would be separate stops
  for Tab.
