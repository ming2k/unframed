# Viewport Transforms and Coordinate Spaces

This article explains the mathematical foundation of Unframed's viewport transformation engine, covering scaling modes, orientation matrices, and cursor-pinned zooming geometry.

---

## 1. Coordinate Spaces

Rendering an image requires projecting pixels from local texture memory to the Wayland window surface. Unframed defines two distinct coordinate spaces:

```text
┌─────────────────────────┐          ┌───────────────────────────────────┐
│       Image Space       │          │           Window Space            │
│  Natural dimensions:    │  ──────► │  Compositor surface:              │
│  (0, 0) to (W_img, H_img)│          │  (0, 0) to (W_win, H_win)         │
└─────────────────────────┘          └───────────────────────────────────┘
```

1. **Image Space**: The unscaled, intrinsic pixel grid of the decoded bitmap or vector viewport: `(x_img, y_img) ∈ [0, W_img] × [0, H_img]`.
2. **Window Space**: The active surface coordinates allocated by the Wayland compositor via `xdg_toplevel`: `(x_win, y_win) ∈ [0, W_win] × [0, H_win]`.

---

## 2. Scaling Modes

The formulas below describe an unrotated image. After rotation, fit and shrink use the projected dimensions of the image. Crop projects the window onto the image axes so even the corners remain covered.

Automatic scaling follows window size changes. After manual zoom or pan, resizing preserves the scale and the image point under the window center, subject to keeping the image visible.

### 2.1 `None` (Actual Size)
Preserves 1:1 pixel mapping:
$$S = 1.0$$

### 2.2 `Shrink` (Scale Down Only)
Downscales images that exceed the window boundary, but never enlarges images that are smaller than the window:
$$S = \min\left(1.0, \frac{W_{\text{win}}}{W_{\text{img}}}, \frac{H_{\text{win}}}{H_{\text{img}}}\right)$$

### 2.3 `Full` (Fit Window)
Scales the image up or down such that the entire image is visible inside the window bounds while preserving aspect ratio:
$$S = \min\left(\frac{W_{\text{win}}}{W_{\text{img}}}, \frac{H_{\text{win}}}{H_{\text{img}}}\right)$$

### 2.4 `Crop` (Fill Window)
Scales the image such that the entire window surface is covered, cropping any overflowing edges while preserving aspect ratio:
$$S = \max\left(\frac{W_{\text{win}}}{W_{\text{img}}}, \frac{H_{\text{win}}}{H_{\text{img}}}\right)$$

---

## 3. Rotation and Mirroring

Unframed supports arbitrary clockwise rotation (commonly in 90-degree increments via `rotate by 90`) and horizontal/vertical flipping:

- **Rotation**: Applied around the rendered image center in the `optics_app::gfx::Encoder` transform stack (`enc.translate(cx, cy)` → `enc.scale(...)` → `enc.rotate(rad)` → `enc.translate(-scaled_w * 0.5, -scaled_h * 0.5)`).
- **Horizontal Flip**: Toggles `viewport.mirrored`, negating the X scale axis around the image center.
- **Vertical Flip**: Toggles `viewport.mirrored` and rotates by `-180°`, composing cleanly with arbitrary rotations.
- **Inverse-Affine Culling**: Before drawing image-bound transparency checkerboards, `compute_local_viewport_aabb` applies the inverse translation, mirror, and rotation to the four window corners so only tiles intersecting the visible viewport are recorded.

---

## 4. Mouse-Centered Zoom Pinning

When a user zooms in or out using the mouse scroll wheel, intuitive interaction dictates that the specific image feature directly beneath the mouse cursor must remain stationary under the cursor.

Let $(C_x, C_y)$ represent the cursor coordinates in Window Space. Let $(P_x, P_y)$ represent the current viewport pan offset, and let $S_{\text{old}}$ and $S_{\text{new}}$ represent the scale before and after zooming.

### 4.1 Derivation
1. Calculate the unscaled Image Space coordinate $(I_x, I_y)$ directly under the cursor:
   $$I_x = \frac{C_x - P_x}{S_{\text{old}}}, \quad I_y = \frac{C_y - P_y}{S_{\text{old}}}$$
2. After applying the new scale factor $S_{\text{new}}$, $(I_x, I_y)$ must project back to the same cursor coordinate $(C_x, C_y)$:
   $$C_x = P_{x,\text{new}} + I_x \cdot S_{\text{new}}$$
3. Solving for the new pan offset $P_{x,\text{new}}$:
   $$P_{x,\text{new}} = C_x - \left(\frac{C_x - P_x}{S_{\text{old}}}\right) \cdot S_{\text{new}}$$
   $$P_{y,\text{new}} = C_y - \left(\frac{C_y - P_y}{S_{\text{old}}}\right) \cdot S_{\text{new}}$$

When the pointer is over the background, the nearest point on the image edge serves as the anchor. This keeps small images within reach. Keyboard zoom uses the window center even after panning.

A wheel notch corresponds to three logarithmic zoom steps, or a factor of $1.04^3$. The viewer treats 40 logical pixels of vertical touchpad motion as one notch and preserves fractional steps. It records the pointer position at each scroll event so later motion in the same frame cannot move the anchor.

---

## 5. Hardware Sampler Selection: Linear vs. Nearest

When projecting scaled pixels to the framebuffer, Vulkan utilizes texture samplers to interpolate color values:

- **`Linear` (Bilinear Filtering)**:
  Samples the four nearest texels and performs linear interpolation in both dimensions. This eliminates aliasing staircases on photographic images, high-resolution scans, and downscaled vectors.
- **`NearestNeighbour` (Point Sampling)**:
  Selects the single texel whose center is closest to the sample point. This preserves strict, hard pixel borders with zero blurring, making it the preferred sampler for pixel art, icon design, and retro game textures.

For bitmaps, `Shift+S` switches samplers without re-uploading texture data. SVGs use linear sampling of a [cached display-resolution raster](../reference/format-support.md#2-vector-graphics-svg).
