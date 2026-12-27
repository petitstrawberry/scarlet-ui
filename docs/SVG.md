# SVG pictures

SVG support is a feature of its own, because it adds about 1.4 MB to an
application:

```toml
scarlet-ui = { version = "1", features = ["svg"] }
```

`SvgImage` is a picture that has been read, and `Svg` is the view that shows it:

```rust
use scarlet_ui::prelude::*;
use std::sync::LazyLock;

static LOGO: LazyLock<SvgImage> = LazyLock::new(|| {
    SvgImage::from_bytes(include_bytes!("../assets/logo.svg")).expect("a valid picture")
});

let logo = Svg::new(LOGO.clone()).frame(120.0, 80.0);
```

`SvgImage::from_path` reads a file, and both return an error for a file that is
not an SVG picture. Read a picture once and keep it, in a static as here, in a
state or in a field. Reading it again in every build also draws it again.

## Size

A picture has the size that the file gives it. A `frame` enlarges or shrinks it,
and it keeps its proportions; a frame with only a width sets the height as well.
With less room it shrinks. `fit_mode` takes the same `ImageFit` as `Image`:

- `Contain`, the default, shows all of the picture.
- `Cover` fills the view and cuts off what is too much.
- `Fill` fills the view and changes the proportions.
- `None` shows the picture at its own size.

## One color

`tint` keeps only the shapes and draws them in one color, which is useful for
symbols that follow a theme:

```rust
let symbol = Svg::new(BOAT.clone())
    .tint(ColorPalette::default().accent())
    .frame(24.0, 24.0);
```

## Drawing

A picture is drawn into as many pixels as it covers on the screen, on the thread
of the user interface. It is sharp at every size and scale of the display.
Clones of an `SvgImage` share these pixels, so a symbol in a thousand rows is
drawn once, and scrolling or moving a picture does not draw it again. A new size
does. Large pictures with blurs can take many milliseconds; give them a fixed
size where the window can be resized.

`scale_effect` enlarges the pixels that are there. Use a `frame` for a picture
that stays larger.

## Limits

- Text in a picture is left out. Convert it to paths in the drawing program.
- Embedded bitmaps are left out, and files that a picture refers to are never
  opened.
- Animations and scripts do not run.
- Pictures are read by [resvg](https://github.com/linebender/resvg), which lists
  what else it supports.
