# Testing Strategy & Execution

This document outlines the testing strategy, test suites, and quality gates for `ufm`.

---

## 1. Running Test Suites

Run all unit tests and integration tests:

```bash
cargo test --all-targets
```

Run tests with verbose stdout output:

```bash
cargo test --all-targets -- --nocapture
```

Run static analysis and lints:

```bash
cargo clippy --all-targets
```

---

## 2. Test Coverage Breakdown

The test suite contains **54 automated tests** (44 unit tests + 10 integration tests) covering every critical subsystem:

### Format & Decoder Tests
- `test_ppm_all_variants`: Full Netpbm verification across P1 (ASCII PBM), P2 (ASCII PGM), P3 (ASCII PPM), P4 (Binary PBM), P5 (Binary PGM), P6 (Binary PPM), and P7 (PAM with alpha).
- `test_svg_rendering_and_dimensions`: Validates SVG parsing, intrinsic viewBox calculation, and scaled rasterization.
- `test_gif_animation_loading_and_tick`: Verifies multi-frame GIF decoding, timeline accumulator, and frame transitions.
- `test_load_png_bytes` & `test_sample_image_decoding`: Tests loading PNG and BMP sample images.

### Viewport & Transformation Tests
- `test_viewport_scaling_modes`: Verifies `full`, `shrink`, `crop`, and `none` aspect ratio calculations.
- `test_viewport_zoom`: Validates mouse-anchored and keyboard-centered logarithmic zoom math.
- `test_viewport_rotation_flip`: Tests clockwise 90-degree rotations, horizontal mirroring, and vertical flipping.

### Navigation & Playlist Tests
- `test_navigator_rel_navigation`: Tests next/prev with wrapped looping.
- `test_navigator_no_loop`: Tests boundary clamping when looping is disabled.
- `test_navigator_abs_navigation`: Tests 1-based and negative index addressing.
- `test_navigator_recursive_and_image_detection`: Validates recursive directory scanning and file extension filters.

### Keyboard & Command Engine Tests
- `test_parse_key_sequence`: Tests splitting multi-key chords like `gg`, `<Shift+G>`, and `<Ctrl+a>p`.
- `test_binds_single_and_multi_key`: Validates Trie prefix tree matching and pending actions.
- `test_binds_multiple_commands`: Tests semicolon-delimited compound command sequences.
- `test_app_full_command_suite`: End-to-end command dispatching covering `open`, `pan`, `zoom`, `rotate`, `flip`, `scaling`, `slideshow`, `background`, and `alias`.

### IPC Communication Tests
- `test_ipc_roundtrip`: Spawns a real UNIX domain socket listener, verifies `0600` permissions, connects via client stream, and verifies command delivery across threads.
- `test_ipc_oversized_line_rejected`: Ensures command lines exceeding 16 KiB are dropped safely.
- `test_private_tmp_socket_dir_permissions_and_ownership`: Verifies fallback `/tmp/ufm-$UID` directory is non-symlink, owner-matched, and `0700`.

### Headless Rendering & UI Lifecycle Tests
- `test_headless_cpu_display_list_scene_and_hidpi`: Rasterizes `App::record_scene` onto an Optics CPU canvas at 1× and 2× HiDPI scales and asserts exact pixel colors.
- `test_headless_ui_on_build_console_touchpad_and_overlay`: Drives `App::on_build` with headless `optics-ui` to verify touchpad pixel scrolling, colon console activation, and UTF-8 IME commits.
- `test_headless_app_full_lifecycle_scene_and_quit`: Exercises full `HeadlessApp` `on_start` / `on_build` / `on_record` / `on_stop` lifecycle, transparency cycling, console presentation, and clean quit.
- `test_bundled_sample_images_load_cleanly`: Verifies all 9 bundled sample assets decode with valid dimensions and frame counts.

---

## 3. Manual Testing & Exploratory Runbooks

For end-to-end interactive verification, visual inspection checklists, and live Wayland compositor verification scripts, consult the [Build & Run Guide](build-and-run.md#6-interactive-visual-verification-checklist).
