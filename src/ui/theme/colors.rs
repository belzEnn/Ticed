use iced::Color;

pub(crate) const CODE: Color = Color::from_rgba(0.48, 0.50, 0.54, 0.16);
pub(crate) const HIGHLIGHT: Color = Color::from_rgba(0.48, 0.50, 0.54, 0.24);
pub(super) const HOVER_ALPHA: f32 = 0.08;
pub(super) const DISABLED_ALPHA: f32 = 0.5;

pub(super) const fn rgb(value: u32) -> Color {
    Color::from_rgb8((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

// Telegram Desktop Classic and Tinted, from the pinned palettes in
// docs/ui-visual-baseline.md. The conversation uses flat wallpaper colors.
pub(super) const LIGHT_SURFACE: Color = rgb(0xFFFFFF);
pub(super) const DARK_SURFACE: Color = rgb(0x17212B);
pub(super) const LIGHT_CONVERSATION: Color = rgb(0xDBDDBB);
pub(super) const DARK_CONVERSATION: Color = rgb(0x0E1621);
pub(super) const LIGHT_OUTGOING: Color = rgb(0xEFFDDE);
pub(super) const DARK_INCOMING: Color = rgb(0x182533);
pub(super) const DARK_OUTGOING: Color = rgb(0x2B5278);
pub(super) const LIGHT_MUTED: Color = rgb(0x666666);
pub(super) const DARK_MUTED: Color = rgb(0x7F91A4);
pub(super) const LIGHT_BORDER: Color = rgb(0xE0E0E0);
pub(super) const DARK_BORDER: Color = rgb(0x313C49);
pub(super) const LIGHT_LINK: Color = rgb(0x168ACD);
pub(super) const DARK_LINK: Color = rgb(0x6AB3F3);

pub(super) const LIGHT: iced::theme::Palette = iced::theme::Palette {
    background: LIGHT_CONVERSATION,
    text: rgb(0x000000),
    primary: rgb(0x40A7E3),
    success: rgb(0x1E7355),
    warning: rgb(0x8A5518),
    danger: rgb(0xD14E4E),
};

pub(super) const DARK: iced::theme::Palette = iced::theme::Palette {
    background: DARK_CONVERSATION,
    text: rgb(0xF5F5F5),
    primary: rgb(0x5288C1),
    success: rgb(0x75CCA0),
    warning: rgb(0xF1BD6D),
    danger: rgb(0xEC3942),
};

pub(in crate::ui) fn link(scheme: crate::config::ColorScheme) -> Color {
    match scheme {
        crate::config::ColorScheme::Light => LIGHT_LINK,
        crate::config::ColorScheme::Dark => DARK_LINK,
    }
}
