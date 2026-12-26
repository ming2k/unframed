//! Viewport transforms, scaling, rotation, zoom, and pan calculations.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScalingMode {
    None,
    Shrink,
    #[default]
    Full,
    Crop,
}

impl ScalingMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "none" | "actual" => Some(ScalingMode::None),
            "shrink" | "down" => Some(ScalingMode::Shrink),
            "full" | "fit" => Some(ScalingMode::Full),
            "crop" | "fill" => Some(ScalingMode::Crop),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            ScalingMode::None => "none",
            ScalingMode::Shrink => "shrink",
            ScalingMode::Full => "full",
            ScalingMode::Crop => "crop",
        }
    }

    pub fn next(&self) -> Self {
        match self {
            ScalingMode::None => ScalingMode::Shrink,
            ScalingMode::Shrink => ScalingMode::Full,
            ScalingMode::Full => ScalingMode::Crop,
            ScalingMode::Crop => ScalingMode::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpscalingMethod {
    #[default]
    Linear,
    NearestNeighbour,
}

impl UpscalingMethod {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "linear" => Some(UpscalingMethod::Linear),
            "nearest_neighbour" | "nearest" => Some(UpscalingMethod::NearestNeighbour),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            UpscalingMethod::Linear => "linear",
            UpscalingMethod::NearestNeighbour => "nearest_neighbour",
        }
    }

    pub fn next(&self) -> Self {
        match self {
            UpscalingMethod::Linear => UpscalingMethod::NearestNeighbour,
            UpscalingMethod::NearestNeighbour => UpscalingMethod::Linear,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomSource {
    Mouse,
    Keyboard,
}

pub struct Viewport {
    pub scale: f64,
    pub rotation: f64,
    pub mirrored: bool,
    pub x: f64,
    pub y: f64,
    pub buffer_width: f64,
    pub buffer_height: f64,
    pub pan_factor_x: f64,
    pub pan_factor_y: f64,
    pub scaling_mode: ScalingMode,
    pub upscaling_method: UpscalingMethod,
    pub locked: bool,
    pub playing: bool,
}

impl Viewport {
    pub fn new(width: f64, height: f64) -> Self {
        Self {
            scale: 1.0,
            rotation: 0.0,
            mirrored: false,
            x: 0.0,
            y: 0.0,
            buffer_width: width.max(1.0),
            buffer_height: height.max(1.0),
            pan_factor_x: 0.5,
            pan_factor_y: 0.5,
            scaling_mode: ScalingMode::Full,
            upscaling_method: UpscalingMethod::Linear,
            locked: false,
            playing: true,
        }
    }

    pub fn set_window_size(&mut self, width: f64, height: f64, img_w: u32, img_h: u32) {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return;
        }
        if self.locked {
            // Keep the image point at the old window center under the new center.
            self.x += (width - self.buffer_width) * 0.5;
            self.y += (height - self.buffer_height) * 0.5;
        }
        self.buffer_width = width;
        self.buffer_height = height;
        self.reframe(img_w, img_h);
    }

    /// Reapply automatic scaling after a resize or rotation. A manual view
    /// keeps its scale and position unless the entire image would disappear.
    pub fn reframe(&mut self, img_w: u32, img_h: u32) {
        if self.locked {
            self.keep_visible(img_w, img_h);
        } else {
            self.rescale(img_w, img_h);
        }
    }

    // Direction of the image's horizontal axis in window space, up to sign.
    fn image_axis(&self) -> (f64, f64) {
        let (sin, cos) = match self.rotation.rem_euclid(180.0) {
            0.0 => (0.0, 1.0),
            90.0 => (1.0, 0.0),
            angle => angle.to_radians().sin_cos(),
        };
        (if self.mirrored { -cos } else { cos }, sin)
    }

    // Projecting either rectangle onto the other's axes uses the same
    // absolute coefficients, even for mirrored images.
    fn projected_size(&self, width: f64, height: f64) -> (f64, f64) {
        let (cos, sin) = self.image_axis();
        (
            width * cos.abs() + height * sin.abs(),
            width * sin.abs() + height * cos.abs(),
        )
    }

    fn fit_scale(&self, img_w: u32, img_h: u32) -> f64 {
        let (w, h) = self.projected_size(img_w as f64, img_h as f64);
        (self.buffer_width / w).min(self.buffer_height / h)
    }

    pub fn rescale(&mut self, img_w: u32, img_h: u32) {
        if img_w == 0 || img_h == 0 {
            return;
        }
        match self.scaling_mode {
            ScalingMode::None => self.scale_to_actual(img_w, img_h),
            ScalingMode::Shrink => {
                self.scale = self.fit_scale(img_w, img_h).min(1.0);
                self.center(img_w, img_h);
            }
            ScalingMode::Full => self.scale_to_window(img_w, img_h),
            ScalingMode::Crop => self.crop_to_window(img_w, img_h),
        }
        self.locked = false;
    }

    pub fn scale_to_actual(&mut self, img_w: u32, img_h: u32) {
        if img_w == 0 || img_h == 0 {
            return;
        }
        self.scale = 1.0;
        self.center(img_w, img_h);
        self.locked = true;
    }

    pub fn scale_to_window(&mut self, img_w: u32, img_h: u32) {
        if img_w == 0 || img_h == 0 {
            return;
        }
        self.scale = self.fit_scale(img_w, img_h);
        self.center(img_w, img_h);
        self.locked = false;
    }

    pub fn crop_to_window(&mut self, img_w: u32, img_h: u32) {
        if img_w == 0 || img_h == 0 {
            return;
        }
        // Fit the inverse-rotated window inside the image so all four
        // corners stay covered, including at non-right angles.
        let (w, h) = self.projected_size(self.buffer_width, self.buffer_height);
        self.scale = (w / img_w as f64).max(h / img_h as f64);
        self.center(img_w, img_h);
        self.locked = false;
    }

    pub fn center(&mut self, img_w: u32, img_h: u32) {
        let w = img_w as f64 * self.scale;
        let h = img_h as f64 * self.scale;
        // Resolve the initial pan along the image axes. Only pan through
        // actual overflow, so crop still covers every corner after rotation.
        let (cos, sin) = self.image_axis();
        let (rw, rh) = self.projected_size(self.buffer_width, self.buffer_height);
        let pan = |p: f64| if p.is_finite() { 0.5 - p } else { 0.0 };
        let (px, py) = (pan(self.pan_factor_x), pan(self.pan_factor_y));
        let u = (cos * px + sin * py).clamp(-0.5, 0.5) * (w - rw).max(0.0);
        let v = (cos * py - sin * px).clamp(-0.5, 0.5) * (h - rh).max(0.0);
        self.x = (self.buffer_width - w) * 0.5 + cos * u - sin * v;
        self.y = (self.buffer_height - h) * 0.5 + sin * u + cos * v;
    }

    /// Limit the displacement of the image center from a screen rectangle's
    /// center so the projections overlap on both screen and image axes.
    fn limit_offset(
        &self,
        (dx, dy): (f64, f64),
        (width, height): (f64, f64),
        (w, h): (f64, f64),
    ) -> (f64, f64) {
        let (span_x, span_y) = self.projected_size(w, h);
        let max_x = (width + span_x) * 0.5;
        let max_y = (height + span_y) * 0.5;
        let dx = dx.clamp(-max_x, max_x);
        let dy = dy.clamp(-max_y, max_y);

        // A rotated image can still miss the window at a corner even
        // though their screen-aligned bounding boxes overlap.
        let (cos, sin) = self.image_axis();
        let (rx, ry) = self.projected_size(width, height);
        let excess_x = 2.0 * (cos * dx + sin * dy).abs() / (w + rx);
        let excess_y = 2.0 * (cos * dy - sin * dx).abs() / (h + ry);
        let ratio = excess_x.max(excess_y).max(1.0);
        (dx / ratio, dy / ratio)
    }

    fn keep_visible(&mut self, img_w: u32, img_h: u32) {
        if img_w == 0 || img_h == 0 {
            return;
        }
        let w = img_w as f64 * self.scale;
        let h = img_h as f64 * self.scale;
        let x0 = (self.buffer_width - w) * 0.5;
        let y0 = (self.buffer_height - h) * 0.5;
        // Leave a one-pixel inset so a drag cannot hide the last pixel.
        let inner = (
            (self.buffer_width - 2.0).max(0.0),
            (self.buffer_height - 2.0).max(0.0),
        );
        let offset = (self.x - x0, self.y - y0);
        let (dx, dy) = self.limit_offset(offset, inner, (w, h));
        if (dx, dy) != offset {
            self.x = x0 + dx;
            self.y = y0 + dy;
        }
    }

    pub fn move_by(&mut self, dx: f64, dy: f64, img_w: u32, img_h: u32) {
        if img_w == 0
            || img_h == 0
            || !dx.is_finite()
            || !dy.is_finite()
            || (dx == 0.0 && dy == 0.0)
        {
            return;
        }
        self.x += dx;
        self.y += dy;
        self.locked = true;
        self.keep_visible(img_w, img_h);
    }

    fn zoom_scale(&self, factor: f64, img_w: u32, img_h: u32) -> f64 {
        // Tiny icons can already be above 100× at fit, and large scans
        // below 1%. Never let a zoom limit reverse the requested direction.
        let fit = self.fit_scale(img_w, img_h);
        let min_scale = 0.01_f64.min(fit / 16.0).min(self.scale);
        let max_scale = 100.0_f64.max(fit * 16.0).max(self.scale);
        (self.scale * factor).clamp(min_scale, max_scale)
    }

    pub fn scale_by(
        &mut self,
        factor: f64,
        src: ZoomSource,
        mouse_x: f64,
        mouse_y: f64,
        img_w: u32,
        img_h: u32,
    ) {
        if img_w == 0 || img_h == 0 || !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let (cx, cy) = match src {
            ZoomSource::Mouse => (mouse_x, mouse_y),
            ZoomSource::Keyboard => (self.buffer_width * 0.5, self.buffer_height * 0.5),
        };
        let scale = self.zoom_scale(factor, img_w, img_h);
        if scale == self.scale || !cx.is_finite() || !cy.is_finite() {
            return;
        }

        let anchor = if src == ZoomSource::Mouse {
            // Scrolling over a letterbox should not push a small image offscreen.
            // Pin the nearest point on the image, also for non-axis-aligned edges.
            let (cos, sin) = self.image_axis();
            let half_w = img_w as f64 * self.scale * 0.5;
            let half_h = img_h as f64 * self.scale * 0.5;
            let (mx, my) = (self.x + half_w, self.y + half_h);
            let (dx, dy) = (cx - mx, cy - my);
            let u = (cos * dx + sin * dy).clamp(-half_w, half_w);
            let v = (cos * dy - sin * dx).clamp(-half_h, half_h);
            (mx + cos * u - sin * v, my + sin * u + cos * v)
        } else {
            (cx, cy)
        };
        self.place_anchor(scale, anchor, anchor);
        self.keep_visible(img_w, img_h);
    }

    // Scaling the whole rendered image about the anchor works even when
    // rotation and mirroring have been applied about the image center.
    fn place_anchor(&mut self, scale: f64, from: (f64, f64), to: (f64, f64)) {
        let ratio = scale / self.scale;
        self.x = to.0 + (self.x - from.0) * ratio;
        self.y = to.1 + (self.y - from.1) * ratio;
        self.scale = scale;
        self.locked = true;
    }

    /// Fit a drag rectangle in logical window coordinates and place its
    /// midpoint at the center. Ignore clicks, narrow drags and blank areas.
    pub fn zoom_to_rect(
        &mut self,
        start: (f64, f64),
        end: (f64, f64),
        img_w: u32,
        img_h: u32,
    ) -> bool {
        if img_w == 0
            || img_h == 0
            || ![start.0, start.1, end.0, end.1]
                .into_iter()
                .all(f64::is_finite)
        {
            return false;
        }
        let x0 = start.0.clamp(0.0, self.buffer_width);
        let x1 = end.0.clamp(0.0, self.buffer_width);
        let y0 = start.1.clamp(0.0, self.buffer_height);
        let y1 = end.1.clamp(0.0, self.buffer_height);
        let width = (x1 - x0).abs();
        let height = (y1 - y0).abs();
        if width < 4.0 || height < 4.0 {
            return false;
        }

        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let w = img_w as f64 * self.scale;
        let h = img_h as f64 * self.scale;
        let offset = (self.x + w * 0.5 - cx, self.y + h * 0.5 - cy);
        if self.limit_offset(offset, (width - 1.0, height - 1.0), (w, h)) != offset {
            return false;
        }

        let factor = (self.buffer_width / width).min(self.buffer_height / height);
        let scale = self.zoom_scale(factor, img_w, img_h);
        let center = (self.buffer_width * 0.5, self.buffer_height * 0.5);
        self.place_anchor(scale, (cx, cy), center);
        true
    }

    pub fn zoom(
        &mut self,
        amount: f64,
        src: ZoomSource,
        mouse_x: f64,
        mouse_y: f64,
        img_w: u32,
        img_h: u32,
    ) {
        if amount.is_finite() {
            let factor = 1.04_f64.powf(amount.clamp(-1000.0, 1000.0));
            self.scale_by(factor, src, mouse_x, mouse_y, img_w, img_h);
        }
    }

    pub fn rotate_by(&mut self, degrees: f64) {
        self.rotate_to(self.rotation + degrees);
    }

    pub fn rotate_to(&mut self, degrees: f64) {
        if degrees.is_finite() {
            self.rotation = degrees % 360.0;
        }
    }

    pub fn flip_h(&mut self) {
        self.mirrored = !self.mirrored;
    }

    pub fn flip_v(&mut self) {
        self.mirrored = !self.mirrored;
        self.rotation = (self.rotation - 180.0) % 360.0;
    }

    pub fn reset_transform(&mut self) {
        self.rotation = 0.0;
        self.mirrored = false;
    }

    pub fn reset(&mut self, img_w: u32, img_h: u32) {
        self.reset_transform();
        self.locked = false;
        self.rescale(img_w, img_h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_viewport_scaling_modes() {
        let mut vp = Viewport::new(800.0, 600.0);
        // Image is 400x300 (aspect 4:3, window aspect 4:3)
        vp.scaling_mode = ScalingMode::Full;
        vp.rescale(400, 300);
        assert!((vp.scale - 2.0).abs() < 1e-4);
        assert!((vp.x - 0.0).abs() < 1e-4);
        assert!((vp.y - 0.0).abs() < 1e-4);

        vp.scaling_mode = ScalingMode::None;
        vp.rescale(400, 300);
        assert_eq!(vp.scale, 1.0);
        assert_eq!(vp.x, 200.0); // (800 - 400)/2
        assert_eq!(vp.y, 150.0); // (600 - 300)/2
    }

    #[test]
    fn test_viewport_zoom() {
        let mut vp = Viewport::new(800.0, 600.0);
        vp.rescale(800, 600);
        vp.move_by(70.0, -40.0, 800, 600);
        vp.scale_by(2.0, ZoomSource::Keyboard, 0.0, 0.0, 800, 600);
        assert_eq!((vp.x, vp.y), (-260.0, -380.0));
        vp.set_window_size(900.0, 500.0, 800, 600);
        assert_eq!((vp.x, vp.y, vp.scale), (-210.0, -430.0, 2.0));
    }

    #[test]
    fn fractional_scroll_keeps_rotated_feature_under_pointer() {
        let mut vp = Viewport::new(800.0, 600.0);
        vp.scale_to_actual(400, 300);
        vp.rotate_by(30.0);
        vp.flip_h();
        vp.move_by(32.0, -40.0, 400, 300);
        // Screen position of the point 100 image pixels right of center.
        let point = |v: &Viewport| {
            let (sin, cos) = v.rotation.to_radians().sin_cos();
            (
                v.x + (200.0 - 100.0 * cos) * v.scale,
                v.y + (150.0 + 100.0 * sin) * v.scale,
            )
        };
        let (x, y) = point(&vp);
        for delta in [0.125, -0.125] {
            for _ in 0..100 {
                vp.zoom(delta, ZoomSource::Mouse, x, y, 400, 300);
                let (a, b) = point(&vp);
                assert!((x - a).abs() < 1e-9 && (y - b).abs() < 1e-9);
            }
        }
        assert!((vp.scale - 1.0).abs() < 1e-9);
    }

    #[test]
    fn zoom_over_letterbox_pins_nearest_image_edge() {
        let mut vp = Viewport::new(800.0, 600.0);
        vp.scale_to_actual(100, 100);
        vp.scale_by(4.0, ZoomSource::Mouse, 10.0, 300.0, 100, 100);
        assert_eq!((vp.x, vp.y), (350.0, 100.0));
        vp.scale_by(0.25, ZoomSource::Mouse, 10.0, 300.0, 100, 100);
        assert_eq!((vp.x, vp.y), (350.0, 250.0));
    }

    #[test]
    fn zoom_limits_preserve_direction_and_anchor_at_extreme_fit_scales() {
        let mut vp = Viewport::new(800.0, 600.0);
        vp.rescale(1, 1);
        vp.zoom(1.0, ZoomSource::Mouse, 250.0, 200.0, 1, 1);
        assert!(vp.scale > 600.0);
        vp.zoom(1e9, ZoomSource::Mouse, 250.0, 200.0, 1, 1);
        assert!(vp.scale.is_finite());
        assert!(((250.0 - vp.x) / vp.scale - 0.25).abs() < 1e-9);

        vp.set_window_size(100.0, 100.0, 1, 1);
        vp.rescale(32768, 100);
        let fit = vp.scale;
        vp.zoom(-1.0, ZoomSource::Keyboard, 0.0, 0.0, 32768, 100);
        assert!(vp.scale < fit && vp.scale > 0.0);
    }

    #[test]
    fn shrink_and_rotate_reapply_automatic_scaling() {
        let mut vp = Viewport::new(800.0, 600.0);
        vp.scaling_mode = ScalingMode::Shrink;
        vp.rescale(400, 100);
        assert!(!vp.locked);
        vp.set_window_size(200.0, 100.0, 400, 100);
        assert_eq!(vp.scale, 0.5);
        vp.rotate_by(90.0);
        vp.reframe(400, 100);
        assert_eq!(vp.scale, 0.25);
        vp.scaling_mode = ScalingMode::Crop;
        vp.rescale(400, 100);
        assert_eq!(vp.scale, 2.0);
        vp.rotate_to(45.0);
        vp.reframe(400, 100);
        assert!((vp.scale - 3.0 / 2.0_f64.sqrt()).abs() < 1e-9);
    }

    #[test]
    fn zoom_zone_fits_reverse_drag_clipped_to_window() {
        let mut vp = Viewport::new(800.0, 600.0);
        vp.rescale(800, 600);
        assert!(vp.zoom_to_rect((200.0, 200.0), (-100.0, 100.0), 800, 600));
        assert_eq!(vp.scale, 4.0);
        assert_eq!((vp.x, vp.y), (0.0, -300.0));
        assert!(vp.locked);
    }

    #[test]
    fn zoom_zone_ignores_clicks_and_rotated_empty_corners() {
        let mut vp = Viewport::new(400.0, 400.0);
        vp.rotate_to(45.0);
        vp.rescale(400, 10);
        assert!(!vp.zoom_to_rect((100.0, 100.0), (102.0, 300.0), 400, 10));
        assert!(!vp.zoom_to_rect((300.0, 0.0), (400.0, 100.0), 400, 10));
        assert!(!vp.locked);
        vp.flip_h();
        assert!(vp.zoom_to_rect((300.0, 0.0), (400.0, 100.0), 400, 10));
    }

    #[test]
    fn pan_keeps_rotated_image_reachable() {
        let mut vp = Viewport::new(800.0, 600.0);
        vp.scale_to_actual(400, 100);
        vp.rotate_by(90.0);
        vp.move_by(1e6, -1e6, 400, 100);
        let center = (vp.x + 200.0, vp.y + 50.0);
        assert!(center.0 - 50.0 < 800.0);
        assert!(center.1 + 200.0 > 0.0);
    }

    #[test]
    fn invalid_and_noop_inputs_do_not_change_view_or_lock() {
        let mut vp = Viewport::new(800.0, 600.0);
        vp.rescale(800, 600);
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            vp.move_by(bad, 1.0, 800, 600);
            vp.zoom(bad, ZoomSource::Keyboard, 0.0, 0.0, 800, 600);
            vp.zoom(1.0, ZoomSource::Mouse, 0.0, bad, 800, 600);
            vp.rotate_by(bad);
            assert!(!vp.zoom_to_rect((0.0, 0.0), (bad, 50.0), 800, 600));
        }
        vp.scale_by(-1.0, ZoomSource::Mouse, 5.0, 5.0, 800, 600);
        vp.zoom(0.0, ZoomSource::Mouse, 5.0, 5.0, 800, 600);
        vp.move_by(0.0, 0.0, 800, 600);
        assert_eq!((vp.x, vp.y, vp.scale, vp.rotation), (0.0, 0.0, 1.0, 0.0));
        assert!(!vp.locked);
    }

    #[test]
    fn test_viewport_rotation_flip() {
        let mut vp = Viewport::new(800.0, 600.0);
        vp.rotate_by(90.0);
        assert_eq!(vp.rotation, 90.0);
        vp.flip_h();
        assert!(vp.mirrored);
        vp.reset_transform();
        assert_eq!(vp.rotation, 0.0);
        assert!(!vp.mirrored);
    }
}
