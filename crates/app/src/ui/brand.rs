//! The app icon, shown in the title bar, the empty screen and About.

use std::sync::{Arc, LazyLock};

use gpui_kit::{Image, ImageFormat, Img, Pixels, Styled, img, px};

// PNGs, not icon.svg: gpui rasterises an SVG at twice its 1024 px intrinsic size, and the
// GPU downsampling to 16 px aliases it into a blob. Each PNG is decoded once per process.
static SMALL: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../../icons/32x32.png").to_vec(),
    ))
});
static LARGE: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../../icons/256x256.png").to_vec(),
    ))
});

/// The full app icon, `size` square, from the closest bitmap at or above it.
pub fn app_icon(size: Pixels) -> Img {
    let image = if size <= px(32.) { &SMALL } else { &LARGE };
    img(Arc::clone(image)).size(size)
}
