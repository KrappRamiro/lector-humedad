# Angle: Rust standards and conventions

Sources: the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/checklist.html), the Rust Reference, the `std` docs, the Cargo Book, and the Rust Design Patterns book with its antipatterns.

## Owns

- **Types and API:** naming, standard traits, newtypes, and invalid states that the types still allow (repeated names, unchecked IDs). Visibility wider than needed.
- **Errors:** lost or swallowed errors, source chains, messages.
- **Loops:** no single-character variables such as `i` and `j`. Iterators, or a clear name.
- **Ownership:** needless clones and allocations, `Cell`, `RefCell` and `Mutex`, `Send` and `Sync`.
- **Async:** cancellation safety of each future inside `select` or `with_timeout`, blocking calls in an `async fn`, borrows held across `await`.
- **Unsafe:** each block's soundness, and whether its SAFETY comment matches the C code.
- **Panics:** `expect`, indexing, overflow, `as` casts that truncate.
- **Cargo:** features, resolver, lints, dependencies, serde use.
- **Comments, docs and tests:** comments that state something false, examples that go against the function's own advice, tests that can't fail, promises in docs with no test.

## Belongs to others

- ESP-IDF options and driver settings: esp32.
- Watchdog policy, sensors, fault handling: embedded.
