//! The app icon, shown in the title bar, the empty screen and About.

use std::sync::{Arc, LazyLock};

use gpui_kit::{Image, ImageFormat, Img, Pixels, Styled, img};

/// Built once: the SVG bytes are copied a single time per process.
static ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        include_bytes!("../../icons/icon.svg").to_vec(),
    ))
});

/// The full app icon, `size` square.
pub fn app_icon(size: Pixels) -> Img {
    img(ICON.clone()).size(size)
}
