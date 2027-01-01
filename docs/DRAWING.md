# Drawing shapes and lines

`Drawing` is a view that you draw yourself, with shapes, lines, text and images:

```rust
use scarlet_ui_core::prelude::*;

/// A part of a whole as a ring that is open at the bottom.
fn ring(part: &State<f32>) -> impl View + Clone + use<> {
    let shown = part.clone();
    Drawing::new(move |ctx, size| {
        let palette = ColorPalette::current();
        let center = Point::new(size.width / 2.0, size.height / 2.0);
        let radius = size.width.min(size.height) / 2.0 - 4.0;
        let (start, sweep) = (135.0_f32.to_radians(), 270.0_f32.to_radians());
        ctx.stroke_arc(center, radius, start, sweep, 8.0, palette.border());
        let sweep = sweep * shown.get();
        ctx.stroke_arc(center, radius, start, sweep, 8.0, palette.primary());
    })
    .redraw_on(part)
    .frame(64.0, 64.0)
    .accessibility_label("Used space")
}
```

The closure gets a `PaintContext` and the size of the view, in logical pixels
with the origin in the upper left corner. It draws and does nothing else: it may
run more than once, or not at all. Do not set a state in it.

## Size

A `Drawing` takes all the space it is offered. Where there is no limit, as along
a `ScrollView`, it is 100 by 100, or what `ideal_size(width, height)` says. Give
it a `frame` for a size of its own.

It is not clipped. If it draws beyond its bounds, for example a shadow, say how
far with `paint_outsets`. What is farther out can be cut off or stay on the
screen.

## When it is drawn again

The commands are kept, so scrolling or moving the view does not run the closure.
It runs again when the size or the [colors](COLORS.md) around the view change,
and in these cases:

| | Drawn again |
| --- | --- |
| `Drawing::new(draw)` | Whenever the view around it is described again |
| `Drawing::of(value, draw)` | Only if `value` is different then |
| `.redraw_on(&state)` | Also when the state changes, without describing or laying out anything |

Reading a state in the closure is not enough to follow it; name it with
`redraw_on`. This is the way for what changes often, such as a level meter or
what follows an animation.

With `of`, everything that is drawn has to be in the value or in a state given to
`redraw_on`. A change of anything else that the closure captures is not seen:

```rust
use scarlet_ui_core::prelude::*;

/// Values from 0 to 1 as a line.
fn chart(values: Vec<f32>) -> impl View + Clone {
    Drawing::of(values, |ctx, size, values| {
        let palette = ColorPalette::current();
        for quarter in 0..=4 {
            let y = size.height * quarter as f32 / 4.0;
            let end = Point::new(size.width, y);
            ctx.draw_line(Point::new(0.0, y), end, 1.0, palette.divider());
        }
        let step = size.width / (values.len().max(2) - 1) as f32;
        let place = |(index, value): (usize, &f32)| {
            Point::new(step * index as f32, size.height * (1.0 - value))
        };
        let line: Vec<_> = values.iter().enumerate().map(place).collect();
        ctx.stroke_line(line, 2.0, palette.primary());
    })
    .frame(140.0, 64.0)
    .accessibility_label("Load of the last hour")
}
```

## Accessibility

A drawing is a picture without a name, which screen readers pass over. Give it one
with [`accessibility_label`](ACCESSIBILITY.md) if it says something that is not
also there as text.

## Shapes and strokes

Shapes, circles and lines have antialiased edges on every backend, also inside
scaled and rotated content. `ctx` is the `PaintContext`, in a `Drawing` or in the
`paint` of a render object:

```rust
ctx.fill_circle(center, 12.0, color);
ctx.fill_path(points, color);              // even-odd
ctx.draw_line(from, to, 1.5, color);
ctx.stroke_line(chart_points, 2.0, color); // open: ends at the last point
ctx.stroke_path(points, 2.0, color);       // closed if it has more than two points
ctx.stroke_arc(center, 40.0, start_angle, sweep, 8.0, color);
```

- A path is a list of points, or a shape of `scarlet_ui::drawing::Path`:
  `rect`, `rounded_rect`, `circle` or `triangle`.
- A stroke is one shape. Where a translucent one bends or crosses itself it is
  no darker than elsewhere.
- Strokes have square ends and pointed corners. Corners sharper than about 60
  degrees are round. `stroke_arc` has round ends.
- Angles are in radians, clockwise from the right. A sweep of a full turn or
  more is a ring.
- Paths and lines with only horizontal and vertical edges stay sharp on the GPU
  and are not blurred across two pixels, unless they are inside a transform.
- Strokes are at least one logical pixel wide on the GPU.
- `push_clip` limits what follows to a rectangle until `pop_clip`. Clips and an
  opacity that a `Drawing` leaves behind end with it.
- `set_opacity` applies to what follows, on top of the opacity around the view.
  A `Drawing` that uses it is drawn as if inside a transform. For single shapes,
  a color `with_opacity` costs less.
- A `Drawing` cannot blur what is behind it. Use a `Surface` with
  [glass](GLASS_MATERIAL.md). Renderer extensions (`draw_extension`) need a render
  object of your own as well, which declares them.

For pixels that you compute yourself, use `CanvasView`.

## Cost

Circles, rounded rectangles and their strokes are cached by size, so moving one
costs little. The outline of a free path is worked out again when the path
changes. Its cost grows with the number of points and with how often edges
cross or overlap. For a chart of thousands of points, pass about one point for
each pixel of its width; more cannot be seen.
