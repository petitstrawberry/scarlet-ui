# Migrating to 2.0

What is gone since 1.0, and what to write instead.

## The legacy Scarlet runtime

The feature `legacy-scarlet-std` is gone from every crate, and with it the
support for `no_std` applications that get their runtime from the `scarlet-std`
crate. ScarletUI always uses Rust's own `std`, on Scarlet too.

Before:

```toml
scarlet-ui = { path = "crates/scarlet-ui", default-features = false, features = ["legacy-scarlet-std", "platform-sws"] }
```

Now:

```toml
scarlet-ui = { path = "crates/scarlet-ui", default-features = false, features = ["std", "platform-sws"] }
```

In the application, remove `#![no_std]` and `extern crate scarlet_std as std;`,
and build it for a Scarlet target with `std`, such as `aarch64-unknown-scarlet`
or `riscv64gc-unknown-scarlet`.

Applications that already use `std` change nothing. The feature `std` is still
accepted, but turns on nothing: leaving it out has no effect.
