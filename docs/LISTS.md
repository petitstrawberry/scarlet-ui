# Lists and grids

`ListView` shows the items of a collection below each other, `GridView` in
columns. Both scroll, and build only the rows that are near the visible region,
so a collection can have many thousands of items. For columns with titles that
people can sort by, see [Tables](TABLES.md).

```rust
let list = ListView::new(songs.clone(), selected.clone(), 44.0, |_, song: Song, _| {
    Text::new(song.title)
})
.item_key(|song| song.id.into());
```

`item_key` tells the items apart. With it, the visible items stay in place when
others are added or removed above them.

The [arrow keys](KEYBOARD.md#lists-and-grids) move the selection with
`keyboard_selection(true)`.

## Items of different heights

The rows of a `ListView` have one height. `LazyVStack::fitting` makes each item as
high as its content, such as the messages of a chat:

```rust
let chat = ScrollView::new(
    LazyVStack::fitting(messages.len(), 60.0, move |index| bubble(&messages[index]))
        .item_key(move |index| ids[index].into()),
);
```

Only the items near the visible region are built. The height, 60 here, stands for
those that have not been there yet. If it is far off, the scroll bar moves a little
while people scroll, but what they look at stays in place. With `item_key` it also
does when items are added or removed above.

## Loading more

`on_reach_end` calls a function when the end comes near, before people see it:
when less than one more viewport is left to scroll. Load the next items there and
add them to the collection:

```rust
let list = list.on_reach_end(move || {
    if loading.get() {
        return;
    }
    loading.set(true);
    let (songs, loading) = (songs.clone(), loading.clone());
    std::thread::spawn(move || {
        let more = fetch_songs(songs.get().len());
        run_on_ui_thread(move || {
            songs.update(|songs| songs.extend(more));
            loading.set(false);
        });
    });
});
```

- An empty collection counts as well, so this also loads the first items.
- If the end is still near after items were added, the function is called again.
  A list fills a tall window by itself this way.
- If nothing was added, it is not called again until people scroll away and back.
  That ends the loading when there is no more, and tries again after a failure.
- It can be called while the last call is still loading, which is why the example
  remembers that.
- The function runs on the thread of the user interface, so it must not wait.

`Table` and `LazyVStack` have `on_reach_end` as well. A `LazyVStack` calls it only
inside a `ScrollView`. A table that is sorted puts new items where they belong,
which may be above the visible rows. Prefer it for collections that are loaded in
the order they are shown in.

With pictures that are [read in the background](IMAGES.md#reading-in-the-background),
this makes a gallery of any length that never stops the application:

```rust
GridView::new(photos, selected, 4, 120.0, |_, photo: Photo, _| {
    Image::load(photo.path).fit_mode(ImageFit::Cover).frame(120.0, 120.0)
})
.on_reach_end(load_more)
```

## Footer

`footer` shows a view below the last item, which scrolls with the items. Use it
to tell that more is being loaded, or that loading has failed:

```rust
let list = list.footer(
    loading
        .get()
        .then(|| Text::new("Loading more…").frame_height(44.0)),
);
```

`None` takes no room, and the position stays when the footer changes. Build the
list in a view that follows `loading`, so that it is built again when that
changes.

## Changing the order

With `reorderable(true)`, people move items by dragging their rows, with a finger
after resting on one. The other rows make room, and near an edge the list scrolls:

```rust
let list = ListView::new(songs.clone(), selected, 44.0, song_row)
    .keyboard_selection(true)
    .reorderable(true)
    .on_reorder(|from, to| save_order());
```

The list changes `songs` itself. `on_reorder` is called once, after the row was
dropped. A drag that is cancelled puts the item back. The selection stays with its
item. With `keyboard_selection`, Alt with the up and down arrow keys moves the
selected item, for people who do not drag.

Give the list the `State` itself and not a part of another one. For moving between
lists or in a grid, see [Drag and drop](DRAG_AND_DROP.md#reordering).
