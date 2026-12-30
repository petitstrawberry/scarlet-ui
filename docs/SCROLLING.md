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

## Many rows

A stack lays out and keeps all of its rows. For hundreds of them or more, use
`ListView`, `GridView` or `LazyVStack`, which build only the visible ones; see
[Lists and grids](LISTS.md).
