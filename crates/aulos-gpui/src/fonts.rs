//! The fonts the UI draws with: Geist and Geist Mono for text, Phosphor for icons.
//! Everything else (CJK, emoji) falls back to the system fonts.

use std::borrow::Cow;

use gpui::App;

/// Phosphor's regular and filled glyph sets, as font families.
pub const ICONS: &str = "Phosphor";
pub const ICONS_FILL: &str = "Phosphor-Fill";

pub fn install(cx: &App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../../aulos/assets/fonts/Geist-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../aulos/assets/fonts/Geist-Medium.ttf")),
        Cow::Borrowed(include_bytes!(
            "../../aulos/assets/fonts/Geist-SemiBold.ttf"
        )),
        Cow::Borrowed(include_bytes!("../../aulos/assets/fonts/Geist-Bold.ttf")),
        Cow::Borrowed(include_bytes!(
            "../../aulos/assets/fonts/GeistMono-Medium.ttf"
        )),
        Cow::Borrowed(include_bytes!(
            "../../aulos/assets/fonts/GeistMono-SemiBold.ttf"
        )),
        Cow::Borrowed(include_bytes!("../assets/fonts/Phosphor.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Phosphor-Fill.ttf")),
    ];
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        log::error!("cannot load the bundled fonts: {e}");
    }
}
