use iced::Color;

pub(crate) const CODE: Color = Color::from_rgba(0.48, 0.50, 0.54, 0.16);
pub(crate) const HIGHLIGHT: Color = Color::from_rgba(0.48, 0.50, 0.54, 0.24);
pub(super) const HOVER_ALPHA: f32 = 0.08;
pub(super) const DISABLED_ALPHA: f32 = 0.5;

pub(super) const LIGHT_SURFACE: Color = Color::from_rgb8(249, 251, 251);
pub(super) const DARK_SURFACE: Color = Color::from_rgb8(27, 34, 42);
pub(super) const LIGHT_CONVERSATION: Color = Color::from_rgb8(237, 241, 241);
pub(super) const DARK_CONVERSATION: Color = Color::from_rgb8(20, 25, 31);
pub(super) const LIGHT_OUTGOING: Color = Color::from_rgb8(213, 238, 231);
pub(super) const DARK_INCOMING: Color = Color::from_rgb8(38, 50, 61);
pub(super) const DARK_OUTGOING: Color = Color::from_rgb8(37, 67, 65);
pub(super) const LIGHT_MUTED: Color = Color::from_rgb8(80, 101, 109);
pub(super) const DARK_MUTED: Color = Color::from_rgb8(167, 187, 196);
pub(super) const LIGHT_BORDER: Color = Color::from_rgb8(210, 222, 222);
pub(super) const DARK_BORDER: Color = Color::from_rgb8(48, 60, 70);

// Application palette. These colors were chosen for this client.
pub(super) const LIGHT: iced::theme::Palette = iced::theme::Palette {
    background: Color::from_rgb8(237, 241, 241),
    text: Color::from_rgb8(24, 40, 45),
    primary: Color::from_rgb8(7, 108, 94),
    success: Color::from_rgb8(30, 115, 85),
    warning: Color::from_rgb8(138, 85, 24),
    danger: Color::from_rgb8(167, 43, 60),
};

pub(super) const DARK: iced::theme::Palette = iced::theme::Palette {
    background: Color::from_rgb8(20, 25, 31),
    text: Color::from_rgb8(236, 242, 244),
    primary: Color::from_rgb8(120, 217, 192),
    success: Color::from_rgb8(117, 204, 160),
    warning: Color::from_rgb8(241, 189, 109),
    danger: Color::from_rgb8(255, 173, 177),
};

pub(in crate::ui) fn link(scheme: crate::config::ColorScheme) -> Color {
    match scheme {
        crate::config::ColorScheme::Light => LIGHT.primary,
        crate::config::ColorScheme::Dark => DARK.primary,
    }
}
