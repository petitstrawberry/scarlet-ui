# ORBIT

A live 3D solar system that fills the window, with controls of dark glass
floating above it. One application for native and WebGPU.

```sh
cargo run --release -p scarlet-ui-orbit
```

## Things to do

- **Look around**: drag to turn, scroll or pinch to zoom, click a body to fly
  there. Double-click empty space to see the whole system again.
- **Plan a flight**: drag planets from the dock into the flight plan, reorder
  the stops by dragging, then launch. The camera flies from one to the next.
  The plan is shown in windows at least 1080 points wide.
- **Compare**: pick a measure, and the bars grow and trade places. The length
  of a bar follows the square root of the value.
- **Find**: search all bodies and commands.
- **Trigger a supernova**, and rewind it.

| Key | |
| --- | --- |
| ⌘K, Ctrl+K | Find |
| ← → | Previous and next body, or measure in the comparison |
| Space | Stop or resume time |
| G | Grand tour of all bodies |
| C | Compare |
| H | Hide or show the controls |
| T | Frame telemetry |
| Esc | Out of the innermost thing, and back to the whole system |

The figures are those of the real bodies. Their sizes and orbits in the scene
are brought closer together, and outer planets move faster than they should.

## Where to look

| File | |
| --- | --- |
| `src/ui.rs` | Panels, dock, drag and drop, palette, input |
| `src/compare.rs` | The comparison and its animated order |
| `src/model.rs` | State, and all commands |
| `src/world.rs` | Camera springs, flights, labels |
| `src/scene.rs` | Meshes and draws on `SgfxCanvas` |
| `src/textures.rs` | Planet surfaces, computed at the start |
| `src/widgets.rs` | Views with their own drawing |
| `src/title_bar.rs` | Window buttons of macOS, in line with the header |

Each frame repaints the canvas and the labels above it. The panels are only
rebuilt when their state changes.

## Pictures without a window

The test `film` runs the application offscreen and follows a script. Each line
has the time in milliseconds and a step. `src/film.rs` lists the steps.

```sh
printf '4600 shot overview\n4700 key c\n6500 shot compare\n' > /tmp/film.txt
ORBIT_FILM=/tmp/film.txt ORBIT_SHOTS=/tmp \
  cargo test --release -p scarlet-ui-orbit film -- --nocapture
```

`ORBIT_WIDTH`, `ORBIT_HEIGHT` and `ORBIT_SCALE` (1000 is 1×) set the window.
`ORBIT_FONT` is the path of a font to use in place of that of the system.
Pictures are BMP files. Without `ORBIT_FILM` the test does nothing.

## Web build

```sh
rustup target add wasm32-unknown-unknown
cargo build --locked --release -p scarlet-ui-orbit --lib --target wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.128 --locked
wasm-bindgen target/wasm32-unknown-unknown/release/scarlet_ui_orbit.wasm \
  --target web --remove-name-section --out-dir examples/orbit/pkg
python3 -m http.server 8765 --bind 127.0.0.1 --directory examples/orbit
```

Open localhost:8765 in a browser with WebGPU. The page pauses while hidden.
