//! Pointer-anchored zoom math shared by panned and world-origin based views.

/// Returns the screen-space pan that keeps `anchor` over the same world coordinate.
///
/// `pan` and `anchor` must use the same local coordinate space. Zoom limits and input
/// validation stay with the view because each view has different policies.
pub fn anchored_pan_f32(pan: f32, old_zoom: f32, new_zoom: f32, anchor: f32) -> f32 {
    anchor - (anchor - pan) * new_zoom / old_zoom
}

/// `f64` counterpart for views whose persisted transforms use double precision.
pub fn anchored_pan_f64(pan: f64, old_zoom: f64, new_zoom: f64, anchor: f64) -> f64 {
    anchor - (anchor - pan) * new_zoom / old_zoom
}

#[cfg(test)]
mod tests {
    use super::{anchored_pan_f32, anchored_pan_f64};

    #[test]
    fn anchored_pan_keeps_the_world_point_at_the_anchor() {
        let old_pan = 42.0_f32;
        let old_zoom = 0.75_f32;
        let new_zoom = 1.2_f32;
        let anchor = 360.0_f32;
        let world_before = (anchor - old_pan) / old_zoom;
        let new_pan = anchored_pan_f32(old_pan, old_zoom, new_zoom, anchor);
        let world_after = (anchor - new_pan) / new_zoom;
        assert!((world_before - world_after).abs() < 0.001);

        let old_pan = -125.0_f64;
        let old_zoom = 0.45_f64;
        let new_zoom = 1.1_f64;
        let anchor = 215.0_f64;
        let world_before = (anchor - old_pan) / old_zoom;
        let new_pan = anchored_pan_f64(old_pan, old_zoom, new_zoom, anchor);
        let world_after = (anchor - new_pan) / new_zoom;
        assert!((world_before - world_after).abs() < 1e-10);
    }
}
