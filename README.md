# ScarletUI

<a href="https://ui.scarlet-os.org/try/">
  <picture>
    <source media="(prefers-reduced-motion: reduce) and (prefers-color-scheme: dark)" srcset="site/public/assets/readme/glass-dark.webp">
    <source media="(prefers-reduced-motion: reduce)" srcset="site/public/assets/readme/glass-light.webp">
    <source media="(prefers-color-scheme: dark)" srcset="site/public/assets/readme/glass-film-dark.webp">
    <img src="site/public/assets/readme/glass-film-light.webp" alt="ScarletUI in large letters with a glass lens gliding over them, above a player, a temperature dial, tabs and a question, all on glass">
  </picture>
</a>

Write desktop and web interfaces in Rust. You describe what a window shows for a
given state, and ScarletUI lays it out, draws it and keeps it up to date. It
draws the controls itself, so they look the same on macOS, Windows,
Linux, in the browser and on [Scarlet](https://github.com/petitstrawberry/Scarlet).

**[Try it in your browser](https://ui.scarlet-os.org/try/)** (needs WebGPU) ·
[Getting started](https://ui.scarlet-os.org/getting-started/) ·
[API reference](https://ui.scarlet-os.org/docs/)

The pictures on this page are not mock-ups. The one above, the overview of parts and
the tea timer are [drawn by ScarletUI from code in this
repository](crates/scarlet-ui-core/examples/readme-pictures), and the three
applications below are real ones.

## Built with ScarletUI

<a href="https://ui.scarlet-os.org/orbit/">
  <img src="site/public/assets/readme/orbit.webp" alt="ORBIT showing Saturn and its rings in 3D, with facts and gauges on a glass panel and a dock of planets">
</a>

**ORBIT** is a live 3D solar system behind panels of glass. It is one of the samples:
[open it in your browser](https://ui.scarlet-os.org/orbit/) or read [its
code](examples/orbit).

<table>
<tr>
<td width="50%" valign="top">

<a href="https://github.com/petitstrawberry/resonara">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="site/public/assets/readme/resonara-dark.webp">
    <img src="site/public/assets/readme/resonara-light.webp" alt="Resonara on macOS with five tracks, their wave forms and a mixer">
  </picture>
</a>

**[Resonara](https://github.com/petitstrawberry/resonara)** is a digital audio
workstation for macOS, Linux and Scarlet. The faders, the knobs and the timeline are
controls of its own.

</td>
<td width="50%" valign="top">

<a href="https://github.com/petitstrawberry/kureha-code">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="site/public/assets/readme/kureha-code-dark.webp">
    <img src="site/public/assets/readme/kureha-code-light.webp" alt="Kureha Code with its file tree, a Rust file and a Markdown preview side by side">
  </picture>
</a>

**[Kureha Code](https://github.com/petitstrawberry/kureha-code)** is a code editor with
split editors, language servers, Git, a terminal and extensions. It can be
[downloaded](https://github.com/petitstrawberry/kureha-code/releases) for macOS and
Linux.

</td>
</tr>
</table>

More of them, and larger, are in the [showcase](https://ui.scarlet-os.org/showcase/).

## What is in it

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/public/assets/readme/parts-dark.webp">
  <img src="site/public/assets/readme/parts-light.webp" alt="Tiles with a table, a calendar, a dial, a segmented picker, rich text, a terminal, a sound wave, a color picker and a list">
</picture>

- **[Controls](docs/CONTROLS.md)** for forms, dates, colors and numbers, plus
  [lists](docs/LISTS.md), [tables](docs/TABLES.md) and [trees](docs/TREES.md) that
  only build the rows you see.
- **[Text](docs/RICH_TEXT.md)** with styles, links, Markdown, selection and input
  methods, and a grid for terminals.
- **[Glass](docs/GLASS_MATERIAL.md)** for panels, tab bars and menus: it blurs what is
  behind it, and a selection that is picked up bends it like a lens.
- **[Motion](docs/ANIMATIONS.md)** that can be interrupted at any point and goes on
  from there.
- **[Gestures](docs/GESTURES.md)** for mouse, touchpad and several fingers, and
  [drag and drop](docs/DRAG_AND_DROP.md) between views, with files from other
  applications as well.
- **[Your own controls](docs/CUSTOM_CONTROLS.md)**: you write how a knob looks, and get
  dragging, keys and screen reader support with it. [Layouts](docs/LAYOUT.md) work the
  same way.
- **[Light and dark](docs/COLORS.md)**, [keyboard use](docs/KEYBOARD.md),
  [screen readers](docs/ACCESSIBILITY.md) and reduced motion.
- **[Live preview](docs/LIVE_PREVIEW.md)** of single views while you edit them.

## A whole application

```rust
use scarlet_ui::{prelude::*, vstack};
use scarlet_ui_macros::{ApplicationState, View};

#[derive(View, Clone, Default)]
struct TeaTimer {
    minutes: State<f32>,
}

impl TeaTimer {
    fn body(&self) -> impl View + Clone {
        let minutes = self.minutes.clone();
        vstack! {
            Text::new(format!("{:.0} min", minutes.get())).font_size(40.0),
            Slider::new(minutes.clone()).min(0.0).max(15.0),
            Button::new("Green tea").on_click(move || minutes.set(3.0)),
        }
        .spacing(16.0)
        .padding(24.0)
    }
}

#[derive(ApplicationState, Clone, Default)]
struct TeaApp {
    timer: TeaTimer,
}

impl Application for TeaApp {
    fn scenes(&self) -> impl Scene {
        let window = Window::new("Tea", self.timer.clone()).size(Size::new(360.0, 240.0));
        WindowGroup::new("main", window)
    }
}

fn main() -> scarlet_ui::Result<()> {
    TeaApp::default().run()
}
```

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/public/assets/readme/tea-timer-dark.webp">
  <img src="site/public/assets/readme/tea-timer-light.webp" width="360" alt="The window of the tea timer with the text 3 min, a slider and a button named Green tea">
</picture>

A view describes its content in `body`, and the application says which windows there
are. Moving the slider changes `minutes`, and the text follows. There are no widgets
to look up and update. Run it from a clone of this repository:

```sh
cargo run --locked -p scarlet-ui --features platform-winit --example tea-timer
```

## Get started

The Widget Factory has all the parts to try out in one application:

```sh
git clone https://github.com/petitstrawberry/scarlet-ui.git
cd scarlet-ui
cargo run --locked -p scarlet-ui-widget-factory
```

You need a Rust toolchain with edition 2024. On Linux, also install
`libfontconfig-dev` and `pkg-config`. ScarletUI is not on crates.io yet; the
[getting started guide](https://ui.scarlet-os.org/getting-started/) shows how to use
it in a project of your own.

Version 2.0 is being prepared, and some names will still change. The
[plan](https://github.com/petitstrawberry/scarlet-ui/issues/194) lists what is left,
and the [migration guide](docs/MIGRATING_TO_2.md) what to change in existing code.

<details>
<summary>Builds for Scarlet images</summary>

The flake publishes `scarlet-aarch64-window` (`lib/libscarlet_ui_window.so`),
`scarlet-aarch64-widget-factory` (`bin/scarlet-ui-widget-factory`) and
`scarlet-aarch64-orbit` (`bin/scarlet-ui-orbit`).

```sh
nix build .#scarlet-aarch64-window
```

</details>

## Documentation

| Topic | Guide |
| --- | --- |
| <a id="application-model"></a>Application model | [Scenes, windows, layout, and input](docs/APPLICATION_GUIDE.md#application-model) |
| <a id="common-views"></a>Views | [Common views](docs/APPLICATION_GUIDE.md#common-views) and [API reference](https://ui.scarlet-os.org/docs/) |
| <a id="platform-features"></a><a id="sgfx-dependency"></a>Platform features and SGFX | [Build features and dependencies](docs/PLATFORM_GUIDE.md#platform-features) |
| <a id="crate-layout"></a><a id="platform-integration"></a>Backend development | [Crate layout](docs/PLATFORM_GUIDE.md#crate-layout), [platform integration](docs/PLATFORM_GUIDE.md#platform-integration), [architecture](docs/ARCHITECTURE.md), and [1.0 contract](docs/1.0-contract.md) |
| <a id="browser-samples"></a>Browser samples | [Build, run, and current limitations](samples/README.md) |
| <a id="live-preview"></a>Live preview | [Native preview setup and live reload](docs/LIVE_PREVIEW.md) |
| <a id="preview-server-ipc"></a><a id="protocol-v1"></a>Preview server | [Editor integration and Protocol v1](docs/PREVIEW_PROTOCOL.md) |
| <a id="development-commands"></a>Contributing | [Tests and development commands](docs/DEVELOPMENT.md) |

See the [documentation index](docs/README.md) for focused guides and implementation studies.
Documentation is maintained in this repository and imported into the [official site](https://ui.scarlet-os.org/).

## License

[MIT](LICENSE)
