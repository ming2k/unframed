# Explanation: Wayland & Optics Pipeline

This document explains the frame execution model, display pacing, and HiDPI handling in `ufm`.

---

## 1. The Per-Frame Life Cycle

Each frame driven by `optics-app` / `optics-window` executes in two strictly ordered phases (bracketed by one-shot `on_start` and `on_stop` lifecycle hooks):

```text
[Input Events Accumulated from Wayland compositor]
                      │
                      ▼
            Phase 1: on_build()
      - Drain IPC channel commands
      - Process keyboard shortcuts & console input (via optics_app::Input)
      - Handle mouse drag (pan), discrete wheel (scroll) and touchpad (scroll_pixels) zoom
      - Check file modification timestamps
      - Tick GIF/WebP animation & slideshow timers
      - Render UI Chrome via optics_app::ui (Overlay & Console)
      - Decide display cadence:
          * If needs_redraw || gpu_needs_upload: record & present;
            arm schedule_wake_ms() or request_animation_frame() if timer active
          * Else: record_mark_static();
            arm schedule_wake_ms() if timer active
                      │
                      ▼
            Phase 2: on_record()
      - Upload pending frame via Image::update_region (COW) / Image::from_bytes
      - Apply HiDPI scale factor: enc.scale(scale, scale)
      - Record background (Solid or Checks) into optics_app::gfx::Encoder
      - Transform encoder (translate center, scale, mirror, rotate)
      - Record culled transparency grid & sampled image quad
      - Restore encoder -> published as immutable DisplayList
                      │
                      ▼
[GPU Submit -> Present to Wayland Compositor (wp_presentation / xdg_surface)]
```

---

## 2. Low-Power Idle vs Active Animation

Traditional image viewers either poll continuously (burning GPU power) or block on socket events (dropping animation frames).

`ufm` combines `optics-window`'s precision cadence model:
- **Low-Power Idle**: When an image is loaded and static, `ufm` signals `optics_app::window::record_mark_static()`. The backend skips the entire record → clear → submit → present cycle, achieving 0% GPU utilization while idle.
- **Deadline-Driven Animation & Slideshow**: When playing an animated GIF/WebP or advancing a slideshow, `ufm` computes the exact millisecond deadline to the next frame/slide and calls `optics_app::window::schedule_wake_ms(ms)` (falling back to `optics_app::window::request_animation_frame()` for sub-16ms cadences), avoiding unnecessary high-refresh spinning between discrete frames.

---

## 3. HiDPI & Buffer Scale Handling

Wayland compositors negotiate buffer scaling via `wl_surface.preferred_buffer_scale`.

- Window dimensions and mouse inputs are in **logical coordinates**.
- Vulkan swapchain framebuffers operate in **physical device pixels**.

In `on_record()`, `ufm` wraps recording in:
```rust
let scale = host.scale();
let mut enc = host.encoder();
enc.save();
enc.scale(scale, scale);
// Record in logical coordinates (0.0 to win_w, win_h)
enc.restore();
```
This guarantees that viewport centering, mouse panning, and checkerboard tiles remain identical in logical visual proportion regardless of whether the output is a 1x 1080p monitor or a 2x 4K HiDPI laptop display.
