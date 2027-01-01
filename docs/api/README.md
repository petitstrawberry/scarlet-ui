# Public API lists

These files list the public items that an application or an extension can use
through `scarlet_ui` and the derive macros of `scarlet_ui_macros`, as described
by the [2.0 contract](../2.0-contract.md). Paths under `scarlet_ui::backend`
and items hidden from the documentation are left out. Items of the backend
boundary that still have older public paths outside `scarlet_ui::backend` are
listed under those paths until the old paths are removed; see "What is not true
yet" in the contract.

`scarlet-ui.txt` is generated from rustdoc JSON built for the native reference
configuration (`std`, `platform-winit`, `preview` and `svg`). Each line has the
form:

```text
<kind> <path>
```

Kinds are `mod`, `struct`, `enum`, `union`, `trait`, `fn`, `type`, `const`,
`static`, `macro` and `proc-macro`. Fields, enum variants, associated items and
public inherent methods are listed below their owner as `field`, `variant`,
`assoc-const`, `assoc-type` and `method`. Trait items without a default are
marked `required-method`, `required-assoc-const` or `required-assoc-type` so
that adding a required item or losing a default is visible. Another public
path to the same item, such as a prelude entry or a module re-export, is listed
as `reexport`.

Signatures, trait implementations and behavior are not tracked by this list.
The platform-specific items of the web and Scarlet backends are not included
yet.

Building the lists needs the `nightly-2025-12-31` toolchain for rustdoc JSON
(format version 57, checked by the script):

```bash
python3 tools/api-lists.py --check
python3 tools/api-lists.py --write
```

CI runs `--check` and fails when an item disappears. After an intentional API
change, run `--write` and include the updated list in the same change.
