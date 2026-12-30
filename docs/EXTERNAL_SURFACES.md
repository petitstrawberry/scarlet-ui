# Images of other graphics APIs

`ExternalGpuSurface` shows an image that something else has drawn on the graphics
processor, such as a video decoder or a 3D engine. The image is not copied. It is
an ordinary view: it scrolls, it is cut off by rounded corners, and menus and
glass can be above it.

```rust
let video = ExternalGpuSurface::from_state(640.0, 360.0, texture.clone())
    .resizable()
    .placeholder(Color::BLACK);
```

`texture` is a `State<Arc<SgfxTexture>>`. Set it when the next image is finished.
`ExternalGpuSurface::new` takes one texture that stays the same.

## Where it works

| Platform | Shows |
|---|---|
| Scarlet OS | the image |
| Native windows and browsers | the placeholder |

The view exists on every platform, so shared code needs no conditions. Where the
platform cannot bring in the image, the view fills its place with the color given
to `placeholder`, and the rest of the window is drawn as usual. A draw of an
`SgfxCanvas` with such a texture is left out, and its other draws are kept.

On Scarlet OS the texture comes from `shared_bgra8_texture` or
`shared_nv12_texture`. An image that should work there but cannot be brought in
is an error of the frame and not a placeholder.

## Size

The view is as large as the size it was made with, and shrinks if there is less
room. It grows back with its room.

With `resizable` it takes all the room it is offered, in a stack what the other
views leave, and the image is scaled to it. On an axis without a limit the given
size counts. In a `ScrollView` it is at least that large along the scrolled axis
and fills the visible area if there is more, as described in
[Scrolling](SCROLLING.md). The proportions of the image are not kept; give the
view a `frame` of the right proportions if they matter.
