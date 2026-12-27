# Images

`Image` shows JPEG, PNG and SVG pictures. It looks at the content of a file, not
at its name, to find out which it is:

```rust
use scarlet_ui::prelude::*;
use std::sync::LazyLock;

static LOGO: LazyLock<Image> =
    LazyLock::new(|| Image::from_bytes(include_bytes!("../assets/logo.svg")));

let logo = LOGO.clone().frame(120.0, 80.0);
let photo = Image::from_path("photo.jpg");
```

Read a picture once and keep the `Image`, in a static as here, in a state or in
a field. Clones share the picture and everything prepared for drawing it. Reading
it in every build also decodes and draws it again.

What cannot be read is shown as a gray placeholder. `Image::try_from_bytes` and
`Image::try_from_path` return the error instead.

SVG support is a feature of its own, because it adds about 1.4 MB to an
application. Without it, an SVG picture cannot be read:

```toml
scarlet-ui = { version = "1", features = ["svg"] }
```

## Size

A picture has the size that the file gives it, and shrinks if there is less room.
`fit_mode` decides how it fills a view of other proportions:

- `Contain`, the default, shows all of the picture.
- `Cover` fills the view and cuts off what is too much.
- `Fill` fills the view and changes the proportions.
- `None` shows the picture at its own size.

An SVG picture is sharp at every size, so it also grows into a larger `frame`,
and a frame with only a width sets its height as well.

## One color

`tint` keeps only the shapes and draws them in one color, which is useful for
symbols that follow a theme. It works for SVG and for PNG pictures with a
transparent background:

```rust
let symbol = LOGO
    .clone()
    .tint(ColorPalette::default().accent())
    .frame(24.0, 24.0);
```

## Drawing

JPEG and PNG pictures are scaled by the graphics processor. For less than half
their size, they are first averaged to a half, a quarter and so on, so that
edges stay smooth and little memory is used on the graphics processor. This is
done once for each picture.

An SVG picture is drawn into as many pixels as it covers on the screen, on the
thread of the user interface. A symbol in a thousand rows is drawn once, and
scrolling or moving a picture does not draw it again. A new size does. Large
pictures with blurs can take many milliseconds; give them a fixed size where the
window can be resized.

`scale_effect` enlarges the pixels that are there. Use a `frame` for an SVG
picture that stays larger.

## Limits

- PNG pictures are shown with 8 bits for each channel. Color profiles are not
  applied, and of an animation only the first picture is shown.
- Text in an SVG picture is left out. Convert it to paths in the drawing program.
- Bitmaps embedded in an SVG picture are left out, and files that it refers to
  are never opened.
- Animations and scripts in an SVG picture do not run.
- SVG pictures are read by [resvg](https://github.com/linebender/resvg), which
  lists what else it supports.
