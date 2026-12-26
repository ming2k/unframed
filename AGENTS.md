# Agent Directives & Architecture Topology

This document specifies the operational guardrails, mental model, and invariant constraints for AI agents and human engineers developing and maintaining **unframed (`ufm`)**.

---

## 1. Operational Guardrails

- **Prohibited Git Commands**: NEVER execute destructive commands such as `git reset --hard` (unless explicitly instructed), `git branch -D`, or force pushes.
- **Process Termination**: Any spawned processes (testing loops, benchmarks) MUST be finite and self-terminating. Never leave hanging IPC daemon loops.
- **Strict Verification Gate**: Always verify code changes with `cargo clippy --all-targets -- -D warnings`, `cargo fmt --all -- --check`, and `cargo test --all-targets` before declaring any task complete.
- **Dual-Worktree Hygiene**: Never commit `.cargo/config.toml` or a locally patched `Cargo.lock` onto `main`. See [`docs/dev/guides/local-worktree.md`](docs/dev/guides/local-worktree.md).

---

## 2. Core Mental Model & Subsystem Boundaries

`ufm` is a Wayland-native image viewer built on the **Optics** (`optics-app`, which re-exports `optics-window`, `optics-gfx`, and `optics-ui`) graphics stack.

```text
Application Entry (ufm / unframed -> src/lib.rs)
  ├── Platform Shell (optics-app / optics-window)
  │     ├── Native Wayland (xdg-shell, static-frame gating, deadline wakes)
  │     └── Input Routing (keyboard, text-input-v3 IME, drag, scroll, DnD)
  ├── 2D Drawing Canvas (optics-gfx)
  │     ├── Vulkan 1.3 DisplayList Encoder (Encoder -> DisplayList)
  │     ├── Samplers (Linear bilinear, NearestNeighbour pixel art)
  │     └── COW GPU Image Allocation & Headless CPU Rasterizer
  ├── Immediate-Mode UI (optics-ui)
  │     ├── OSD Overlay Banner (format, zoom, dimensions, index)
  │     └── Interactive Command Console (: prompt, line editing, tab completion)
  ├── Image Processing Subsystem
  │     ├── Format Router & Decoder (image crate)
  │     ├── Vector Rasterizer (resvg / usvg)
  │     ├── Netpbm Decoder (P1 ~ P7 PAM)
  │     └── Animated Multi-Frame Engine (GIF / Animated WebP timeline)
  ├── Navigation & Viewport Subsystem
  │     ├── Playlist Navigator (directory traversal, dedup, loop)
  │     └── Viewport Math (aspect fit, shrink, crop, center, pan, rotate, flip)
  └── Inter-Process Communication
        ├── UNIX Domain Socket Listener (ufm-$PID.sock, unframed-$PID.sock)
        └── Companion Tools (ufm-msg, unframed-msg)
```

---

## 3. Authoritative System Invariants

See [`docs/dev/standards/invariants.md`](docs/dev/standards/invariants.md) for the complete catalog (`[INV-ARCH-01]` through `[INV-ARCH-08]`):

1. **`[INV-ARCH-01]` Pure Wayland Guarantee**: Zero X11/XCB/GLX/Cairo dependencies; requires `WAYLAND_DISPLAY` or `WAYLAND_SOCKET` at startup (`src/lib.rs`).
2. **`[INV-ARCH-02]` Optics Graphics Substrate**: Windowing, drawing, and UI chrome flow strictly through `optics-app`.
3. **`[INV-ARCH-03]` Premultiplied GPU Alpha**: All pixel buffers uploaded to `optics_app::gfx::Image` use premultiplied RGBA8 (while `optics_gfx_color` values use straight sRGB).
4. **`[INV-ARCH-04]` HiDPI Buffer Scale Compensation**: `Encoder` drawing operations apply `host.scale()` in `on_record`.
5. **`[INV-ARCH-05]` Socket IPC Contract**: Owner-only (`0600`) UNIX domain sockets bound to `$XDG_RUNTIME_DIR/ufm-$PID.sock` (or `/tmp/ufm-$UID/ufm-$PID.sock`).
6. **`[INV-ARCH-08]` Retained Frame Cache & Lazy GPU Upload**: Decoded CPU frames are uploaded to GPU VRAM only when `gpu_needs_upload` is asserted.

---

## 4. Documentation Standards

All repository documentation adheres to the **Diátaxis framework** (see [`docs/dev/standards/documentation.md`](docs/dev/standards/documentation.md)):
- `docs/tutorials/`: Learning-oriented guides for new users.
- `docs/how-to/`: Task-oriented guides solving specific problems.
- `docs/reference/`: Information-oriented technical descriptions (CLI, commands, config, formats, IPC).
- `docs/explanation/`: Understanding-oriented architectural discussions.
- `docs/adr/`: Architectural Decision Records documenting immutable decision history.
- `docs/dev/`: Developer, contributor, and subsystem specifications (never linked from public Diátaxis docs).
