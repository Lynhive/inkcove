//! Direct2D 渲染模式选择（默认硬件优先，失败自动回退到 WARP 软件光栅）。
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Factory, ID2D1RenderTarget, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE,
};

use super::gfx_log;

fn low_memory_mode_from(gpu: bool, software_render: bool, low_memory: bool) -> bool {
    !gpu && (software_render || low_memory)
}

/// 默认优先硬件渲染（`D2D1_RENDER_TARGET_TYPE_DEFAULT`），在驱动不可用或创建失败时自动回退到 WARP 软件光栅。
/// 设置 `INKCOVE_SOFTWARE_RENDER` 或 `INKCOVE_LOW_MEMORY`（且未显式设置 `INKCOVE_GPU`）可强制使用低内存 WARP 软件模式。
pub fn low_memory_mode() -> bool {
    low_memory_mode_from(
        std::env::var_os("INKCOVE_GPU")
            .or_else(|| std::env::var_os("MOCHI_GPU"))
            .is_some(),
        std::env::var_os("INKCOVE_SOFTWARE_RENDER")
            .or_else(|| std::env::var_os("MOCHI_SOFTWARE_RENDER"))
            .is_some(),
        std::env::var_os("INKCOVE_LOW_MEMORY")
            .or_else(|| std::env::var_os("MOCHI_LOW_MEMORY"))
            .is_some(),
    )
}

/// 创建窗口 Direct2D 渲染目标；默认模式创建失败时自动降级为 WARP 软件光栅，避免驱动异常导致白屏。
///
/// # Safety
/// 调用方须保证 `hwnd_props.hwnd` 为有效窗口句柄且当前处于渲染线程。
pub(super) unsafe fn create_hwnd_target(
    d2d: &ID2D1Factory,
    mut props: D2D1_RENDER_TARGET_PROPERTIES,
    hwnd_props: &D2D1_HWND_RENDER_TARGET_PROPERTIES,
) -> Result<ID2D1RenderTarget> {
    let hwnd_target = match unsafe { d2d.CreateHwndRenderTarget(&props, hwnd_props) } {
        Ok(target) => target,
        Err(err) if props.r#type == D2D1_RENDER_TARGET_TYPE_DEFAULT => {
            gfx_log(&format!(
                "硬件渲染目标创建失败，自动回退到 WARP 软件光栅：{err:?}"
            ));
            props.r#type = D2D1_RENDER_TARGET_TYPE_SOFTWARE;
            unsafe { d2d.CreateHwndRenderTarget(&props, hwnd_props)? }
        }
        Err(err) => return Err(err),
    };
    hwnd_target.cast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_rendering_is_default_and_software_mode_is_opt_in() {
        assert!(!low_memory_mode_from(false, false, false));
        assert!(low_memory_mode_from(false, true, false));
        assert!(low_memory_mode_from(false, false, true));
        assert!(!low_memory_mode_from(true, true, true));
    }
}
