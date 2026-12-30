# Layout

A view is offered room by the view around it, chooses its size, and is placed
there. Modifiers such as `frame`, `padding` and `alignment` change the offer or
the place.

## Proportions

`aspect_ratio` gives a view a ratio of width to height:

```rust
use scarlet_ui::prelude::*;

// 320 by 180.
let screen = Rectangle::new()
    .aspect_ratio(16.0 / 9.0, ContentMode::Fit)
    .frame_width(320.0);
```

`ContentMode::Fit` makes the view as large as fits in the room, and
`ContentMode::Fill` as small as covers it. A `frame` with both sides has to be
taken whole; the view is in the middle of it, whatever the alignment of the
frame. Where only one side of the room is limited, such as the width in a
vertical `ScrollView`, the other follows from it in both modes.

With `Fill`, the view extends past the room in one direction. Clip it where that
must not show:

```rust
let tile = map
    .aspect_ratio(2.0, ContentMode::Fill)
    .frame(120.0, 120.0)
    .clip();
```

`None` in place of the number keeps the proportions of the size that the view
chooses by itself. The view is then measured first, so give the number where it
is known. An image that is still being read does not have its proportions yet.

In a stack, the view is as large as its ratio allows in the room of the stack,
also if its content fills all the room it gets. Give it a `frame` where others
need a part of that room.

The view is told to take exactly the size that results. One that cannot, such as
a text or a view with a `frame` of its own, is in the middle of it. A change of
the ratio is not animated; a change of the `frame` around it is.

For the picture within an `Image`, `fit_mode` is enough; see [Images](IMAGES.md#size).
