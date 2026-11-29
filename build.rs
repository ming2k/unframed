//! Relay Optics shared-library rpaths so `ufm`, `unframed`, and tests find
//! locally built `liboptics_*.so` without requiring `LD_LIBRARY_PATH`.

fn main() {
    optics_build::relay_rpaths(
        &[
            "DEP_OPTICS_APP_RS_RPATHS",
            "DEP_OPTICS_WINDOW_RS_RPATHS",
            "DEP_OPTICS_UI_RS_RPATHS",
            "DEP_OPTICS_GFX_RS_RPATHS",
        ],
        false,
    );
}
