# ScarletUI visual language

ScarletUI uses a quiet, content-first desktop visual language. The semantic
palette and existing widget layout remain authoritative; rendering code adds
polish through consistent geometry, borders, typography, and interaction
states rather than decorative depth.

## Implementation sequence

Visual refinement is deliberately split into two layers:

1. **Foundation:** align geometry roles, spacing and density, typography, and
   hover, pressed, selected, focused, and disabled state semantics.
2. **Effects:** add role-based elevation, gradients, translucency, and material
   treatment only after the foundation is consistent.

Effects are design-system tokens, not one-off widget decorations. A menu and a
popover may share a floating-surface elevation, for example, while an inline
field remains flat. The GPU path may render the full effect; CPU rendering must
retain the same structure and state meaning with a simpler opaque or flat
fallback.

## Surface hierarchy

Tonal surfaces establish containment before effects establish elevation.

| Level | Treatment | Examples |
|---|---|---|
| Canvas | Primary application background | page content, editor canvas |
| Structural | Secondary background plus divider | title bars, sidebars, tab strips |
| Section | Tertiary background without shadow | tracks, inactive switches, grouped regions |
| Raised | Button surface with subtle directional response | buttons, collapsed selects |
| Floating | Opaque foreground surface with shadow | menus, expanded selects, popovers |

Selection is not a surface level. The navigation leading rail and tab underline
remain state indicators and never acquire elevation. Structural and Section
surfaces stay flat; adding radius or shadow cannot be used to manufacture
hierarchy that the tonal structure does not express.

## Shape roles

| Role | Geometry | Examples |
|---|---|---|
| Layout | Square | sidebars, tab strips, split panes, headers |
| Control | 6 px radius | buttons, fields, selects (collapsed or expanded), editors |
| Collection item | 4 px radius | menu hover and pressed highlights |
| Floating surface | 8 px radius | menus, independent popovers |
| Track | Capsule | sliders, progress bars, scrollbars, toggles |

Radii express a component's role. They are not applied to every rectangle.
Caller-defined drawing primitives such as `Rectangle` retain their explicit
geometry. Elevation does not change identity geometry: an expanded select gains
the Floating effect but retains the same 6 px radius it had while collapsed.

## Effect roles

Effects communicate a surface's place in the interface; they are not general
decoration.

| Role | Treatment | Examples |
|---|---|---|
| Inline | Flat semantic fill and hairline border | fields, editors, tracks |
| Raised | Very low-contrast vertical gradient and optional hairline; no drop shadow | buttons, collapsed selects |
| Floating | Opaque surface, hairline, and a two-layer soft shadow | menus, expanded selects, popovers |
| Overlay | Reserved for modal or blocking foreground material | dialogs, sheets |

The raised gradient changes luminance by less than two percent and reverses
subtly while pressed. Floating surfaces combine a close ambient shadow
(`y=1`, `blur=3`) with a wider directional shadow (`y=4`, `blur=10`). Shadow
color comes from the semantic palette. Structural regions, navigation
selection, tab selection, and scroll tracks do not gain shadows.

GPU paint renders the gradient and layered blur approximation. CPU paint uses
the gradient midpoint as a flat fill and omits the shadow while retaining the
same surface, border, and state semantics.

## Runtime input adaptation

Touch support is an input-capability concern, not a second visual theme.
`InputEnvironment` carries a generation, optional tablet and lid states, and
direct-touch, fine-pointer, keyboard, and pen capabilities. Explicit tablet
mode selects Touch. Otherwise touch plus a fine pointer selects Hybrid, touch
alone selects Touch, and remaining configurations select Pointer.

The platform installs its initial snapshot before scene construction and may
send `InputEnvironmentChanged` at any time. ScarletUI then rebuilds, relays out,
and repaints every open pipeline in the process. Pointer mode preserves the
compact desktop metrics. Touch and Hybrid use larger control minimums,
navigation and tab rows, scrollbars, sliders, toggles, menu rows, and
client-side titlebar hit areas. The current implementation is process-wide so
all windows and runners transition coherently; the public snapshot model is the
seam for future runner- or per-window environments.

Input adaptation also changes composition where the component's role benefits
from a different edge or axis:

- `NavigationPresentation::Automatic` uses a leading sidebar for Pointer and
  Hybrid while at least 320 logical pixels remain for content. Touch, or a
  narrower window, uses a bottom destination bar with a horizontal selection
  indicator and evenly distributed hit regions.
- `TabBarPlacement::Automatic` keeps desktop tabs above content and moves Touch
  tabs to the bottom edge. Layout, separators, selection indicators, and hit
  testing all follow the resolved edge.
- `SplitAxisPolicy::AdaptiveStack` is an explicit opt-in for content that can be
  represented either side by side or stacked. It turns a horizontal split into
  a vertical stack for Touch or below its configured width breakpoint. Fixed
  split axes remain the backward-compatible default.
- Menus use live interaction density. Pointer menus stay compact; Touch and
  Hybrid menus reserve at least 44 logical pixels per actionable row. Retained
  and legacy-buffer rendering share the same floating-surface, hover, divider,
  and disabled-state structure.

These are one information architecture expressed at different constraints, not
separate desktop and tablet themes. All destinations and actions stay
available across presentations.

On Winit/macOS, `SCARLET_TABLET_MODE=tablet` (also `1`, `true`, `yes`, or `on`)
forces the initial tablet environment. `laptop` (also `0`, `false`, `no`, or
`off`) forces pointer/laptop behavior. Matching is case-insensitive; invalid or
unset values leave tablet state unknown. A native Winit touch event also
advertises direct-touch capability dynamically. All platforms pass every contact
on, and [several fingers](GESTURES.md#several-fingers) can use several controls at
once.

## State roles

- Selection remains persistent while hover or focus is shown.
- Navigation selection uses a 3 px scarlet rail on a sidebar and a 3 px top
  indicator on a bottom bar. Hover remains a neutral item surface.
- Tabs use their existing selected surface plus a 2 px scarlet line indicator
  on the content-facing edge.
- Fields keep the same bounds in every state. Focus changes the border color
  and stroke weight without moving content.
- Focus and active-outline highlights share the same light primary tint across
  fields, editor borders, slider thumbs, and draggable dividers. Solid primary
  remains reserved for values and persistent selection indicators.
- Buttons, toggles and slider thumbs have a 2 px primary outline, or a white one
  on a primary face, while people move with Tab. A click leaves them unmarked.
- Control hairlines are opaque semantic colors. Transparency is reserved for
  overlays and shadows so a strong parent surface cannot erase a control edge.
- Text selection uses an opaque, precomposited primary tint. The primary is
  lifted before a 24% surface mix so its hue remains visible without becoming
  dense; repeated painting cannot darken it.
- Pressed and hover colors continue to come from the semantic palette.
- Desktop toggles use a compact 36 x 20 px visual capsule and the primary
  accent. Touch and Hybrid environments use a larger 52 x 32 px target.

## Motion

A control answers in the first frame. Motion only shows what has already
happened: state, input and accessibility change at once, and nothing waits for
an animation. Before adding one, check these rules.

- **What is used often moves little.** Hover, focus and highlighted rows change
  at once. Menus, lists of options and popovers fade in where they are, without
  growing or sliding, since people already look for an item in them.
- **The answer is where the pointer is.** Pressing a tab shows the lens on that
  tab. It does not come over from the selected one. In the sidebar it may, from
  a row that is near.
- **Nothing travels far.** The mark of a selection slides to a neighbor, but
  appears at a more distant item.
- **What is dragged stays under the finger**, one to one. No spring in between.
- **What can be picked up answers like a button.** A card swells by as much as a
  button of its size, stays so while it is carried, and swings back. It takes no
  shadow and no other effect on top. If a control in it is pressed, only that
  one answers. Rows of a list, which are pressed all the time, show nothing
  until they are lifted, and then swell by only 3 points.
- **It can be changed at any time.** A new press or target takes over from what
  is on the screen.
- **Leaving is no slower than coming.**
- **Bounce is for things that are touched**, and ends within one small swing.

| What | About |
| --- | --- |
| Hover, highlight, text | at once |
| Menu, list of options, popover | 80–110 ms fade |
| Check mark, toggle, segment, tab mark | 200–280 ms spring |
| Press and release of a control | 180–420 ms spring |
| Sheet, alert, toast | up to 200 ms |

These follow what published guidelines agree on:
[Apple](https://developer.apple.com/design/human-interface-guidelines/motion)
advises against motion for frequent interactions and against making people wait
for it, [Nielsen Norman Group](https://www.nngroup.com/articles/animation-duration/)
recommends 100–500 ms and less for what is frequent, and
[Designing Fluid Interfaces](https://developer.apple.com/videos/play/wwdc2018/803/)
asks for one-to-one tracking and for motion that can be interrupted. The exact
times and distances above are our own.

## Surfaces and type

- Base content and structural regions stay flat. Dividers are one-pixel
  hairlines.
- Floating surfaces may be rounded, but their structure must remain legible
  without shadows or gradients.
- Translucent or glass-like rendering is reserved for temporary foreground
  surfaces such as menus and popovers. GPU backends may add backdrop treatment;
  CPU rendering keeps the same geometry with an opaque semantic surface.
- macOS uses the installed system UI font first; the bundled font remains the
  cross-platform fallback.
- Window-control ordering remains a compatibility contract. Adaptive container
  policies may move navigation, tab bars, or panes only when their public
  presentation policy allows it.

## Rendering

The retained `PaintCommand` path is the high-fidelity path and tessellates
rounded geometry on the GPU. Text and icon masks carry coverage
antialiasing; full GPU shape antialiasing remains a renderer-quality task.
Legacy canvas rendering may use simpler fallbacks when an equivalent primitive
is unavailable.
