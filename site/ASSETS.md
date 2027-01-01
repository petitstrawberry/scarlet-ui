# Homepage fallback specimens

`public/assets/widget-factory.png` is an unmodified 800×600 physical-pixel
capture of the actual shared `Specimen` at its 400×300 logical size, refreshed
on 2026-11-05. `public/assets/counter-example.png` is the corresponding 480×288
capture of the real compact Counter at 240×144 logical pixels (`Count: 0`).
Both images display at their logical sizes in the site.

The captures use the current UI source at main `72fb413`, built in the existing
Nix environment with winit, Xvfb, a 2× scale factor, and SGFX's wgpu backend on
Mesa software rendering. The same embedded DejaVu Sans font as the Web samples
was installed. The actual client window was captured without browser chrome,
retouching, generated artwork, or replacing native controls with HTML.

A temporary native harness compiled the existing shared Specimen and Counter
view/state code unchanged. It enabled Specimen's native compilation, selected
the compact Counter's existing body, and used the embedded canvas dimensions
as the native client-window sizes. These are native captures of the shared UI;
they do not claim a successful WebGPU browser capture. Browser execution in
this environment failed during its Wasm callback/frame startup; no black or
blank frames were accepted as source images. The actual browser versions still
use their existing Rust entry points.

The static captures display when JavaScript or a WebGPU adapter is unavailable,
or initialization/runtime rendering fails. The Sketch image contains its
initial editable mountain-and-sun strokes. Source hashes are
`6e777afec1dec34db8ebee440ac3efd310ab53ec61d6af90d473b23449207aa1`
(Specimen) and `4c7e62512478ec1aa2f812cf35c092f230e18c9e28895b16379cee01392ebf51`
(Counter). Full captures, harness source and build logs are retained in local QA artifacts.

The full Widget Factory also uses the repository's existing Tabler icon set. Its MIT notice
is included in each combined site package as `tabler-license.txt`.

## Sharing images

Sharing cards are rendered at build time by `scripts/social-image.mjs`, using
pinned Sharp and the repository's DejaVu Sans font. The bold face in
`assets/fonts/DejaVuSans-Bold.ttf` is the unmodified DejaVu Sans Bold face from
DejaVu Fonts, distributed under the adjacent font license. It is a build input,
not a new logo or a web-font download. Titles and descriptions come from each
built page. The homepage card adds selected real stock-control pixels from
`assets/sharing/`; other pages remain typographic. Capture provenance and crop
bounds are documented in `assets/sharing/PROVENANCE.md`. No AI-generated artwork or external image service is involved.

## README and application links

The root README shows the pictures in `public/assets/readme`, light and dark where
there are two. No image service or picture generator was involved:

- `glass-*`, `glass-film-*`, `parts-*` and `tea-timer-*` are drawn by ScarletUI itself
  from `crates/scarlet-ui-core/examples/readme-pictures`, whose first lines say how to
  make them again. They were set in Inter and JetBrains Mono, which are not part of
  this repository.
- `orbit.webp` is the real sample, taken by its own `film` test at 1070 by 690 points
  and 2x, with step `4600 visit 6` and a shot at 9500. See `examples/orbit/README.md`.
  The black outside of the window's round corners is made transparent.
- `resonara-*` are captures of the running application on macOS with a demo song, from
  `docs/images/arrangement-*.png` of the Resonara repository at commit `a3acb767`,
  made smaller.
- `kureha-code-*` are captures of the running application on Linux, built from the
  Kureha Code repository at commit `a2be5869` and showing its own sources, at 1440 by
  900 points and 2x, made smaller.

The pictures in `public/assets/showcase/` are on the showcase page, with some of those
above. They are captures of the running applications on Linux, at 1440 by 900 points
and 2x, made smaller:

- `enogu.webp` is Enogu at commit `9c046132`. The strawberries were drawn in it with its
  own pencil, marker, airbrush and G-pen on four layers, by a script that moves the pointer.
- `cadence-*` are Cadence at commit `7dc438e9`, with a library made for the picture.

Most album covers in Cadence are public-domain pictures, cropped and some with a title
set on them. The photographs are by Carol M. Highsmith, from [her archive at the Library
of Congress](https://www.loc.gov/collections/carol-m-highsmith/), which she gave to the
public: items 2010630119, 2010630449, 2011630228, 2011630273, 2011631187, 2013630402,
2013632509, 2013633377, 2017881795, 2018700196, 2024642578.

The paintings and prints are from the [Open Access
collection](https://www.metmuseum.org/about-the-met/policies-and-documents/open-access)
of The Metropolitan Museum of Art: objects 39664, 45434, 55433, 56915, 437980. The
covers with plain shapes were made for the picture.

`public/assets/project-card.png` is a snapshot of the site's homepage sharing image.
Regenerate it with `npm run update-readme-card` after refreshing the real control
crops; the regression test checks that the snapshot matches.

The homepage's “Built with ScarletUI” links were checked against the public
[Kureha Code README](https://github.com/petitstrawberry/kureha-code#readme) and
[Resonara README](https://github.com/petitstrawberry/resonara#readme) on 2026-11-05.
Both explicitly identify ScarletUI as their UI toolkit. Descriptions reflect
those READMEs; they do not imply production readiness or verified platform coverage.
The homepage and the showcase page show only real captures of the applications. Add one
with its provenance, and not an illustration or an app icon.
