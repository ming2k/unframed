# Bundled Sample Images

These lightweight sample images are included so users and developers can immediately launch **unframed (`ufm`)** via `cargo run` and visually verify every major rendering and playback feature.

## Quick Launch

```bash
# Browse all sample images with the OSD overlay enabled
cargo run -- -d samples

# Browse in release mode
cargo run --release -- -d samples

# Start a 2-second slideshow across all samples
cargo run -- -d -t 2 samples
```

## Sample Inventory

| File | Format | Resolution | Primary Features Verified |
| :--- | :--- | :--- | :--- |
| `01_vector_showcase.svg` | SVG | 800×600 | `resvg` / `usvg` vector rasterization, gradients, transparency, arbitrary zoom (`+` / `-`) |
| `02_alpha_checkerboard.png` | PNG (RGBA) | 512×384 | Premultiplied alpha compositing (`SRC_OVER`) and transparency backing cycle (`b`) |
| `03_color_calibration.png` | PNG (RGB) | 640×480 | Color bars, RGB/grayscale ramps, scaling modes (`s`), rotation (`Ctrl+r`), flip, pan |
| `04_pixel_art_32x32.png` | PNG (RGBA) | 32×32 | Upscaling filter toggle (`Shift+S`: `linear` ↔ `nearest_neighbour`) and 1:1 view (`a`) |
| `05_animation_spinner.gif` | GIF (12 frames) | 256×256 | Multi-frame animation timeline, pause/resume (`Space`), single-frame step (`.`) |
| `06_smooth_landscape.jpg` | JPEG | 640×400 | JPEG decoding and smooth tonal gradients |
| `07_netpbm_p3_ascii.ppm` | Netpbm P3 | 64×48 | ASCII PPM decoder and crisp upscaling |
| `08_netpbm_p7_alpha.pam` | Netpbm P7 | 64×64 | Binary PAM decoder with RGBA alpha channel |
| `09_webp_transparency.webp` | WebP (RGBA) | 400×300 | Lossless WebP decoding with alpha transparency |

For full build, run, IPC testing, and troubleshooting instructions, see [`docs/dev/guides/build-and-run.md`](../docs/dev/guides/build-and-run.md).
