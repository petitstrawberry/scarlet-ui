---
title: Getting started
---

ScarletUI is a declarative UI toolkit for Rust. Applications describe views,
state and scenes; the selected platform backend connects them to a window.
Start with the native Widget Factory to explore the existing controls and layouts.

## Run the native example

Clone the repository and run Widget Factory from its root:

```sh
git clone https://github.com/petitstrawberry/scarlet-ui.git
cd scarlet-ui
cargo run --locked -p scarlet-ui-widget-factory
```

Use a Rust toolchain supporting edition 2024. The example selects the winit
backend on native desktop targets and SWS on Scarlet. Native Linux builds
also require the platform development libraries; the repository's CI installs
`libfontconfig-dev` and `pkg-config` for font discovery.

To build the desktop facade without launching a window:

```sh
cargo build --locked -p scarlet-ui --no-default-features --features std,platform-winit
```

These commands build native code. They do not select the WebAssembly backend.
For platform feature selection, application examples and development commands,
see the [platform guide](../reference/platform-guide/), [application guide](../reference/application-guide/),
and [development commands](../reference/development/).

## Understand the application model

- A part of the interface is a struct that derives `View` and describes its
  content in the method `body`. When one of its `State` fields changes, `body`
  runs again and the retained tree is updated.
- `Application::scenes()` declares windows, and each window shows a view. The
  application derives `ApplicationState`. Platform features select the backend
  rather than introducing a separate application model.
- The [architecture reference](../reference/architecture/) describes view,
  element and render-object lifetimes.
- The [application and extension contract](../reference/application-contract/)
  documents public API boundaries and platform responsibilities.

The reference pages are imported from the repository during the site build, so
the original documentation remains the source of truth.

## Look up the API

The [API Reference](/docs/) is generated from the Rust source with rustdoc.
Use it to look up types, traits, methods and their signatures; these guides
explain how to build an application. The current reference includes the shared
API, native winit backend and optional preview APIs (`std,platform-winit,preview`).
Web- and Scarlet-specific backend APIs require separate target builds.

## Try the browser examples

The browser version runs the existing widgets through WebGPU. It requires an
available WebGPU adapter; it is not required to read this documentation or use
the native toolkit. The [browser build and limitations guide](../reference/browser-samples/)
contains the commands, compatibility notes and input limitations.

For the executable example itself, see
[Widget Factory source](https://github.com/petitstrawberry/scarlet-ui/tree/main/examples/widget-factory).
