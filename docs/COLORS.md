# Colors

Views take their colors from a `ColorPalette`. There is a light and a dark one,
and an application can use its own. Everything is light unless something says
otherwise.

## Light and dark

```rust
Window::new("Notes", content).color_scheme(ColorScheme::Dark)
```

This changes the window, its title bar and everything in it. To switch while the
window is open, pass a value from a state that the application or component
making the window depends on.

`ViewExt::color_scheme` does the same for a part of a window:

```rust
sidebar.color_scheme(ColorScheme::Dark)
```

Sheets, alerts, popovers, context menus, tooltips and drag previews look like the
view they come from. The view itself gets no background; add one with
`.background(SystemColor::Background)`.

Menu bars of the operating system keep its look. The one drawn in a browser has
the colors of the window.

## The scheme of the system

A window is light until it asks for the scheme of the operating system or browser:

```rust
Window::new("Notes", content).follow_system_color_scheme()
```

It then switches with the system while it is open, the title bar and glass
included. Where the platform does not tell, it is light.
[Platform Guide](PLATFORM_GUIDE.md#settings-of-the-user) lists those that do.

- With `palettes(light, dark)`, the window uses your colors for both schemes.
- `color_scheme` and `palette` choose a scheme themselves. Of the three, the one
  called last counts, so an application can offer a choice:

```rust
let window = Window::new("Notes", content);
match self.appearance.get() {
    Appearance::Light => window.color_scheme(ColorScheme::Light),
    Appearance::Dark => window.color_scheme(ColorScheme::Dark),
    Appearance::System => window.follow_system_color_scheme(),
}
```

`SystemPreferences::current().color_scheme` tells what the system uses, also in a
window that does not follow it. `ColorScheme::current()` is what a view is shown
in, and usually the one to ask.

In a browser, the page around the canvas is yours. Set its background and the
color of the browser's own bars in HTML and CSS:

```html
<meta name="theme-color" content="#ffffff" media="(prefers-color-scheme: light)">
<meta name="theme-color" content="#1c1c1e" media="(prefers-color-scheme: dark)">
```

If the application chooses the scheme itself, follow the canvas instead. It has
the attribute `data-color-scheme`, which is `light` or `dark`:

```css
body { background: #ffffff }
:root:has(canvas[data-color-scheme=dark]) body { background: #292929 }
```

## Colors that adapt

Wherever a view takes a color, it takes one of these:

| Color | What it is |
| --- | --- |
| `Color::rgb(0, 90, 160)` | The same everywhere |
| `SystemColor::TextSecondary` | What the palette has for this purpose |
| `SystemColor::Blue.with_opacity(0.2)` | The same with an opacity |
| `AdaptiveColor::new(light, dark)` | One of two own colors |

```rust
Text::new("Saved a minute ago").color(SystemColor::TextSecondary);
Rectangle::new().fill(SystemColor::Blue);
```

They are looked up where the view is shown, not where it is made, so a view can
be made anywhere.

## Own palettes

Start from one of the two and change what differs:

```rust
let midnight = ColorPalette::dark()
    .with(SystemColor::WindowBackground, Color::rgb(12, 16, 32))
    .with(SystemColor::Surface, Color::rgb(24, 30, 54))
    .with(SystemColor::Text, Color::rgb(240, 235, 220));

Window::new("Notes", content).palette(midnight)
```

- `palette` also selects the scheme that the palette was made from.
- `palettes(light, dark)` sets both and leaves the choice to `color_scheme`.
- `tint(color)` changes only `SystemColor::Primary`, which marks selections,
  values and the focus. It stays when the scheme or the palette changes.

All of them exist on `Window` and on every view, and work on what is around
them. As with other modifiers, the one called last is the outermost on a view.
On a `Window`, whose modifiers change the window itself, the last one wins.

## Reading colors

`ColorPalette::current()` and `ColorScheme::current()` give those of the view
that is being described or drawn. Use them in the body of a component, in the
builder of a list row or a tab, and in `RenderObject::paint`:

```rust
fn content(&self) -> impl View + Clone {
    let palette = ColorPalette::current();
    Chart::new(self.values.clone()).line_color(palette.primary())
}
```

- A plain `Color` that was read this way does not adapt by itself. It is right
  for the component that read it, not for a part inside it with another scheme.
- The same goes for `GlassMaterial::regular()` and the other materials, and for
  `TabStyle::default()`: when called by an application they have the colors of
  the component calling them. Views without a material of their own follow.
- Event callbacks run outside of any view and get the light palette.
- `ColorPalette::default()` is always the light palette.

A row that is made while scrolling and a view with a custom `RenderObject` are
drawn anew when the colors around them change.
