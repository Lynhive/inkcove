use super::*;
use crate::ui::math_layout::PixelBitmap;
use windows::Win32::Graphics::Direct2D::D2D1_BITMAP_PROPERTIES;

pub(super) fn upload(target: &ID2D1RenderTarget, image: &PixelBitmap) -> Result<ID2D1Bitmap> {
    let invalid = || windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG);
    let pitch = image.width.checked_mul(4).ok_or_else(invalid)?;
    let bytes = (pitch as usize)
        .checked_mul(image.height as usize)
        .ok_or_else(invalid)?;
    if image.width == 0 || image.height == 0 || image.pixels.len() != bytes {
        return Err(invalid());
    }
    let properties = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    // SAFETY: The checked buffer contains height rows of pitch premultiplied BGRA
    // bytes. Direct2D copies them synchronously into this target's bitmap.
    unsafe {
        target.CreateBitmap(
            D2D_SIZE_U {
                width: image.width,
                height: image.height,
            },
            Some(image.pixels.as_ptr().cast()),
            pitch,
            &properties,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uploads_premultiplied_bgra_without_channel_or_alpha_conversion() {
        let mut renderer = Renderer::new().unwrap();
        let snapshot = renderer.prepare_snapshot(1, 1, 96.0).unwrap();
        let target = renderer.target.as_ref().unwrap();
        let image = PixelBitmap {
            width: 1,
            height: 1,
            pixels: vec![32, 64, 128, 128],
        };
        let bitmap = upload(target, &image).unwrap();
        // SAFETY: All resources belong to this test thread and target. The
        // 1x1 destination matches the bitmap, so sampling does not rescale it.
        unsafe {
            target.BeginDraw();
            target.Clear(Some(&D2D1_COLOR_F::default()));
            target.DrawBitmap(
                &bitmap,
                Some(&D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: 1.0,
                    bottom: 1.0,
                }),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
            target.EndDraw(None, None).unwrap();
            let mut pixels = [0; 4];
            snapshot
                .bitmap
                .CopyPixels(std::ptr::null(), 4, &mut pixels)
                .unwrap();
            assert_eq!(pixels, [32, 64, 128, 128]);
        }
        assert!(upload(
            target,
            &PixelBitmap {
                width: 2,
                height: 1,
                pixels: vec![0; 4],
            }
        )
        .is_err());
    }
}
