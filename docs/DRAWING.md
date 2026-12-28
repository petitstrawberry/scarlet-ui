# Drawing shapes and lines

A render object paints with `PaintContext`. Shapes, circles and lines have
antialiased edges on every backend, also inside scaled and rotated content.

```rust
paint.fill_circle(center, 12.0, color);
paint.fill_path(points, color);              // even-odd
paint.draw_line(from, to, 1.5, color);
paint.stroke_line(chart_points, 2.0, color); // open: ends at the last point
paint.stroke_path(points, 2.0, color);       // closed if it has more than two points
paint.stroke_arc(center, 40.0, start_angle, sweep, 8.0, color);
```

- A stroke is one shape. Where a translucent one bends or crosses itself it is
  no darker than elsewhere.
- Strokes have square ends and pointed corners. Corners sharper than about 60
  degrees are round. `stroke_arc` has round ends.
- Angles are in radians, clockwise from the right. A sweep of a full turn or
  more is a ring.
- Paths and lines with only horizontal and vertical edges stay sharp on the GPU
  and are not blurred across two pixels, unless they are inside a transform.
- Strokes are at least one logical pixel wide on the GPU.

## Cost

Circles, rounded rectangles and their strokes are cached by size, so moving one
costs little. The outline of a free path is worked out again when the path
changes. Its cost grows with the number of points and with how often edges
cross or overlap. For a chart of thousands of points, pass about one point for
each pixel of its width; more cannot be seen.
