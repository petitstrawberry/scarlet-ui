# Drag and drop

`draggable` lets the user drag a value out of a view, and `drop_destination`
takes values of one type:

```rust
use scarlet_ui_core::prelude::*;

#[derive(Clone)]
struct FileId(u32);

let file = Text::new("notes.txt").draggable(FileId(7));
let folder = Text::new("Documents").drop_destination(move |file: FileId, _at| {
    move_into_documents(file);
});
```

The value can be any type that is `Clone + 'static`. A destination only sees
values of its own type, so a type of your own keeps unrelated things apart. The
place given to the closure is in the coordinates of the destination.

## How a drag starts and ends

- With the mouse, a drag starts once the pointer has moved a few pixels with the
  left button down. Until then the press is a click, and buttons and links
  inside the view keep working.
- With a finger, the view lifts after a short rest, so that moving at once still
  scrolls.
- Controls that use the drag themselves, such as sliders, text fields, scroll
  bars and selectable text, keep it.
- Letting go over a destination drops the value there. Anywhere else, or with
  Escape, a right click, or when the window loses the focus, nothing is dropped
  and the preview returns to where it came from.
- Near the edge of a scroll view, the view scrolls. The wheel works as well.

The drag belongs to the window. It goes on when the view it came from is
rebuilt, scrolled away or removed.

## What the user sees

A translucent copy of the view follows the pointer above everything else. It
stays at the point where the view was grabbed. `drag_preview` shows something
else, centered on the pointer:

```rust
let row = file_row(&file)
    .draggable(FileId(file.id))
    .drag_preview(|| Text::new("1 file").padding(8.0))
    .on_drag(move |active| dimmed.set(active));
```

`on_drag` tells when the drag begins and when it is over, whatever its outcome.

## Destinations

```rust
let folder = folder_view(targeted.get())
    .drop_destination(move |file: FileId, _| add(file))
    .accepts(move |file| !already_there(file))
    .on_targeted(move |on| targeted.set(on));
```

- `accepts` refuses single values. The destination around it is asked instead.
- `on_targeted` tells when a value that would be taken is above the view, and
  when it no longer is. Use it to highlight the view.
- `on_enter` gets the value once, each time it comes above the view.

Of nested destinations the innermost one that takes the value gets it. A
disabled view is neither dragged nor a destination.

## Reordering

For a list whose rows make room during the drag, move the dragged item as soon
as it comes above another one. The drop itself then has nothing left to do:

```rust
fn row(items: State<Vec<Item>>, item: &Item) -> impl View + Clone + use<> {
    let id = item.id;
    item_view(item)
        .draggable(ItemId(id))
        .drop_destination(|_: ItemId, _| {})
        .on_enter(move |dragged| {
            let dragged = dragged.0;
            with_animation(Animation::ease_out(Duration::from_millis(160)), || {
                items.update(|items| {
                    let from = items.iter().position(|item| item.id == dragged);
                    let to = items.iter().position(|item| item.id == id);
                    if let (Some(from), Some(to)) = (from, to) {
                        let item = items.remove(from);
                        items.insert(to, item);
                    }
                });
            });
        })
        .key(id)
}
```

Give the rows a `key`, so that they move instead of changing their contents. The
order is kept if the drag is cancelled. To undo it, remember the order when
`on_drag` reports the start, and put it back if no drop came before the end.

The board on the "Inputs" page of the widget factory moves cards within and
between columns this way.

## Cost

Moving the preview neither builds nor lays out any view. Only the places where
it was and where it is are painted again.

## Limits

- Values stay within one window. Files and text cannot be dragged from or to
  other windows and applications.
- The shape of the pointer does not change.
- There is no way to drag with the keyboard or a screen reader. Offer the same
  action in another way, such as a menu.
