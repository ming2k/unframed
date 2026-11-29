# The Optics Graphics Stack: Pure Wayland & Vulkan Dynamic Rendering

This article explains the technical rationale behind choosing the **Optics** stack (`optics-app` + `optics-window` + `optics-gfx` + `optics-ui`) as Unframed's rendering and platform foundation, and why legacy X11 abstractions were completely omitted.

---

## 1. The Cost of Legacy X11 Abstractions

Desktop Linux image viewers historically relied on X11 or dual-stack frameworks (SDL2, GTK, Qt) that maintained backwards compatibility with the X Window System. In modern Wayland environments, this architectural debt incurs significant penalties:

1. **XWayland Overhead & Memory Amplification**: Running under XWayland introduces an unnecessary translation layer where X11 protocol requests are mapped to Wayland surfaces, increasing memory consumption and introducing input latency.
2. **Display Tearing & Uncontrolled Pacing**: The X11 core protocol lacks modern frame pacing primitives, leading to visual tearing or reliance on synchronous XSync extensions that stall the CPU.
3. **Multi-DPI Scaling Fragility**: Mixed-DPI multi-monitor setups (e.g. 4K laptop display paired with 1440p desktop monitors) frequently cause blurred bitmap scaling under X11 bridges.
4. **Binary Bloat & Library Churn**: Retained-mode toolkits bundle Megabytes of layout engines, accessibility trees, and widget themes that have no bearing on a high-performance image viewer.

By shedding all X11 code and dependencies ([ADR-0001](../adr/0001-wayland-exclusive-architecture-and-x11-elimination.md)), Unframed targets modern Wayland compositors (Sway, Hyprland, GNOME Wayland, KDE Plasma Wayland, River) directly.

---

## 2. The Three Pillars of Optics

Unframed unifies its platform shell, GPU canvas, and UI presentation under the **Optics** suite ([ADR-0002](../adr/0002-optics-graphics-stack-unification.md)):

```text
┌────────────────────────────────────────────────────────────────────────┐
│                              Application                               │
│                                unframed                                │
└───────────────────┬────────────────────────────────┬───────────────────┘
                    │                                │
                    ▼                                ▼
┌───────────────────────────────────────┐ ┌──────────────────────────────┐
│     optics-app / optics-window        │ │          optics-ui           │
│   Pure Wayland Shell & Event Loop     │ │   Immediate-Mode HUD & OSD   │
└───────────────────┬───────────────────┘ └──────────────┬───────────────┘
                    │                                    │
                    └─────────────────┬──────────────────┘
                                      ▼
┌────────────────────────────────────────────────────────────────────────┐
│                              optics-gfx                                │
│       Vulkan 1.3 Dynamic Rendering Canvas, DisplayList & Samplers      │
└─────────────────────────────────────┬──────────────────────────────────┘
                                      ▼
┌────────────────────────────────────────────────────────────────────────┐
│                         Hardware / Compositor                          │
│             Vulkan Driver (RADV / ANV / NVIDIA) & Wayland DRM          │
└────────────────────────────────────────────────────────────────────────┘
```

---

## 3. `optics-window` & `optics-app`: Direct Wayland Shell & Frame Pacing

`optics-window` (joined to `optics-ui` by `optics-app`) acts as the native Wayland client substrate:
- **`xdg-shell` Integration**: Negotiates window states (`xdg_toplevel`), handles compositor resize requests, manages maximize/minimize states, and controls fullscreen transitions without external helper daemons.
- **Display-Driven Event Loop**: Instead of busy-waiting or arbitrary `sleep()` loops, `optics-window` utilizes Wayland frame callbacks (`wl_surface.frame`), static-frame skipping (`record_mark_static()`), and one-shot timer wakes (`schedule_wake_ms()`).
- **Deterministic Lifecycle**: `optics-app` invokes `on_start` after Vulkan device creation and `on_stop` before device teardown, guaranteeing deterministic GPU resource lifetimes.

---

## 4. `optics-gfx`: Hardware-Accelerated Vulkan 1.3 2D Canvas & Display Lists

Rather than using legacy OpenGL with its global state machine and driver heuristics, `optics-gfx` builds directly upon Vulkan 1.3:
- **Vulkan Dynamic Rendering**: `optics-gfx` leverages modern Vulkan dynamic rendering (`VK_KHR_dynamic_rendering`), timeline semaphores, and bindless descriptors, eliminating traditional `VkRenderPass` and `VkFramebuffer` boilerplate.
- **Immutable Display Lists (`Encoder` → `DisplayList`)**: Host canvas drawing is recorded into an immutable display list on the UI thread and submitted on the presentation pipeline.
- **Dynamic Texture Management**: Decoded images are uploaded into GPU device-local memory as `optics_gfx::Image` textures, with automatic copy-on-write (COW) snapshots and in-place `Image::update_region` updates for animated frames.
- **Dedicated Sampler Descriptors**:
  - `Linear` Sampler: Bilinear filtering configured with clamp-to-edge addressing.
  - `Nearest` Sampler: Point sampling for pixel art and icon analysis.

---

## 5. `optics-ui`: Immediate-Mode UI Simplicity

Traditional retained-mode GUI toolkits maintain complex scene graphs, layout solvers, and dirty-rectangle invalidation trees. For an image viewer, this introduces synchronization bugs where UI state diverges from image state.

`optics-ui` resolves this via the immediate-mode paradigm:
- **Single-Pass Evaluation**: Every frame, the OSD overlay and console bar are evaluated on-demand from current application state.
- **Vector Antialiased Text**: Glyphs are rasterized and blended directly on top of the image canvas with sub-pixel precision.
- **Zero Layout Jitter**: Text elements compute their bounding boxes dynamically, ensuring HUD elements never glitch, flicker, or lag behind image pans and resizes.
