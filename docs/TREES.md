# Trees

A `TreeView` shows items that contain others, such as folders and what is in them.
An arrow in front of an item shows and hides what it contains:

```rust
use scarlet_ui_core::prelude::*;
use std::collections::BTreeSet;

#[derive(Clone)]
struct Place {
    path: String,
    name: String,
    is_folder: bool,
}

let places: State<Vec<Place>> = State::new(StateId::new(1), read_folder("/"));
let expanded = State::new(StateId::new(2), BTreeSet::new());
let selected = State::new(StateId::new(3), None);

let tree = TreeView::new(
    places,
    |place: &Place| place.path.clone(),
    expanded.clone(),
    |place| read_folder(&place.path),
    |place| Text::new(place.name.clone()),
)
.expandable(|place| place.is_folder)
.selection(selected.clone());
```

- The first argument holds the outermost items.
- The second gives the key of an item. It must be different for each in the whole
  tree, which a path is and a name is not.
- The state after it holds the keys of the items that are expanded. Change it to
  expand something, and save it to restore the tree later. An item keeps being
  expanded while one around it is collapsed.
- The next gives the items inside of one. It is called only for items that are
  expanded and visible in the tree, and to find out whether an item that comes into
  view has an arrow. `expandable` answers that without asking for all of them.
- The last builds the view of an item, next to its arrow.

A tree fills the space it is offered, like a table.

## Input

| Input | Effect |
| --- | --- |
| Click on the arrow | Shows or hides what is in the item |
| Click | Selects the item |
| Double click, Enter | Calls `on_activate`; without it, shows or hides what is in the item |
| Up, Down, Page Up, Page Down, Home, End | Select another item and scroll to it |
| Right | Shows what is in the item, then goes to the first one in it |
| Left | Hides what is in the item, or goes to the one around it |

A finger reaches the arrow from 22 points around it. `selection` keeps the key of
the selected item in a state, `multiple_selection` any number of them. The latter
works as in [lists](LISTS.md#selecting-several-items), with Ctrl or Command, Shift
and `selecting`. When people collapse an item, it takes the place of selected ones
in it, so that nothing is selected where nobody can see it.

Rows are 28 high, and 44 where people use their fingers. `row_height` sets another
height. A tree that is too deep for its width scrolls sideways.

## Loading on demand

The function for the items must not wait. Return those that are known, start to load
the others, and update the first state once they are there, which asks for everything
that is expanded again:

```rust
let load = move |place: &Place| {
    known.get().get(&place.path).cloned().unwrap_or_else(|| {
        start_loading(place.path.clone());
        Vec::new()
    })
};
```

Use `expandable` here, as an item whose content is not known yet needs its arrow.

## Large trees

Only the rows near the visible region have views, and only items that are expanded
are looked into. Scrolling and selecting cost the same whatever is expanded.
Expanding or collapsing asks for the items in the ones that change. A change of the
outermost items goes through everything that is expanded once.

## Assistive technology

The tree is reported with its items, how deep they are, whether they are selected
and whether they are expanded. An item can be selected, expanded and collapsed from
there.
