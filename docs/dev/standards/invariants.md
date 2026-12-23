# Core System Invariants

This document catalogs the authoritative system invariants enforced across Unframed (`ufm`).

---

## Invariant Catalog

| Invariant ID | Name | Description | Verification Method |
| :--- | :--- | :--- | :--- |
| `[INV-ARCH-01]` | **Pure Wayland Guarantee** | The binary requires Wayland and will not execute under pure X11 without a compositor display socket. | Checked on startup in `src/lib.rs`. |
| `[INV-ARCH-02]` | **Optics Graphics Substrate** | Windowing, drawing, and UI chrome flow strictly through `optics-app` (`optics-window`, `optics-gfx`, and `optics-ui`). | Crate dependency gates in `Cargo.toml`. |
| `[INV-ARCH-03]` | **Premultiplied GPU Alpha** | Textures uploaded to `optics_app::gfx::Image` must have premultiplied alpha applied (while `optics_gfx_color` values use straight sRGB per Optics ADR-0211). | Verified in `image_loader::premultiply_rgba` and `src/image_loader.rs` tests. |
| `[INV-ARCH-04]` | **HiDPI Buffer Scale Compensation** | `optics_app::gfx::Encoder` drawing operations are scaled by `record_host.scale()`. | Checked in `on_record` and `test_headless_cpu_display_list_scene_and_hidpi`. |
| `[INV-ARCH-05]` | **Socket IPC Contract** | The IPC listener binds owner-only (`0600`) `ufm-$PID.sock` and `unframed-$PID.sock` sockets for external tooling. | Verified in `src/ipc.rs` unit tests. |
| `[INV-ARCH-06]` | **Vector Resolution Independence** | SVG files are rendered via `resvg`/`usvg` with full antialiasing and dimension caps. | Verified in `src/svg.rs` and `tests/integration_tests.rs`. |
| `[INV-ARCH-07]` | **Netpbm Completeness** | P1 through P7 PAM formats are parsed with whitespace, comment, and bounds resilience. | Verified in `src/ppm.rs` and `tests/integration_tests.rs`. |
| `[INV-ARCH-08]` | **Retained Frame Cache & Lazy GPU Upload** | Pixel uploading is decoupled from frame drawing; GPU texture synchronization occurs strictly on dirty flags (`gpu_needs_upload`). | Checked in `App::on_record` and `unchanged_selection_preserves_view`. |
