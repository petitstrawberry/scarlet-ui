# Preferences and anchors

Values usually go down the tree: a view gives them to the views inside it, or an
[environment](STATE_AND_ENVIRONMENT.md) does. A preference goes the other way. A
view gives a value, and views around it read it. The value is mostly a place:
the marker behind the chosen tab, a panel at a row, a line between two boxes.

## A marker behind the chosen view

This shows how anchors work. To choose one of several views, use
[`selection_mark`](CUSTOM_CONTROLS.md#a-choice-with-your-own-views), which has such a
marker and takes the input as well.

A key names the value and tells how several of them become one:

```rust
use scarlet_ui::prelude::*;
use std::time::Duration;

/// Where the chosen word is.
struct Chosen;

impl PreferenceKey for Chosen {
    type Value = Option<Rect>;

    fn default_value() -> Option<Rect> {
        None
    }

    fn reduce(chosen: &mut Option<Rect>, next: Option<Rect>) {
        *chosen = next.or(*chosen);
    }
}

fn words(chosen: usize) -> impl View + Clone {
    let words = ["Day", "Month", "Whole year"].into_iter().enumerate();
    let words = words.map(|(index, word)| {
        Text::new(word)
            .padding(8.0)
            .anchor_preference::<Chosen>(Anchor::bounds(), move |rect| {
                (index == chosen).then_some(rect)
            })
    });
    HStack::new(words.collect::<Vec<_>>())
        .background_preference::<Chosen, _>(move |place, _| {
            let place = place.unwrap_or_default();
            Rectangle::new()
                .fill(SystemColor::Primary.with_opacity(0.2))
                .corner_radius(8.0)
                .frame(place.size.width, place.size.height)
                .offset(place.left(), place.top())
                .animation(Animation::ease_out(Duration::from_millis(200)), chosen)
        })
}

let picker = words(1);
```

- `anchor_preference::<Key>(anchor, value)` makes a value from where the view is.
  The rectangle is in the coordinates of the view that reads it. `Anchor::bounds()`
  is the whole view, and `Anchor::rect(|size| ..)` a part of it. There are also
  [places in a text](#the-caret-and-places-in-a-text).
- `background_preference::<Key, _>(content)` shows a view below the one it is
  called on, and `overlay_preference` one above. `content` gets the value and a
  `GeometryProxy` with the size and safe area of that view. An empty `Option`
  shows nothing.
- The marker above glides since its `frame` and `offset` change with `chosen` in
  an [animation scope](ANIMATIONS.md). Without one it is at the new place at once.

What is shown is in the right place in every frame, also in the first one, while
the content scrolls, and in each step of an animation. A `State` that you set
from a layout would be one frame late.

## The caret and places in a text

`Anchor::caret()` is the caret of the text input that has the focus, and
`Anchor::text(bytes)` a part of a text. Both work on the text itself and on a view
around it, such as a field with a frame. This shows a suggestion below the caret:

```rust
use scarlet_ui::prelude::*;

struct Caret;

impl PreferenceKey for Caret {
    type Value = Option<Rect>;

    fn default_value() -> Option<Rect> {
        None
    }

    fn reduce(caret: &mut Option<Rect>, next: Option<Rect>) {
        *caret = caret.or(next);
    }
}

let text = State::new(String::new());
let field = TextField::new(text)
    .frame_width(240.0)
    .anchor_preference::<Caret>(Anchor::caret(), Some)
    .overlay_preference::<Caret, _>(|caret, _| {
        caret.map(|caret| Text::new("println!").offset(caret.left(), caret.bottom()))
    });
```

- Nothing is given while no text input in the view has the focus, or if there is
  no text in it. The reader then gets the default value.
- A range of bytes is one in the text that you wrote or bound, also where it is
  shown with an ellipsis or as dots. `Anchor::text` takes the first text in the view.
- A range on several lines gives one rectangle around all of them. Give one
  anchor for each word to mark them one by one.
- The place can be outside of the view if the text is scrolled. Compare it with
  the size in the `GeometryProxy` before you show something there.

## Values without a place

`preference::<Key>(value)` gives any value. `on_preference_change` runs an action
with it, at first and whenever it is different:

```rust
use scarlet_ui::prelude::*;

struct PageTitle;

impl PreferenceKey for PageTitle {
    type Value = String;

    fn default_value() -> String {
        String::from("Untitled")
    }

    fn reduce(title: &mut String, next: String) {
        *title = next;
    }
}

let title = State::new(String::new());
let page = Text::new("Dear reader").preference::<PageTitle>(String::from("Letter"));
let window = VStack::new((Text::from_state(title.clone()), page))
    .on_preference_change::<PageTitle>(move |new| title.set(new.clone()));
```

The action runs after the layout. A `State` that it sets shows in the next frame.
Do not set one that changes the value again, or there will be no end to it.

## Several values

`reduce` adds the values in the order in which the views are written. A list of
all is as easy as one of them:

```rust
use scarlet_ui::prelude::*;

/// The boxes of a diagram, with their numbers.
struct Boxes;

impl PreferenceKey for Boxes {
    type Value = Vec<(u32, Rect)>;

    fn default_value() -> Self::Value {
        Vec::new()
    }

    fn reduce(all: &mut Self::Value, next: Self::Value) {
        all.extend(next);
    }
}

fn node(id: u32, name: &str) -> impl View + Clone + use<> {
    Text::new(name)
        .padding(10.0)
        .border_rounded(SystemColor::Border, 1.0, 6.0)
        .anchor_preference::<Boxes>(Anchor::bounds(), move |rect| vec![(id, rect)])
}

let diagram = HStack::new((node(1, "Source"), node(2, "Result")))
    .spacing(60.0)
    .background_preference::<Boxes, _>(|boxes, _| {
        Drawing::of(boxes.clone(), |ctx, _, boxes| {
            for pair in boxes.windows(2) {
                let (from, to) = (pair[0].1, pair[1].1);
                let middle = |rect: Rect| rect.top() + rect.size.height / 2.0;
                ctx.draw_line(
                    Point::new(from.right(), middle(from)),
                    Point::new(to.left(), middle(to)),
                    1.0,
                    ColorPalette::current().border(),
                );
            }
        })
    });
```

- `preference` takes the place of what views inside it give. `anchor_preference`
  is added to that, and comes first.
- `default_value` is what a reader gets where no view gives a value. It is not an
  argument of `reduce`.
- A row that a lazy list has not made, or a view that is leaving, gives nothing.
- Each reader takes the values inside the view that it is called on. It does not
  get what its own overlay gives. A reader further out gets both.
- Values do not leave a sheet or a popover.

## Rules

- The closures and the functions of the key run in every frame in which something
  moves, so keep them short, and give them no effects. In particular they must
  not set a `State`.
- The closure that shows a view is run for another value, another size, and
  whenever the view is described again. It is not run when a `State` that it
  reads changes. Read that where you describe the view, as `chosen` above, or
  show a view that listens to it.
- What is shown is offered the size of the view and is at its top left. It does
  not change that size, is not clipped, and has the environment of the place where
  it is written. Use `offset` for a view, and a [`Layout`](LAYOUT.md#layouts-of-your-own)
  for one that has to stay within the edges.
- An overlay takes input where its own views do. A stack does that with all of its
  bounds, a `Layout` only with its children. Use `background_preference` for a
  marker behind something that can be clicked.
- For a turned view, the rectangle is the one around it.
- `anchor_preference` tells where the view it is called on is. Call it before
  `offset`, `scale_effect` or `rotation_effect` on the same view, or it tells the
  place without them.
- Put a `transition` outside of the reader, so that what is shown fades or slides
  with the content. One inside of it moves only the content.

## What it costs

A window in which nothing reads preferences does nothing for them, however many
views give values. With a reader, each frame in which something changed looks at
the branches with readers and values, and compares the value with the last one.
While the value changes, its overlay is described and laid out in each frame, so
keep it small. Views around it and its content are not laid out for that. While
nothing changes, nothing runs.

In a long list, give values from the rows that matter instead of all of them.
