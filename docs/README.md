# Documentation

Start with the [project overview](../README.md) and the [getting started guide](https://ui.scarlet-os.org/getting-started/).
The repository files below are the documentation sources; the website imports the main guides during its build.

## Application and platform guides

- [Application guide](APPLICATION_GUIDE.md): scenes, windows, layout, input, and common views.
- [Layout](LAYOUT.md): how views get their size, keeping proportions, clipping to a shape, and layouts of your own.
- [Preferences and anchors](PREFERENCES.md): values that go from a view to the views around it, and showing something where another view is.
- [Colors](COLORS.md): light and dark, own palettes, and colors that adapt.
- [Bindings and the environment](STATE_AND_ENVIRONMENT.md): editing a part of a state, values for a whole subtree, what to do when a view comes or goes, and disabling a part of a window.
- [Rich text](RICH_TEXT.md): pieces with their own look, Markdown documents, links, selecting and copying, and fonts.
- [Controls for forms](CONTROLS.md): check boxes, pickers, numbers, dates, times, colors, gauges, badges, search, and the keys for editing text.
- [Accessibility](ACCESSIBILITY.md): screen readers, describing custom views, and testing by role and name.
- [Animations](ANIMATIONS.md): state-driven transitions, scoped animations, interruption, and immediate updates.
- [Sheets, alerts, popovers and tooltips](SHEETS_AND_ALERTS.md): content above the window, dismissal, and focus.
- [Drawing](DRAWING.md): views that you draw yourself, shapes, circles, lines and arcs with soft edges, and what they cost.
- [Images](IMAGES.md): JPEG, PNG and SVG pictures, reading in the background, sizes, one-color shapes, and what is supported.
- [Images of other graphics APIs](EXTERNAL_SURFACES.md): showing a video or a 3D scene without a copy, its size, and what is shown where this is not possible.
- [Gestures](GESTURES.md): dragging a view, several clicks or taps, a long press, following the pointer, and which view gets the pointer.
- [Controls of your own](CUSTOM_CONTROLS.md): knobs, faders and other controls for a number, of which you only write the look, and buttons and toggles with a look of your own.
- [Drag and drop](DRAG_AND_DROP.md): dragging values between views, reordering, scrolling while dragging, and files from other applications.
- [Services of the system](SYSTEM_SERVICES.md): remembering where a window was, notifications, asking for attention, and opening addresses.
- [Focus](FOCUS.md): reading and moving the keyboard focus, forms, and software keyboards.
- [Keyboard](KEYBOARD.md): moving with Tab, shortcuts, the modifier keys, selecting in lists with the arrow keys, and keys for a render object.
- [Scrolling](SCROLLING.md): content of any height, views that fill space, and a given content size.
- [Lists and grids](LISTS.md): long collections, items of different heights, sections with headers, selecting several, commands beside a row, refreshing, loading more at the end, footers, and changing the order.
- [Tables](TABLES.md): columns, sorting, column widths, and row selection.
- [Trees](TREES.md): items that contain others, what is expanded, and loading it on demand.
- [Platforms and backends](PLATFORM_GUIDE.md): feature selection, SGFX dependencies, crate layout, and platform integration.
- [Live preview](LIVE_PREVIEW.md): preview declarations, host commands, state ownership, and reload.
- [Preview server protocol](PREVIEW_PROTOCOL.md): editor integration and the complete Protocol v1 wire format.
- [Browser samples](../samples/README.md): WebGPU builds, browser requirements, and limitations.
- [Migrating to 2.0](MIGRATING_TO_2.md): what is gone, and what to write instead.
- [Development](DEVELOPMENT.md): test, check, and smoke-test commands.

## Runtime contracts

- [Architecture](ARCHITECTURE.md): normative retained-runtime and reconciliation model.
- [Application and extension contract](1.0-contract.md): public API and Scene/Window lifetime boundaries.
- [Draft of the 2.0 contract](2.0-contract.md): what will stay compatible in 2.x, what may change, and what is still missing.
- [Frame failure and recovery](FRAME_FAILURES.md): classified failures, safe discard, and recovery.

## Focused guides and implementation studies

- [Safe-area layout](SAFE_AREA.md)
- [Asynchronous file dialogs](FILE_DIALOGS.md)
- [Gamepad input](GAMEPAD_INPUT.md)
- [Scroll performance](SCROLL_PERFORMANCE.md)
- [Visual language](DESIGN_LANGUAGE.md)
- [Control study](CONTROL_STUDY.md)
- [Shared glass material trial](GLASS_MATERIAL.md)
- [Tabs and text study](TABS_AND_TEXT.md)

The visual studies describe their own trial status; consult the current implementation and recorded limitations alongside them.

- [Context menus and clipboard editing](CONTEXT_MENUS.md)
