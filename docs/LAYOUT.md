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

## Clipping to a shape

`clip` cuts a view off at its bounds, `clip_radius` rounds the corners, and
`clip_shape` takes a shape:

```rust
use scarlet_ui::prelude::*;

let avatar = photo.frame(48.0, 48.0).clip_shape(Circle);
let tag = label.padding(6.0).background(SystemColor::Accent).clip_shape(Capsule);
```

- `Circle` is the largest circle in the middle of the view.
- `Capsule` is the whole view with half circles at both ends.
- `RoundedRectangle::new(radius)` is the same as `clip_radius(radius)`.

The view keeps its size and its place. What is cut off is not seen, and clicks,
touches and hover there go to what is behind. A clip can be inside another one,
scrolled, scaled and turned. It follows a size that is animated. Another shape
applies at once. Shadows and glass inside are cut as well, so put a shadow around
the clip and not into it.

A finger that goes down inside, slides into a corner and is lifted there still taps,
as long as it stays within the bounds.

For another place or size, implement `Shape` for a small value and return an
`Outline`, as in the documentation of `Shape`. An outline is a rectangle with four
equal corners for now. Ellipses, corners of different radii and free paths are not
there yet: they need more than the renderers can cut out exactly today. They can
be added later without a change to the shapes that you write now.

## Layouts of your own

Stacks, `FlowStack` and grids arrange most things. For another arrangement,
implement `Layout` for a small value that holds its parameters, and give it
children:

```rust
use scarlet_ui::prelude::*;
use std::f32::consts::{FRAC_PI_2, TAU};

/// Items on a circle, each as large as it likes to be.
#[derive(Clone, PartialEq)]
struct Ring {
    radius: f32,
}

/// Where an item is, clockwise from the right.
struct Angle;

impl LayoutValueKey for Angle {
    type Value = Option<f32>;

    fn default_value() -> Option<f32> {
        None
    }
}

impl Layout for Ring {
    /// The size of the largest item.
    type Cache = Size;

    fn size(
        &self,
        proposal: LayoutConstraints,
        children: &mut LayoutChildren<'_>,
        largest: &mut Size,
    ) -> Size {
        let offer = LayoutConstraints::loose(proposal.max_width, proposal.max_height);
        for mut child in children.iter_mut() {
            let size = child.measure(offer);
            largest.width = largest.width.max(size.width);
            largest.height = largest.height.max(size.height);
        }
        let across = 2.0 * self.radius;
        Size::new(across + largest.width, across + largest.height)
    }

    fn place(&self, bounds: Rect, children: &mut LayoutChildren<'_>, _: &mut Size) {
        let count = children.len() as f32;
        for (index, mut child) in children.iter_mut().enumerate() {
            let angle = child
                .value::<Angle>()
                .unwrap_or(index as f32 / count * TAU);
            let size = child.size();
            child.place(Point::new(
                (bounds.size.width - size.width) / 2.0 + angle.cos() * self.radius,
                (bounds.size.height - size.height) / 2.0 + angle.sin() * self.radius,
            ));
        }
    }

    fn is_same_as(&self, other: &Self) -> bool {
        self == other
    }
}

let clock = Ring { radius: 60.0 }.children((
    Text::new("12").layout_value::<Angle>(Some(-FRAC_PI_2)),
    Text::new("3").layout_value::<Angle>(Some(0.0)),
    Text::new("6").layout_value::<Angle>(Some(FRAC_PI_2)),
));
```

`size` asks each child what it takes of an offer and chooses the size of the
whole. `place` puts the children into it. The cache carries over what `size`
found; use `()` if there is nothing. It is empty before each run, unless you
override `begin` to keep its buffers.

The content is a tuple or a `Vec`, as for a stack. Items with a `.key(..)` glide
to their new places when they change their order in `with_animation`, and views
with a `.transition(..)` appear and disappear, without anything to do for it in
the layout. A changed parameter, such as another radius, applies at once.

Some rules:

- `measure` lays the child out, so measure with few different offers. A layout
  that makes two offers and is in another one like it lays its content out four
  times. The same offer again costs nothing. The child is shown as after the last
  one.
- `place_in(rect)` offers a child exactly the size of the rectangle and places it
  there. A child that you do not place is centered.
- An offer can be infinite, as in a scroll view, and it can have a minimum. What
  you choose is limited to it. An infinite size in a direction without a limit
  counts as the minimum.
- In a frame of a given size, the layout chooses its size and is aligned in the
  frame, as a stack is. Return true from `fills` for one that takes all the space
  it is offered.
- Only the children can be hit. Clicks between them go to what is below.
- `size` and `place` can run more than once in a frame or not at all, so they
  must not set a `State`. They do not see the environment. Read that where you
  describe the view, and keep it in a field.
- Children that are missing at the moment, such as an empty `Option`, are not in
  `children`, so the index of others changes with them. Give the ones that you
  look for a layout value.

A layout stays as it is while nothing changes, and so do children that get the
same offer as before. Where a child changes and keeps its size, only that child
is laid out. `is_same_as` tells whether a new description arranges children in
the same way. Without it, each description runs the layout again.

### Values of children

`.layout_value::<Key>(..)` gives a view a value for the layout around it, such as
its angle above. Modifiers around it do not hide it: in
`view.layout_value::<Angle>(a).padding(4.0)` the layout still finds it. A stack
does, as the value is then for the stack. A `GeometryReader` describes its content
only when it is laid out, so measure such a child before you ask for a value from
inside it. A layout that asks for values runs again after each layout inside its
children.

### More than a size

`child.render_object::<R>()` gives a layout what a child knows beside its size.
This one shows a marker beside the lines of an editor, as high as they are:

```rust
use scarlet_ui::prelude::*;

#[derive(Clone)]
struct Marked;

impl Layout for Marked {
    type Cache = ();

    fn size(
        &self,
        proposal: LayoutConstraints,
        _: &mut LayoutChildren<'_>,
        _: &mut (),
    ) -> Size {
        Size::new(proposal.max_width, proposal.max_height)
    }

    fn place(&self, bounds: Rect, children: &mut LayoutChildren<'_>, _: &mut ()) {
        let Size { width, height } = bounds.size;
        let Some(mut editor) = children.get(0) else {
            return;
        };
        editor.place_in(Rect::from_xywh(6.0, 0.0, width - 6.0, height));
        let lines = editor
            .render_object::<TextViewRenderObject>()
            .map_or(0.0, |text| text.text_layout().content_height);
        if let Some(mut marker) = children.get(1) {
            marker.place_in(Rect::from_xywh(0.0, 0.0, 3.0, lines.min(height)));
        }
    }

    fn fills(&self) -> (bool, bool) {
        (true, true)
    }
}

let text = State::new(StateId::new(1), String::from("One\nTwo"));
let selection = State::new(StateId::new(2), TextSelection::default());
let editor = Marked.children((
    TextView::new(text, selection),
    Rectangle::new().fill(Color::BLUE),
));
```

Such a layout runs again after each layout inside its children. That is not after
every change: a `TextView` takes another text without a layout of what is around
it. So let the view that describes the layout depend on the text as well.

If the layout changes something that a child shows and that is not a `State`,
call `child.refresh()` before you measure or place that child. It is then laid
out and drawn again, even if it gets the same offer as before.
