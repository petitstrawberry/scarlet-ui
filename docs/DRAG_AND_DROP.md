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

To move a view about, or to change a value by dragging, use a
[gesture](GESTURES.md) instead.

## How a drag starts and ends

- With the mouse, a drag starts once the pointer has moved a few pixels with the
  left button down. Until then the press is a click, and buttons and links
  inside the view keep working.
- With a finger, the view lifts after a short rest, so that moving at once still
  scrolls. Another finger that comes down in the meantime keeps it from lifting.
  Afterwards other fingers can use the controls, but not lift a second view.
- Controls that use the drag themselves, such as sliders, text fields, scroll
  bars and selectable text, keep it.
- Letting go over a destination drops the value there. Anywhere else, or with
  Escape, a right click, a menu that opens, or when the window loses the focus,
  nothing is dropped and the preview returns to its view, also if `on_drag` puts
  that somewhere else.
- Near the edge of a scroll view, the view scrolls. The wheel works as well.

The drag belongs to the window. It goes on when the view it came from is
rebuilt, scrolled away or removed.

## What the user sees

The view answers to the press like a button of its size. It swells by a few
points and gets a little lighter, stays that way while it is held, and swings
back when it is let go or when the finger scrolls instead. There is nothing to
turn on. A few details:

- A button or another control inside the view that takes the press answers
  alone, and the view stays still. An `on_click` inside shows nothing itself, so
  the view answers.
- The light falls on what fills the view, such as a `Surface` or a `background`.
  Something white does not get lighter, and a view without a filled background,
  such as a plain text, only swells.
- The rows of a list with `reorderable` show nothing on the press. They swell by
  3 points once they are lifted.
- Where motion is reduced nothing swells. A faint light shows the press.

Then a translucent copy of the view follows the pointer above everything else.
It begins exactly on the view, as large as the press has made it, and stays at
the point where it was grabbed. After the drop the view swings back in its new
place. If it is another element there, as in another column, it needs the same
`key` for that. Without keys, the view that is at the old place now can be the
one that swings back.

`drag_preview` shows something else, centered on the pointer. It is as swollen as
the view was, but gets no light:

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

## Files from other applications

Files that the user drags from the file manager onto the window arrive at
destinations for `DroppedFiles`. The same code works in a browser, where they
come from outside of the page:

```rust
use scarlet_ui_core::DroppedFiles;

let area = drop_area(targeted.get())
    .drop_destination(move |files: DroppedFiles, _at| {
        for file in files.files() {
            let documents = documents.clone();
            let name = file.name().unwrap_or_default().to_owned();
            file.read_up_to(10_000_000, move |contents| match contents {
                Ok(contents) => add_document(&documents, name, contents),
                Err(error) => println!("{name}: {error}"),
            });
        }
    })
    .accepts(|files| files.may_have_extension(&["txt", "md"]))
    .on_targeted(move |on| targeted.set(on));
```

- `read` and `read_up_to` never hold up the window. The closure runs later on
  the UI thread with all bytes of the file, or with the reason why there are
  none. Give a limit unless you want the largest file a user could drop in
  memory.
- `path` tells where the file is. A browser does not tell, so it is `None`
  there. Use it for folders, or to open a file yourself, on a thread of your
  own.
- `accepts`, `on_targeted` and `on_enter` work as for other values, and holding
  files near the edge of a scroll view scrolls it. The system draws the files at
  the pointer.
- A browser only tells the names once the files are dropped. Until then `name`
  is `None`, `may_have_extension` is `true`, and `media_type` may tell the kind,
  such as `image/png`. Some browsers do not even tell the number of files. After
  the drop, `accepts` is asked again with the names.

A file that is dropped where nothing takes it is ignored. In a browser, the page
stays open wherever on it the file lands. File inputs and other parts of the
page that take files themselves keep working.

| | Files | Where they are |
| --- | --- | --- |
| Windows, macOS, X11 | yes | asked from the system about 60 times a second while files are above the window |
| Wayland | no: Winit 0.30 does not report them | |
| Browser | yes | with each event of the browser |
| Scarlet | not yet | |

On Wayland, files arrive if the application runs through XWayland, which it does
when it is started without `WAYLAND_DISPLAY`. This has not been tried with files
from a Wayland application, whose position above the window may be wrong.

Not everyone can drag, so also offer a button that
[chooses files](FILE_DIALOGS.md).

A test can call `RenderingPipeline::handle_file_drag` with files made by
`DroppedFile::from_path` or `DroppedFile::new`.

## Cost

At rest a draggable view draws nothing of its own and needs no frames. Neither
does one that is held and has grown. The press itself lays out nothing.

Moving the preview neither builds nor lays out any view. Only the places where
it was and where it is are painted again. Files from outside cost nothing until
some are above the window.

## Limits

- Values stay within one window. Nothing can be dragged to other windows and
  applications, and only files come from there, not text.
- The shape of the pointer does not change.
- There is no way to drag with the keyboard or a screen reader. Offer the same
  action in another way, such as a menu.
