# Accessibility

ScarletUI describes every window to the screen reader and other assistive
technology of the operating system, and carries out what they ask for. The
standard controls need no extra code.

| Platform | Through | State |
| --- | --- | --- |
| Linux, BSD (winit) | AT-SPI | Checked with an AT-SPI client under X11 |
| macOS (winit) | NSAccessibility | Compiles; not yet tried with VoiceOver |
| Windows (winit) | UI Automation | Compiles; not yet tried with Narrator or NVDA |
| Scarlet OS (SWS), web | – | Not connected; the tree below is available |

The connection is the `accessibility` feature of `scarlet-ui-platform-winit`,
which `platform-winit` turns on. It uses [AccessKit](https://accesskit.dev).
Nothing is collected until something starts to read the window, so an
application pays nothing for it otherwise. While it is read, only the nodes that
changed are sent.

## What is described

Text and headings, buttons, toggles, sliders, progress, gauges, badges, text fields and text
views with their selection, selects and their options, lists and tables with the position
of each row, tabs, navigation, menus, scroll views, terminals, and the title bar
buttons that ScarletUI draws. `TextStyle::Title` and `TextStyle::Headline` are
headings; `Text::heading_level` sets another level.

A view with `on_click` is one button named by the text inside it. When it
contains controls, these stay separate and the view becomes a group that can be
activated. A view with a context menu offers to open it.

## Describing your own views

Toggles, sliders and pictures have no text of their own, so name them:

```rust
use scarlet_ui_core::prelude::*;

# fn example(wifi: State<bool>, rating: State<i32>) -> impl View {
VStack::new((
    Toggle::new(wifi).accessibility_label("Wi-Fi"),
    // One stop that reads "Storage, 12 GB free".
    HStack::new((Text::new("Storage"), Text::new("12 GB free")))
        .accessibility_element(AccessibilityChildren::Combine),
    // A drawing that behaves like a slider.
    Rectangle::new()
        .frame(120.0, 24.0)
        .accessibility_label("Rating")
        .accessibility_value(format!("{} of 5 stars", rating.get()))
        .accessibility_adjustable(move |up| {
            let next = rating.get() + if up { 1 } else { -1 };
            rating.set(next.clamp(0, 5));
        }),
    Text::new("• • •").accessibility_hidden(true),
))
# }
```

| Modifier | Effect |
| --- | --- |
| `accessibility_label`, `_value`, `_hint` | What it is, what it shows, what using it does |
| `accessibility_hidden` | Leave a decoration out |
| `accessibility_role`, `_heading`, `_selected` | What kind of thing it is, and its state |
| `accessibility_live` | Announce changes without moving focus |
| `accessibility_element` | `Combine`, `Contain` or `Ignore` what is inside |
| `accessibility_action`, `_adjustable` | Offer activation, or increment and decrement |

A modifier describes the one node inside it, or a group when there are several.
`Combine` around text and a single control gives the control that text as its
name.

## Custom render objects

Implement `ElementRenderObject::accessibility` to describe what the object draws.
`AccessibilityPart` describes pieces that are drawn without elements of their
own, in local coordinates. `perform_accessibility_action` receives the part and
the action. Only actions listed in `AccessibilityProperties::actions` arrive,
and none while the node is disabled.

## Testing and other platforms

`RenderingPipeline::accessibility_tree` returns the tree of a window, and
`perform_accessibility_action` acts on one of its nodes. Both work without a
platform, so tests can find controls by role and name.

A platform backend connects through three `PlatformWindow` methods, which do
nothing by default: `accessibility_active`, `sync_accessibility` and
`poll_accessibility_action`.

## Limits

- An open context menu is the only content of its window, since it takes all
  input.
- Rows of a virtual list exist only near the visible range. Their position and
  the total number are stated, and scrolling brings in the others.
- The positions of single characters on the screen are not exposed, so a
  magnifier cannot follow the caret within a text field.
- A [gesture](GESTURES.md) offers no action to a screen reader. Offer what it
  does in another way as well, such as a button or a menu command.
- AT-SPI has no value in words. On Linux it is read as part of the name.
- On Wayland a window does not know its position, so bounds are relative to it.
