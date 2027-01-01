# Rich text

`RichText` shows text whose parts look different, with links. For text with one
look, `Text` has `weight`, `bold`, `italic`, `monospaced` and `monospaced_digits`.

```rust
use scarlet_ui_core::prelude::*;

let hint = RichText::new("Press ")
    .span(TextSpan::new("Save").bold())
    .text(" to keep ")
    .span(TextSpan::new("3 changes").color(Color::RED));
```

A `TextSpan` can set its `weight`, `font_size`, `color` and `background`, and be
`bold`, `italic`, `monospaced`, `monospaced_digits`, `code`, `underline` or
`strikethrough`. What it does not set comes from the whole text, which has `text_style`, `font_size`,
`weight`, `color` and `tone`. Pieces of different sizes stand on one baseline.

The text wraps onto as many lines as it needs. `line_limit(Some(2))` ends it in
an ellipsis after two. `alignment` lines the lines up within the text; use a
frame to place the text within more room.

## Text that changes

In most fonts a 1 is narrower than an 8, so a text gets another width when a number
in it changes, and what is beside it moves. `monospaced_digits` gives all digits the
same width and leaves the letters as they are. It uses the font's own digits for
tables if there are any. `reserve_width_for` is for the rest: the text takes at least
the width of the widest of the texts that you name.

```rust
Text::new(format!("{percent}%"))
    .monospaced_digits()
    .reserve_width_for(["100%"]);
Text::new(if is_on { "On" } else { "Off" }).reserve_width_for(["On", "Off"]);
```

The text begins at the leading edge of its room, and a frame around it still decides.
A text with nothing beside it needs neither of them.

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

These are the inline parts only. For headings, lists and tables, use a
[`MarkdownView`](#documents); here they stay as they were typed, and so do markers
without a partner. Line breaks are kept. The text is
read each time the view is described, in time proportional to its length.

## Documents

`MarkdownView` shows a whole document. It does not scroll by itself:

```rust
let notes = ScrollView::new(MarkdownView::new(text).padding(20.0));
```

| | |
| --- | --- |
| `# Title` to `######`, underlined titles | headings, also for assistive technology |
| `- item`, `1. item`, `- [x] done` | lists and tasks, inside of each other |
| `> quote`, `> [!NOTE]` | quotes and the alerts of GitHub |
| ` ```rust `, `~~~`, four spaces | code, colored for the common languages |
| `\| a \| b \|` | tables, whose cells wrap |
| `![text](file.png)` alone in a paragraph | an image |
| `[text][name]` with `[name]: address` | a link given elsewhere |
| `---` | a line |

HTML, footnotes, diagrams and formulas stay as they were typed. Lines of a
paragraph are joined, as usual in Markdown; end one in two spaces or `\` to break
it.

- Inside a `ScrollView`, a part is read when it comes near the visible region, so a
  document can be long.
- When the text changes, only the parts that differ are read and laid out again.
  It can grow while it is shown, such as the answer of a chat.
- `font_size` sets the size of ordinary text, and everything else follows it.
- `on_link` decides what a link does, as below.
- `image` says which picture an address stands for. Without it, the address is the
  path of a file, and an address in the web shows the description as a link.
- `highlight` colors code in another way.
- With `text_selection(true)` around it, people can copy from it. A selection stays
  within one paragraph.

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

## Selecting and copying

```rust
article.text_selection(true)
```

This lets the user select every `Text` and `RichText` in a view, as
`textSelection(.enabled)` does in SwiftUI. It is off by default, and
`.text_selection(false)` turns it off again for a part.

- Drag to select, double-click for a word, triple-click for a paragraph. Shift
  with a click or the arrow keys extends the selection, and Ctrl or Cmd with A
  selects all.
- Ctrl or Cmd with C copies, and so does the context menu. The copy is plain
  text. It includes what an ellipsis hides.
- A finger selects a word by resting on it.
- A selection stays within one text for now, and ends when something else gets the focus.
- Text that selects takes the press of the pointer. Do not turn this on for the
  labels of rows and other clickable things.
- In a browser, copying needs a page with a secure connection, or `localhost`.


Bold, italic and monospaced letters come from the installed faces of the default
font's family, and from the system's monospaced font. If a face is missing, the
regular letters are drawn thicker or slanted.

An application that brings its own fonts, which includes every application in a
browser, can bring those faces as well:

```rust
set_default_font_variant(
    FontVariant::new().weight(FontWeight::Bold),
    FontStack::new(include_bytes!("Bold.ttf"))?,
);
```

Without a font for `monospaced`, code in such an application keeps the ordinary
letters. The axes of variable fonts are not used.

In a browser, characters that the application's fonts do not have are drawn with
the fonts of the reader's system, so Japanese or Arabic text needs no download.
Emoji have the color of the text. A platform of your own can do the same with
`graphics::set_glyph_source`.

## Not yet

- A selection across several texts, scrolling while selecting, and handles or a
  copy button for fingers.
- Pictures or other views between the words.
- Text from right to left, as in the rest of the library.
