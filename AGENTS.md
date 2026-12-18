# Noctune — Engineering & Agent Rules

## Core Discipline
- Understand the exact user request and existing code before editing; never guess APIs or silently add unrequested abstractions.
- Keep edits surgical and scoped to the task — do not refactor or "tidy" unrelated code.
- Before claiming any task is complete, run and verify:
  - `cargo clippy --workspace --exclude noctune-mobile --all-targets -- -D warnings`
  - `cargo test --workspace --exclude noctune-mobile`
- Never silence warnings with `#[allow(...)]` in non-mobile crates — fix the root cause instead.

## Rust & Safety Guidelines
- Propagate errors with `?` or handle them explicitly (`match` / `if let`); never add `.unwrap()`, `todo!()`, `unimplemented!()`, or `dbg!()` in production code (enforced by `[workspace.lints.clippy]`).
- Never silently discard fallible results with `let _ = ...` unless failure is genuinely benign and documented.
- Be careful with slice/vec indexing on dynamic data — prefer `.get(...)` / iterators over unchecked `[i]`.
- For audio/FFI/IPC (`noctune-audio`, `noctune-os-media`, `neural_worker`): keep audio callbacks lock-free and allocation-free, validate `unsafe` boundaries and invariants, and reap spawned child processes cleanly.
- Use variable shadowing to scope clones passed into `async move` blocks instead of cluttering outer scopes.
- Comments explain **why** (non-obvious invariants/workarounds), never narrate **what** the next line does.

## GPUI Guidelines (v0.3)
- Never invent GPUI/CSS/React methods by analogy — inspect real signatures in the crate or `~/.cargo/registry/src/.../gpui-0.3.0/` first.
- All entity access and rendering happen on the foreground thread (`App` / `Context<T>`). Never nest `Entity::update` on an already-mutably-borrowed entity; always use the inner `cx` inside update closures.
- Store, `.await`, or `.detach()` every `Task<R>` returned by `cx.spawn` / `cx.background_executor().spawn` — dropping a `Task` cancels it immediately.
- Use stable `ElementId` values and remember that `gpui::img(...)` requires `.rounded(...)` / `.rounded_full()` on the `Img` itself (parent `overflow_hidden()` clips to a rectangle only).
- Keep cached views (`Entity::cached`) clean of per-frame dirtying; native window controls and high-frequency overlays belong outside cached subtrees.
- In interactive elements with both LMB and RMB actions, verify hitbox layering, `cx.stop_propagation()`, and coordinate spaces (`ev.position` vs overlay insets) across all layouts (`Classic`, `RightPlayer`, `MobileHub`).
