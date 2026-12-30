# Font sizing and text width

The `font_size` API specifies logical pixels per em. The `ab_glyph::PxScale`
type instead specifies ascent minus descent. Convert each selected face using
`em_pixels * height_unscaled / units_per_em` before measuring or rasterizing.
Using the same raw `PxScale` for different faces incorrectly makes font size
depend on each face's vertical metrics.

For the bundled Mplus 1 font, the em is 1000 font units and ascent minus descent
is 1448. A fullwidth Japanese glyph at 14 logical pixels should advance 14 px;
passing 14 straight to `PxScale` gives only 9.6685 px. Noto Sans Symbols 2 has
1699 vertical units per 1000-unit em, so raw-height scaling shrinks its fallback
glyphs further. Widths come from font advances; no extra letter spacing is added.

Measurement, TextView/TextField prefix widths and CPU/SGFX glyph positions share
the same per-face conversion. Fractional advances accumulate before rounding.
Glyph raster cache keys retain the exact physical scale, including fractional
font sizes and display scale, so different requested masks cannot collide after
integer truncation. Buttons measure label dimensions rather than multiplying
UTF-8 byte counts by an estimated character width.

## Desktop sizing after the metric correction

The em conversion remains the sizing contract. It must not be reverted to
ascent/descent scaling to make old layouts look smaller. Existing app sizes
were chosen under that older conversion; using the same number with Mplus 1
increases visible text by 1.448. App typography therefore needs a separate
review when adopting the corrected metrics.

Desktop body text and ordinary controls now default to 13 logical pixels per
em, using macOS-like desktop density as the visual reference. Apps use 11–12
for supporting text and larger sizes only for headings or prominent values.
Output scaling, glyph advances and fallback sizing are unchanged.

Menu items, popup rows and bottom navigation align text using measured line
metrics. Single-line buttons, selects and tabs use the baseline rule below. Guesses such as `font_size * 1.2` and fixed 15/16-pixel
heights placed the corrected text too low. This is a control-layout correction,
not an adjustment to the glyph baseline or a global upward pixel offset.

Fractional line origins are retained through layout, recording and nested scroll
translations. CPU and SGFX translate the baseline before snapping to the nearest
physical pixel, compensating the rounded ascent already stored in cached masks.
They do not independently round the logical top and ascent. This preserves a centered 9.5px origin at
2× as 19px instead of moving it up to 18px. Half-pixel ties use a consistent
direction across the window origin so translated text meshes and raster tiles
can retain their pixels without introducing an origin-dependent shift.

Fallback discovery also verifies that a candidate has a vector outline for the
requested visible glyph. A cmap hit in a bitmap/color-only font cannot be drawn
by this renderer; discovery continues to another candidate instead of accepting
coverage that silently paints nothing. Whitespace remains valid without ink.
Initial font discovery publishes the font and its completed-attempt flag under
one lock, so concurrent layout cannot cache temporary no-font metrics while
the primary font is still loading.

A font that discovery finds is used where it is mapped into memory, without a
copy. Only the parts that are used are read, and a font that is removed, or
replaced by a new file of the same name, goes on being drawn as it was. A font
file must not be written over in place while an application uses it: glyphs can
come out wrong or text can panic, and the process can end if the file gets
shorter. Scarlet's fonts are read into memory once, and nothing that happens to
the file later matters.

## Measured result

With Mplus 1 as primary and Noto Sans CJK JP, Noto Sans Symbols 2 and
JetBrainsMono Nerd Font Mono as explicit fallbacks, the 14 px probe reports:

| Sample | Previous measured width | Corrected measured width |
|---|---:|---:|
| `AVATAR WiFi minimum 0123456789` | 173 px | 250 px |
| `日本語の文字幅、句読点。「確認」` | 155 px | 224 px |
| `Scarlet 日本語 123 — [OK]（保存）` | 165 px | 238 px |
| Fallback snowman, power and terminal symbols | 74 px | 108 px |

The fallback row includes its `Fallback: ` label and spaces. These corrected
widths agree with sums of the font tables' horizontal advances divided by units
per em. The probe also records physical glyph positions at each display scale;
ink bounds may be narrower than advance bounds because of glyph side bearings.
Before/after Winit CPU screenshots at 100%, 125% and 200% used the same current
Scarlet Rust 26d00a8 compiler and the same font files; the baseline was built
from an isolated pre-fix source snapshot.

Final validation passed 478 core tests (3 ignored) and 90 SGFX renderer tests.
Cache reuse tests retain strict storage-identity and zero-allocation assertions
within an unchanged font epoch; a concurrent fallback discovery legitimately
invalidates layout and is recorded before retrying that scenario.

## Reproduction

Run `cargo run -p scarlet-ui --example typography-smoke --features platform-winit`.
Set `SCARLET_UI_WINIT_RENDERER=cpu` to select the CPU renderer presented through
Softbuffer, as used for the screenshots.
For consistent Scarlet fonts, set `SCARLET_TYPOGRAPHY_FONT_DIR` to the bundled
`share/fonts` directory. `--metrics-only` prints logical measured dimensions and
physical glyph positions for 12, 14, 18 and 24 px at 100%, 125% and 200% scale.
The runtime example shows labels, a button, a single-line field and multiline
text using Latin, Japanese, mixed punctuation and explicit fallback characters.
On X11, `WINIT_X11_SCALE_FACTOR=1.25` selects a fractional display scale.

Tiny original metric fixtures in `crates/scarlet-ui-core/src/testing/fonts`
exercise different primary and fallback vertical metrics without relying on
installed fonts. The generator
requires fontTools only when regenerating the committed fixtures; normal Rust
tests need no additional tooling. Regression tests compare known em advances,
glyph placement, fallback baselines, fractional cache behavior, text prefixes,
zero-width join/variation formatting controls and multiline metrics. Existing
text layout and rendering tests cover editing.

Text measurement and rasterization now use OpenType glyph runs from Rustybuzz,
including GPOS positioning, standard proportional-font ligatures and combining
marks. The surrounding controls still use an LTR paragraph/caret model; full Unicode
bidi itemization and color emoji rendering are not claimed.


## Single-line control baselines

Buttons and TabView now share baseline placement based on floating-point primary
font ascent and descent. For control height `H`, ascent `A` and positive descent
`D`, the baseline is `(H - A - D) / 2 + A`. PaintCommand's top-origin is then
`baseline - A`; logical coordinates stay fractional through recording. Inter-line
leading and integer-rounded line advances are not used to center a single label.
This also keeps labels with descenders, capitals, Japanese text and symbols on
the same baseline rather than moving them according to their ink bounds.

The reference is Qt 6's single-line text layout: QCommonStyle requests
AlignVCenter for push-button labels; qt_format_text centers the line's height
without initial/final inter-line leading. QFontMetricsF defines height as
ascent + descent, with leading separate. These are independently implemented
metric calculations; no Qt source is included.

- https://doc.qt.io/qt-6/qfontmetricsf.html#height
- https://github.com/qt/qtbase/blob/6.10/src/widgets/styles/qcommonstyle.cpp
- https://github.com/qt/qtbase/blob/6.10/src/gui/painting/qpainter.cpp

Regressions check known font-table metrics at fractional sizes, exclusion of
leading, and equal button/tab baselines across labels and control heights.

Validation: 734 core tests passed (5 optional tests ignored), followed by all 12
button tests after adding fractional legacy/paint pixel parity coverage.

The physical-baseline follow-up also updates text damage bounds, cached-tile
origins and retained SGFX replay anchors. This prevents a correct first paint
from shifting on partial redraw or scrolling. Tests compare translated baseline
positions at 100%, 125%, 150%, 200% and 300%, and compare retained GPU vertices
against fresh submission at multiple fractional origins and scales.

Final baseline/replay validation passed 736 core tests (5 optional tests ignored)
and all 136 SGFX renderer tests.


## Shaped glyph advances and horizontal raster phases

The previous scalar loop ignored pair positioning and substitutions, and placed
all outlines at integer x coordinates. Retaining a fractional accumulated width
was not enough: truncating every glyph produced uneven letter spacing. Controls
and TabPane did not change that underlying algorithm.

The shared layout now obtains glyph IDs, advances and offsets from Rustybuzz,
using the same font bytes and collection face index as ab_glyph. Measurement,
TextView caret clusters and CPU/SGFX rasterization consume that layout. Raster
coverage retains four horizontal subpixel phases (as in Skia's two-bit glyph
phase cache) instead of discarding each fractional glyph origin. The cache key
includes the shaped glyph ID and phase, so ligatures and shifted masks cannot
alias nominal characters or another coverage mask. Existing bounded warm-run
caches and SGFX atlas reuse remain in place.

References (no source copied):
- https://docs.rs/rustybuzz/0.19.0/rustybuzz/
- https://doc.qt.io/qt-6/qtextlayout.html
- https://github.com/google/skia/blob/main/src/core/SkGlyph.h

Original generated font fixtures include GPOS A/V kerning, a GSUB fi ligature,
combining-mark positioning and a nonzero collection face. Tests compare mask
coverage against an independent full-position ab_glyph outline at 100%, 125%,
150% and 200%, and assert caret positions from known font-table values.

Rustybuzz 0.19 uses its own ttf-parser 0.24. The 0.20 dependency would unify
variable-font features into ab_glyph's ttf-parser 0.25: on this macOS host that
makes System Font outlines unavailable and silently selects Helvetica. The
separate parser preserves the exact pre-change System Font bytes and metrics;
this was checked against an isolated baseline checkout. No font-family or font
size adjustment is used to compensate for that dependency side effect.

Validation for the shaped-text change: 740 core tests passed (5 optional tests
ignored), and 136 SGFX renderer tests passed. Warm-run allocation/cache tests,
fractional retained replay, selection, wrapping, IME and touch scrolling are
included in those suites.

Parsed shaping plans are cached per face and script, and bounded shared layouts
retain measured widths, glyph positions and caret clusters. All faces use the
same OpenType feature policy; no font-name or monospace branches are applied.
