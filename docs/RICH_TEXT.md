# Rich text

`RichText` shows text whose parts look different, with links. For text with one
look, `Text` has `weight`, `bold`, `italic` and `monospaced`.

```rust
use scarlet_ui_core::prelude::*;

let hint = RichText::new("Press ")
    .span(TextSpan::new("Save").bold())
    .text(" to keep ")
    .span(TextSpan::new("3 changes").color(Color::RED));
```

A `TextSpan` can set its `weight`, `font_size`, `color` and `background`, and be
`bold`, `italic`, `monospaced`, `code`, `underline` or `strikethrough`. What it
does not set comes from the whole text, which has `text_style`, `font_size`,
`weight`, `color` and `tone`. Pieces of different sizes stand on one baseline.

The text wraps onto as many lines as it needs. `line_limit(Some(2))` ends it in
an ellipsis after two. `alignment` lines the lines up within the text; use a
frame to place the text within more room.

## Markdown

```rust
let text = RichText::markdown(
    "Press **Save**, or read the [manual](https://example.com/manual).",
);
```

| | |
| --- | --- |
| `**bold**`, `__bold__` | bold |
| `*italic*`, `_italic_` | slanted |
| `` `code` `` | equal widths on a tinted background |
| `~~old~~` | struck through |
| `[text](address)`, `<https://…>` | a link |
| `\*` | the character itself |

These are the inline parts only. Headings, lists and tables stay as they were
typed, and so do markers without a partner. Line breaks are kept. The text is
read each time the view is described, in time proportional to its length.

## Links

A link opens in the user's browser or mail application. `on_link` does something
else instead:

```rust
let text = RichText::markdown("Open the [settings](settings:sound).")
    .on_link(|address| show_settings(address));
```

- Tab moves to the next link, and Enter follows it. Assistive technology finds
  each link inside the text.
- `open_url` opens only `https:`, `http:` and `mailto:` addresses, also for text
  that comes from elsewhere. With `on_link`, check the address yourself before
  you use it for anything but a comparison.
- `.disabled(true)` around the text turns its links off.
- Scarlet has no service for opening addresses yet. Use `on_link` there.

## Fonts

Bold, italic and monospaced letters come from the installed faces of the default
font's family, and from the system's monospaced font. If a face is missing, the
regular letters are drawn thicker or slanted.

An application that brings its own fonts, which includes every application in a
browser, can bring those faces as well:

```rust
set_default_font_variant(
    FontVariant { weight: FontWeight::Bold, ..FontVariant::default() },
    FontStack::new(include_bytes!("Bold.ttf"))?,
);
```

Without a font for `monospaced`, code in such an application keeps the ordinary
letters. The axes of variable fonts are not used.

## Not yet

- Selecting and copying the text.
- Pictures or other views between the words.
- Text from right to left, as in the rest of the library.
