# Bindings and the environment

A `State` owns a value. A `Binding` gives a view a value that something else
owns, and lets it change that value. The environment gives a value to everything
inside a view, without passing it from one to the next.

`State::new(value)` gives the state an id of its own. `#[derive(View)]` only
implements `View`; write the component's `Default` or constructor and create
its states with `State::new`. For a chosen id, for example in a test, use
`State::with_id(id, value)`.

## Bindings

Every control accepts a `State` or a `Binding`. Bind a field to edit it where it
is, instead of keeping a state for each control:

```rust
use scarlet_ui_core::prelude::*;

#[derive(Clone)]
struct Settings {
    sound: bool,
    volume: f32,
}

let settings = State::new(Settings { sound: true, volume: 0.5 });
let form = VStack::new((
    Toggle::new(settings.bind(|settings| &mut settings.sound)),
    Slider::new(settings.bind(|settings| &mut settings.volume)),
));
```

The function only points out where the part is. It runs for reading as well as
for writing, so it must not change anything or use a state.

A binding is cheap: make it where the view is described, and make a new one the
next time. `Binding` has `get`, `set` and `update`, like `State`.

### In a component of your own

Take a `Binding` for a value that the component edits but does not own.
`#[derive(View)]` rebuilds the component when the value changes:

```rust
use scarlet_ui::prelude::*;
use scarlet_ui_macros::View;

#[derive(View, Clone)]
#[view(body = content)]
struct SettingRow {
    title: &'static str,
    value: Binding<bool>,
}

impl SettingRow {
    fn content(&self) -> impl View + Clone + use<> {
        HStack::new((Text::new(self.title), Toggle::new(self.value.clone())))
    }
}
```

`State::into` makes a `Binding` to the whole value. For a constructor, take
`impl Into<Binding<T>>` to accept both.

### What a change rebuilds

A change through a binding is a change of the state, and notifies everything
that depends on that state. What depends on a binding made with `bind` is
notified only when its own part has a different value. Moving the slider above
rebuilds the slider and leaves the toggle alone.

To profit from this, do not rebuild a large view for every change of the state
it only hands on. `#[derive(View)]` subscribes to every `State` and `Binding`
field, except for the ones marked `#[view(untracked)]`:

```rust
#[derive(View, Clone)]
#[view(body = content)]
struct SettingsForm {
    #[view(untracked)]
    settings: State<Settings>,
}
```

An untracked state is for making bindings. What the body reads with `get` has to
stay tracked, or the view shows an old value.

### Other kinds of bindings

| | |
| --- | --- |
| `bind(\|value\| &mut value.part)` | A part of the value. Bindings can be bound again. |
| `bind_map(get, set)` | A value computed from it, such as a percentage. |
| `bind_items(\|item\| item.id)` | One binding for each item of a `Vec`. |
| `bind_item(\|item\| item.id == id)` | The item of a `Vec` that fits, if there is one. |
| `Binding::constant(value)` | A value that ignores changes, for previews. |

A bound item is found by its key, not by its position, so it stays the same item
when the list is sorted. Once it is removed, reading gives the value it had when
it was bound, and writing does nothing:

```rust
let rows = tasks
    .bind_items(|task| task.id)
    .into_iter()
    .map(|task| TaskRow { task: task.clone() }.key(task.get().id))
    .collect::<Vec<_>>();
let list = VStack::new(rows);
```

The values have to be `Send`, and what is bound also `Clone` and `PartialEq`.

## The environment

A key names a value and says what it is where nobody sets it:

```rust
struct Accent;

impl EnvironmentKey for Accent {
    type Value = Color;

    fn default_value() -> Color {
        Color::BLUE
    }
}
```

Set it for a view and everything inside, and read it in the body of a component:

```rust
let panel = VStack::new((Badge::new("New"), Badge::new("Hot")))
    .environment::<Accent>(Color::RED);

impl Badge {
    fn content(&self) -> Text {
        Text::new(self.title.clone()).color(Accent::current())
    }
}
```

The closest surrounding view that sets the key counts. Rows of a list that are
built while scrolling see the value, and so do sheets, alerts and popovers
presented from inside. Set a value on the content of a window, not on the window.

- Read with `current()` only while a view describes its content. Event callbacks
  run outside of any view and get the default value. Read the value in the body
  and move it into the callback.
- The value is set where the view is described. To change it, keep it in a state
  that the view setting it depends on. This describes everything inside anew.
- For a model that changes often, put the `State` or a `Binding` in the
  environment instead of its value. Views that do not use it are left alone.
  A component that does has to subscribe to it, for example by passing it to a
  control or to `Text::from_state`.

## When a view comes, goes or changes

`body` only describes, and can run at any time. What has to happen once goes into
one of these:

```rust
Results::new(self.query.clone())
    .on_appear(move || model.load())
    .on_disappear(move || playing.set(false))
    .on_change_of(self.query.get(), move |_old, new| search(new))
```

- `on_appear` runs once a view has come into the window and has a size, and
  `on_disappear` when it has left, after its removal animation. Another `key` is
  another view. A view that is described again has neither come nor gone.
- The page of a tab appears each time it is chosen. If several pages are the same
  type of view, give each its own `key`, or one takes the place of the other
  without coming or going. A row of a lazy list appears a little before it can be
  seen. Closing the window lets everything in it disappear.
- `on_change_of` compares the value with the one of the last description, so the
  view around it has to depend on the state it comes from. It does not run for the
  first value. The controls have an `on_change` of their own, for what people
  change with them.
- All three run after the layout, before the frame is drawn. They can set any
  state. What needs more than drawing is shown in the next frame.
- Inner views come and go before outer ones, and there is no order among siblings.
  Do not rely on an order among several `on_change_of`. A window that closes
  because of a panic tells nobody.

Two views that change the value of each other in `on_change_of` keep the window
drawing forever.

## Disabling a part of a window

```rust
form.disabled(saving.get())
```

This disables the buttons, toggles, sliders, text fields, selects and `on_click`
actions inside: they do not react, they look disabled, and assistive technology
says so. A control is enabled only if it and everything around it is.

- What a disabled view presents, such as an alert, stays usable.
- Text views, lists, tables, tabs, menus and other event modifiers do not follow
  it yet.
- A component with input of its own can read `IsEnabled::current()`.
