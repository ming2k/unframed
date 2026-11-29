# Explanation: Architecture Overview

`ufm` is constructed as a modern, memory-safe, hardware-accelerated image viewing engine written in Rust on top of the **Optics** graphics foundation.

---

## 1. Design Motivation

Traditional image viewers often carry significant historical baggage:
- Manual memory management across asynchronous decoders, bitmap pools, and format structs.
- Divergent platform window backends and legacy X11 protocol glue.
- Direct Cairo and GLX rendering, which suffers from tearing or software rasterization overhead on modern compositors.
- Fragile string parsing and C pointer juggling for IPC and key bindings.

Building `ufm` from the ground up in Rust provides:
- **Compile-Time Memory Safety**: Eliminates use-after-free, double-free, and data races.
- **Modern Hardware Acceleration**: Direct Vulkan 1.3 2D canvas and immutable display lists via `optics-gfx`.
- **Pure Wayland Focus**: Zero lines of legacy display server glue.
- **Robust Extensibility**: Rust's ecosystem provides production-grade decoders (`resvg`, `image`) without fragile external C library dependencies.

---

## 2. Optics Subsystem Demarcation

`ufm` integrates four orthogonal crates from `optics`:

```text
               ┌───────────────────────────────┐
               │         ufm Runtime           │
               └───────────────┬───────────────┘
                               │
       ┌───────────────────────┼───────────────────────┐
       ▼                       ▼                       ▼
┌──────────────────┐   ┌──────────────────┐   ┌──────────────────┐
│ optics-app /     │   │    optics-gfx    │   │    optics-ui     │
│ optics-window    │   │ Vulkan 1.3 Canvas│   │ Immediate-Mode   │
│ (Wayland,        │   │ (DisplayList,    │   │ UI Chrome        │
│  Event Loop)     │   │  Samplers, COW)  │   │ (OSD, Console)   │
└──────────────────┘   └──────────────────┘   └──────────────────┘
```

1. **`optics-app` & `optics-window` (Application & Platform Shell)**:
   - Owns the native Wayland window (`xdg_toplevel`) and deterministic `on_start`/`on_stop` GPU lifecycle.
   - Dispatches the per-frame event loop with static-frame gating (`record_mark_static`) and deadline wakes (`schedule_wake_ms`).
   - Merges pointer motion, dragging, wheel, and keyboard inputs into an atomic per-frame `Input` snapshot.
2. **`optics-gfx` (Rendering Engine)**:
   - Vulkan 1.3 2D Canvas and immutable CPU-recorded `Encoder` → `DisplayList` pipeline (plus CPU rasterizer for headless pixel testing).
   - Fast GPU texture upload via `Image::from_bytes` and in-place COW `Image::update_region` for animated frames.
   - Affine transformation matrices (rotation, translation, scaling) executed on the GPU.
3. **`optics-ui` (UI Chrome)**:
   - Evaluates immediate-mode widgets inside `on_build`.
   - Renders the OSD metrics banner and the command console overlay.
