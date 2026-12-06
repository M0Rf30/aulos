//! Phosphor icons: a glyph of the bundled icon font.

use gpui::{Div, ParentElement, Rgba, Styled, div, px};

use crate::fonts::{ICONS, ICONS_FILL};

/// The glyphs the UI uses (codepoints of the Phosphor font).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    House,
    VinylRecord,
    Microphone,
    MusicNotes,
    Shapes,
    FolderSimple,
    Playlist,
    MicrophoneStage,
    Radio,
    Play,
    Pause,
    SkipBack,
    SkipForward,
    Stop,
    Shuffle,
    Repeat,
    RepeatOnce,
    SpeakerX,
    SpeakerLow,
    SpeakerHigh,
    Waveform,
    X,
    LockSimple,
    LockSimpleOpen,
    CaretLeft,
    CaretRight,
    MusicNote,
}

impl Icon {
    fn glyph(self) -> &'static str {
        match self {
            Self::House => "\u{E2C2}",
            Self::VinylRecord => "\u{ECAC}",
            Self::Microphone => "\u{E326}",
            Self::MusicNotes => "\u{E340}",
            Self::Shapes => "\u{EC5E}",
            Self::FolderSimple => "\u{E25A}",
            Self::Playlist => "\u{E6AA}",
            Self::MicrophoneStage => "\u{E75C}",
            Self::Radio => "\u{E77E}",
            Self::Play => "\u{E3D0}",
            Self::Pause => "\u{E39E}",
            Self::SkipBack => "\u{E5A4}",
            Self::SkipForward => "\u{E5A6}",
            Self::Stop => "\u{E46C}",
            Self::Shuffle => "\u{E422}",
            Self::Repeat => "\u{E3F6}",
            Self::RepeatOnce => "\u{E3F8}",
            Self::SpeakerX => "\u{E45C}",
            Self::SpeakerLow => "\u{E44C}",
            Self::SpeakerHigh => "\u{E44A}",
            Self::Waveform => "\u{E802}",
            Self::X => "\u{E4F6}",
            Self::LockSimple => "\u{E308}",
            Self::LockSimpleOpen => "\u{E30A}",
            Self::CaretLeft => "\u{E138}",
            Self::CaretRight => "\u{E13A}",
            Self::MusicNote => "\u{E33C}",
        }
    }
}

/// `icon` as a `size` px square, `filled` picking the solid glyph set.
pub fn icon(icon: Icon, size: f32, filled: bool, color: Rgba) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .size(px(size))
        .font_family(if filled { ICONS_FILL } else { ICONS })
        .text_size(px(size))
        .line_height(px(size))
        .text_color(color)
        .child(icon.glyph())
}
