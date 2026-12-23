# Build & Run Guide

This guide covers building, running, visually verifying, and troubleshooting **unframed (`ufm`)** during local development.

---

## 1. Prerequisites & Workspace Layout

Before building, confirm your environment satisfies these requirements:

| Requirement | Details |
| :--- | :--- |
| **Rust Toolchain** | Rust 1.85+ with Cargo (`rustc --version`, `cargo --version`). |
| **Optics Native Libraries** | `Cargo.toml` pins a tagged `ming2k/optics` Git release and statically links Optics by default (`features = ["static"]`). Native libraries are discovered from system `pkg-config` or an uninstalled sibling build via `OPTICS_SOURCE_DIR` / `OPTICS_BUILD_DIR`. For cross-repo iteration against unpublished Optics changes, use the [Local Worktree](local-worktree.md) workflow. |
| **Wayland Compositor** | **Pure Wayland only** (`[INV-ARCH-01]`). An active Wayland session (`WAYLAND_DISPLAY` or `WAYLAND_SOCKET`) is required; X11 / XWayland is intentionally unsupported. |
| **Vulkan 1.3 Driver** | A working Vulkan ICD (e.g., Mesa RADV / ANV or NVIDIA Vulkan) for GPU-accelerated rendering via `optics-gfx`. |

Expected directory topology when building against a sibling Optics checkout:

```text
<workspace-parent>/
├── optics/            # Sibling Optics checkout (build/ or build-static-release/)
├── unframed/          # Primary worktree on main (canonical, static Optics)
└── unframed-local/      # Optional linked worktree on local (local Optics patch + dynamic link)
```

> **Note on Static vs. Dynamic Linking**:
> - **`main` (`unframed/`)** statically links `liboptics_*.a` by default so release binaries carry no runtime dependency on a pre-1.0 Optics SONAME. Pass absolute paths `OPTICS_SOURCE_DIR="$PWD/../optics" OPTICS_BUILD_DIR="$PWD/../optics/build"` if Optics is not installed system-wide.
> - **`local` (`unframed-local/`)** copies `.cargo/optics-local.toml` to `.cargo/config.toml`, patching Optics crates to `../optics/crates/*` and setting `OPTICS_DYNAMIC=1`. `build.rs` relays `DEP_OPTICS_APP_RS_RPATHS` to embed local search paths so you do **not** need to export `LD_LIBRARY_PATH`. See [Local Worktree](local-worktree.md).

---

## 2. Building the Project

### Debug Build (Fastest Iteration)

```bash
cargo build
```

### Release Build (Optimized Rendering & Benchmarks)

```bash
cargo build --release
```

### Binaries Produced

`Cargo.toml` defines four binaries, with `default-run = "ufm"`:

| Binary | Role |
| :--- | :--- |
| `ufm` | Canonical Wayland image viewer (default target for `cargo run`). |
| `unframed` | Alias binary invoking the same entry point as `ufm`. |
| `ufm-msg` | IPC client utility for sending commands to a running `ufm` instance. |
| `unframed-msg` | Alias for `ufm-msg`. |

### Local Installation (Optional)

To build release binaries with statically linked Optics (verifying via `readelf` that no shared `liboptics_*.so` or non-system `RPATH` is embedded) and install them along with the `.desktop` entry and default config into `~/.local` (or `/usr/local` as root):

```bash
./scripts/install.sh
# Custom prefix:
./scripts/install.sh --prefix "$HOME/.local"
# Uninstall later:
./scripts/install.sh --uninstall
```

If a sibling `../optics` checkout is present, `scripts/install.sh` automatically compiles release static archives in `../optics/build-static-release` before running `cargo build --locked --release`.

---

## 3. Running Directly with `cargo run`

Because `default-run = "ufm"` is configured in `Cargo.toml`, `cargo run -- <args>` runs `ufm` directly. The repository ships a curated [`samples/`](../../samples/README.md) directory so you can verify rendering immediately after building.

### 3.1 Browse All Bundled Sample Images

```bash
# Open all sample images with the OSD overlay enabled (-d)
cargo run -- -d samples

# Same in release mode for full Vulkan frame pacing performance
cargo run --release -- -d samples
```

Navigate through the playlist with `]` / `Right` (next), `[` / `Left` (previous), `gg` (first), `Shift+G` (last), and press `q` to quit.

### 3.2 Targeted Feature Verification Commands

| What to Verify | Command | Interactive Checks |
| :--- | :--- | :--- |
| **SVG Vector & HiDPI** | `cargo run -- -d samples/01_vector_showcase.svg` | Zoom in/out (`+` / `-` / mouse wheel) and verify crisp edges; press `r` to reset. |
| **Premultiplied Alpha & Backing Modes** | `cargo run -- -d -B checks-light samples/02_alpha_checkerboard.png` | Press `b` repeatedly to cycle `checks-light` → `checks-dark` → `white` → `black` → `off`. |
| **Scaling, Rotation, Flip & Pan** | `cargo run -- -d samples/03_color_calibration.png` | Press `s` (`none`/`shrink`/`full`/`crop`), `Ctrl+r` (rotate 90°), `a` (1:1), `h/j/k/l` or mouse-drag to pan, `:flip horizontal`. |
| **Pixel Art Upscaling Filter** | `cargo run -- -d -u nearest_neighbour samples/04_pixel_art_32x32.png` | Press `Shift+S` to compare `nearest_neighbour` (sharp pixels) vs `linear` (bilinear blur). |
| **Animated GIF Playback** | `cargo run -- -d samples/05_animation_spinner.gif` | Watch smooth 12-frame loop; press `Space` to pause/resume and `.` to step frame-by-frame. |
| **JPEG Smooth Gradients** | `cargo run -- -d samples/06_smooth_landscape.jpg` | Verify smooth twilight gradient rendering without banding or artifacts. |
| **Netpbm P3 & P7 (Alpha)** | `cargo run -- -d samples/07_netpbm_p3_ascii.ppm samples/08_netpbm_p7_alpha.pam` | Switch between P3 ASCII PPM and P7 RGBA PAM; press `b` on the PAM image to verify alpha. |
| **WebP with Transparency** | `cargo run -- -d samples/09_webp_transparency.webp` | Verify lossless WebP decoding and alpha compositing. |
| **Slideshow Timer** | `cargo run -- -d -t 2 samples` | Auto-advances every 2 seconds; press `t` / `Shift+T` to adjust delay dynamically. |
| **Stdin Raw Byte Streaming** | `cat samples/07_netpbm_p3_ascii.ppm \| cargo run -- -d -` | Verifies `-` raw image streaming from `stdin`. |
| **Piped Path List** | `find samples -maxdepth 1 -type f \| sort \| cargo run -- -d` | Verifies newline-delimited path ingestion from `stdin`. |
| **Custom Window Geometry** | `cargo run -- -W 960 -H 640 -d samples` | Launches with an explicit 960×640 logical window size. |

---

## 4. Testing IPC Control Locally

Each running `ufm` instance binds a UNIX domain socket at `$XDG_RUNTIME_DIR/ufm-$PID.sock`.

1. Launch `ufm` in one terminal (or background it) and note its PID:
   ```bash
   cargo run -- -d samples &
   UFM_PID=$!
   ```
2. Send remote commands via `ufm-msg`:
   ```bash
   cargo run --bin ufm-msg -- "$UFM_PID" next
   cargo run --bin ufm-msg -- "$UFM_PID" "rotate by 90"
   cargo run --bin ufm-msg -- "$UFM_PID" "zoom 1.5"
   cargo run --bin ufm-msg -- "$UFM_PID" reset
   cargo run --bin ufm-msg -- "$UFM_PID" quit
   ```

---

## 5. Verification Gates & Automated Tests

Before committing or declaring a task complete, run the standard verification gates:

```bash
# 1. Lint all crates, binaries, and tests
cargo clippy --all-targets

# 2. Run all unit and integration tests (including headless CPU rasterization & sample decoding)
cargo test --all-targets
```

### Additional Test Scripts

- **Generate Extended Temporary Fixtures** (SVG, P1–P7 Netpbm, minimal PNG/GIF in `/tmp/ufm-fixtures`):
  ```bash
  ./tools/generate_test_fixtures.sh /tmp/ufm-fixtures
  cargo run -- -d /tmp/ufm-fixtures
  ```
- **Live Compositor Verification** (requires an active Wayland session with `tessera` screenshot support and a release build):
  ```bash
  cargo build --release
  ./tools/verify_live_run.sh
  ```

---

## 6. Interactive Visual Verification Checklist

When modifying rendering, viewport math, input handling, OSD layout, or animations, run `cargo run -- -d samples` and confirm:

- [ ] **Window & HiDPI**: Crisp image and OSD text at both 1× and fractional/2× display scale.
- [ ] **Transparency & Alpha**: On `02_alpha_checkerboard.png`, `b` cycles all 5 backing modes cleanly with no dark fringes around semi-transparent edges.
- [ ] **Pixel Art vs Bilinear**: On `04_pixel_art_32x32.png`, `Shift+S` visibly switches between sharp pixel edges and smooth interpolation.
- [ ] **Animation Pacing**: On `05_animation_spinner.gif`, frames advance smoothly; `Space` pauses CPU/GPU activity; `.` advances one frame at a time.
- [ ] **Console & Completion**: Press `:`, type `rot`, press `Tab` to auto-complete `rotate`, run `rotate by 90`, and press `Esc` to dismiss.
- [ ] **Clean Exit**: Press `q` and verify the process exits with code `0` and removes `$XDG_RUNTIME_DIR/ufm-$PID.sock`.

---

## 7. Troubleshooting

### `ufm: Wayland connection required (WAYLAND_DISPLAY is not set). X11 is not supported.`
- `ufm` intentionally does not link or fall back to X11/XWayland. Run it from a Wayland compositor session (Sway, Hyprland, River, GNOME Wayland, KDE Plasma Wayland, etc.) where `WAYLAND_DISPLAY` or `WAYLAND_SOCKET` is exported.
- Headless unit/integration tests (`cargo test --all-targets`) do **not** require a Wayland display.

### Optics Build Script Cannot Find Native Libraries
- On `main`, install the matching tagged Optics libraries system-wide or point Cargo at a compiled sibling checkout:
  ```bash
  OPTICS_SOURCE_DIR="$PWD/../optics" OPTICS_BUILD_DIR="$PWD/../optics/build" cargo check --locked
  ```
- In `../unframed-local`, verify `.cargo/config.toml` exists (copied from `.cargo/optics-local.toml`) and `meson compile -C ../optics/build` has been run. See [Local Worktree](local-worktree.md).

### Vulkan Initialization Errors
- Verify a Vulkan 1.3 driver is installed (`vulkaninfo --summary`). On Linux with Mesa, install `mesa-vulkan-drivers` (Debian/Ubuntu) or `vulkan-radeon` / `vulkan-intel` (Arch).

### Stale IPC Socket Files
- Normal exit (`q` or `:quit`) automatically unlinks `$XDG_RUNTIME_DIR/ufm-$PID.sock`. If a process was terminated with `SIGKILL`, remove leftover socket files with `rm -f "${XDG_RUNTIME_DIR:-/tmp/ufm-$(id -u)}"/ufm-*.sock "${XDG_RUNTIME_DIR:-/tmp/ufm-$(id -u)}"/unframed-*.sock`.
