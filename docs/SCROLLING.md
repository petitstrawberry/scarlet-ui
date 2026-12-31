# Scrolling

`ScrollView` scrolls content that does not fit. The content needs no size:

```rust
use scarlet_ui::{prelude::*, vstack};

ScrollView::new(
    vstack![
        Text::new("Terms").text_style(TextStyle::Headline),
        Text::new(terms).line_limit(None),
    ]
    .padding(16.0),
)
```

It scrolls vertically; `.horizontal()` and `.both_axes()` choose other axes.
Along a scrolled axis the content is as large as it needs to be, and follows
later changes, such as rows that are added. Across, it has the size of the
viewport, so a text wraps at its width.

## Views that fill space

The content fills at least the viewport. While everything fits, a `Spacer`
pushes what follows it to the edge, and a `ListView` or a `TextView` directly in
the scrolled stack takes the rest of the viewport. Once the content is larger, there is
no space left to share: spacers collapse, and a list gets no height. Give a list
or an editor within scrolled content a height with `.frame_height(…)`.

A `Spacer` takes only what the others leave, so next to a list or an editor it
has no length. See [Sharing space in stacks](APPLICATION_GUIDE.md#sharing-space-in-stacks).

A shape such as `Rectangle` or a `Canvas` in a stack also needs a `.frame(…)`,
because it has no size of its own. As the background of the content, in a
`ZStack` or with `.background(…)`, it covers all of it.

## A given size

`.content_size(width, height)` fixes the size of the content instead, for
surfaces such as a timeline or a map. It does not follow what is in the content.
Zero on an axis stands for the size of the viewport.

## Refreshing

`.refreshable(refreshing, load)` lets people pull the content down from its top to
load it again; see [Lists and grids](LISTS.md#refreshing).

## Gestures

A touchpad gesture belongs to the innermost view that can move in its direction,
until it ends. One that begins over a list at its end moves the page around it,
and so does one over a `TextView` that shows all of its text. A gesture that is
a little diagonal still scrolls, and a view keeps it when it goes past the end.

The offset keeps the fractions that a slow gesture has. The content itself is
shown on whole pixels of the output.

## Notches of a wheel

A mouse wheel that turns in notches says at once how far to go. The content glides
there: a part of the way is in the first frame, most of it is behind after 100 ms,
and after 200 ms it stands. `ScrollView::offset` is where it goes from the first
moment on, so quick notches add up to the same distance as without gliding, and a
nested view passes the wheel on at the same point. A notch the other way turns the
content around at once. Page keys and scrolling by the program go to their place at
once, as before. A press of a button or a finger stops the content where it is, so
that what was pressed stays below the pointer.

One notch is 60 pixels, in a `TextView` as in a `ScrollView`. Finer wheels report
parts of a notch, which add up to the same distance. A `Select` moves by the rows
that fit into it, and a column of a time goes on by one value. How far a notch goes
is not always up to ScarletUI:

- In a browser, the browser says it. If it counts in lines, each is 20 pixels.
- macOS turns the notches of a plain mouse into anything from 0.1 to more than 10
  lines, by how quick they are. Each is one notch here at least, and one of 10 lines
  is three.
- X11 and Windows do not tell touchpads from wheels. There, a touchpad moves the
  content by 60 pixels for what the system calls a line.

`.wheel_sensitivity(…)` multiplies the distances of all devices, touchpads and
browsers included.

What gives fine distances itself is never eased:

| Device | Moves the content |
| --- | --- |
| Touchpads, touch, wheels without notches | By exactly each distance |
| A wheel that turns by whole notches | Gliding |
| A mouse that the system or the browser eases itself | By exactly each distance |
| Anything in doubt | By exactly each distance |

A browser does not say which device it was. An event in pixels counts as a notch if
`wheelDelta` is a multiple of 120 on one axis only, the distance is not a third of
it, which is how touchpads and eased wheels report, and it is not a very small one.
One other event makes the whole gesture a touchpad's, until there is a pause.

If the system asks for less motion, the content jumps by each notch. The numbers for
the feel are constants at the beginning of `scarlet-scroll-motion`: `GLIDE_TIME`,
`GLIDE_HEAD_START`, `GLIDE_POWER` and `GLIDE_TURN`. An own platform sends
`ScrollSource::Wheel` with 60 pixels for a notch, and `ScrollSource::Notches` for
notches that the system gives in pixels.

A `TextView` that scrolls its own text still jumps by each notch.

## Many rows

A stack lays out and keeps all of its rows. For hundreds of them or more, use
`ListView`, `GridView` or `LazyVStack`, which build only the visible ones; see
[Lists and grids](LISTS.md).
