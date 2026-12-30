# Lists and grids

`ListView` shows the items of a collection below each other, `GridView` in
columns. Both scroll, and build only the rows that are near the visible region,
so a collection can have many thousands of items. For columns with titles that
people can sort by, see [Tables](TABLES.md), and for items that contain others
[Trees](TREES.md).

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

## Selecting several items

`multiple_selection` keeps the keys of the selected items in a `State<BTreeSet<K>>`:

```rust
let chosen = State::new(StateId::new(3), BTreeSet::new());
let list = ListView::new(songs, last_used, 44.0, |index, song: Song, selected| {
    song_row(song, selected == Some(index))
})
.multiple_selection(chosen.clone(), |song| song.id);
```

The row builder gets the index of its item while that is selected. Only the rows
whose selection changes are built again. Keys stay selected when the collection
changes, also those of items that are no longer there. The state given to `new`
holds the item that was used last, which is kept in view. The rows must leave
clicks to the list: something in a row that takes them, such as a button, does not
select it.

| Input | Effect |
| --- | --- |
| Click | Selects the item; between and below the items, clears the selection |
| Ctrl or Command and click | Adds the item, or removes it |
| Shift and click | Selects from the last clicked item to this one |
| Arrow keys, Page Up, Page Down, Home, End | Select another item. Shift extends |
| Ctrl or Command and A | Selects everything |
| Escape | Clears the selection |
| Double click, Enter | Calls `on_activate` with the index |

A press on one of several selected items leaves them selected until the button is
released, so that they can be dragged together. A
[context menu](CONTEXT_MENUS.md#lists) opens for all of them.

A finger has no modifier keys. Offer a button that turns on `selecting`, during
which each tap or click adds an item or removes it, and a double click opens nothing.
Arrow keys then add the item they reach, so that nothing that was chosen is lost.
Shift still selects only a range:

```rust
let selecting = State::new(StateId::new(4), false);
let list = list.selecting(selecting.clone());
let button = Toggle::new(selecting);
```

`GridView`, `Table` and `TreeView` work the same way.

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

## Sections

`section_headers` puts a header above each run of items that have something in
common, such as the first letter of their names:

```rust
let list = ListView::new(songs.clone(), selected, 44.0, song_row)
    .section_headers(
        28.0,
        |song| song.artist.clone(),
        |artist| {
            Text::new(artist.clone())
                .bold()
                .padding(4.0)
                .frame(f32::INFINITY, 28.0)
                .content_alignment(Alignment::Leading)
                .background(SystemColor::Background)
        },
    )
    .sticky_headers(true);
```

All headers have the same height, 28 here. The list does not sort: put the items
of a section next to each other. Headers are no items, so they cannot be selected
and do not count in the index of a row. [Screen readers](ACCESSIBILITY.md) read
each before its items, as a heading if it is only text.

With `sticky_headers(true)`, the header of a section stays at the top of the list
while its items are scrolled, until the next one pushes it out. The items pass below
it, so give it a background or `glass`. Moving the selection with the keyboard,
Tab and screen readers never leave a row hidden below it.

If people [change the order](#changing-the-order), items stay in their section.

`LazyVStack` has headers too, for items of different heights. It takes the index
of the first item of each section. Here the `ScrollView` keeps them in view:

```rust
let chat = LazyVStack::fitting(messages.len(), 60.0, message)
    .section_headers(first_of_each_day, 28.0, move |day| day_header(&days[day]));
let chat = ScrollView::new(chat).sticky_headers(true);
```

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

## Commands beside a row

`swipe_actions` puts buttons beside a row that appear when people push it aside,
with a finger or with two on a trackpad:

```rust
let list = ListView::new(mails.clone(), selected, 56.0, move |_, mail: Mail, _| {
    let (id, mails) = (mail.id, mails.clone());
    mail_row(mail)
        .swipe_actions(
            SwipeActions::new()
                .leading([SwipeAction::new("Read", move || mark_as_read(id))])
                .trailing([
                    SwipeAction::new("Delete", move || {
                        mails.update(|mails| mails.retain(|mail| mail.id != id));
                    })
                    .destructive(),
                    SwipeAction::new("Archive", move || archive(id)),
                ])
                .full_swipe(true),
        )
        .key(id)
});
```

The first action of a side is the one at the edge. With `full_swipe(true)`, a
finger that pushes the row most of the way runs that one at once; use it for what
can be undone. A trackpad only uncovers the buttons, since its movement goes on
after the fingers have left it. A press anywhere else and scrolling put the row
back. Give the rows a `key`, so that a row that is open does not show another item
when the collection changes.

Not everybody can swipe. The same commands are in the
[context menu](CONTEXT_MENUS.md) of the row, which screen readers offer to open.
That menu takes the place of one around the list, so do not use
both. A mouse uncovers nothing.

Scrolling the list works as before, and so does a view in the row that scrolls
sideways. Rows that people [move](#changing-the-order) can have commands too. In
browsers, trackpads cannot be told from wheels, so there it takes a finger.

## Refreshing

`refreshable` lets people pull a list down beyond its top to load the newest items.
`ScrollView`, `GridView`, `Table` and `TreeView` have it as well:

```rust
let list = list.refreshable(refreshing.clone(), move || {
    let (songs, refreshing) = (songs.clone(), refreshing.clone());
    std::thread::spawn(move || {
        let newest = fetch_songs(0);
        run_on_ui_thread(move || {
            songs.set(newest);
            refreshing.set(false);
        });
    });
});
```

`refreshing` is a `State<bool>`, which becomes true when the list has been pulled
far enough, before the function is called. A spinner turns above the items until
the application sets it to false, also after a failure. Setting it to true shows
the spinner without calling the function.

It works with a finger and with two on a trackpad, though not with trackpads in
browsers. Offer a button or a [shortcut](KEYBOARD.md) for everybody else.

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
