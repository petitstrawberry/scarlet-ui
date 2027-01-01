# Public API lists

These files list the public items that an application or an extension can use
through `scarlet_ui` and the derive macros of `scarlet_ui_macros`, as described
by the [2.0 contract](../2.0-contract.md). Items in the backend boundary
(`scarlet_ui::backend`) and items hidden from the documentation are left out.

`scarlet-ui.txt` is generated from rustdoc JSON built for the native reference
configuration (`std`, `platform-winit` and `preview`). Each line has the form:

```text
<kind> <path>
```

Kinds are `mod`, `struct`, `enum`, `union`, `trait`, `fn`, `type`, `const`,
`static`, `macro` and `proc-macro`. Fields, enum variants, associated items and
public inherent methods are listed below their owner as `field`, `variant`,
`assoc-const`, `assoc-type` and `method`. Another public path to the same item,
such as a prelude entry or a module re-export, is listed as `reexport`.

Building the lists needs a nightly toolchain for rustdoc JSON:

```bash
python3 tools/api-lists.py --check
python3 tools/api-lists.py --write
```

CI runs `--check` and fails when an item disappears. After an intentional API
change, run `--write` and include the updated list in the same change.
