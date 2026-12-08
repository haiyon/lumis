use std::borrow::Cow;

use image::{DynamicImage, RgbImage};

pub(crate) fn flattened_rgb(image: &DynamicImage) -> Cow<'_, RgbImage> {
    if !image.color().has_alpha() {
        return match image {
            DynamicImage::ImageRgb8(rgb) => Cow::Borrowed(rgb),
            _ => Cow::Owned(image.to_rgb8()),
        };
    }

    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);

    for px in rgba.as_raw().as_chunks::<4>().0 {
        let a = px[3];
        if a == 255 {
            rgb.extend_from_slice(&px[..3]);
        } else if a == 0 {
            rgb.extend_from_slice(&[255, 255, 255]);
        } else {
            let alpha = u16::from(a);
            let inv = 255 - alpha;
            rgb.push(((u16::from(px[0]) * alpha + 255 * inv + 127) / 255) as u8);
            rgb.push(((u16::from(px[1]) * alpha + 255 * inv + 127) / 255) as u8);
            rgb.push(((u16::from(px[2]) * alpha + 255 * inv + 127) / 255) as u8);
        }
    }

    Cow::Owned(RgbImage::from_raw(width, height, rgb).expect("RGB buffer dimensions match"))
}
