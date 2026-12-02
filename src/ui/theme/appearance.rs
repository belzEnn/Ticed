use iced::{
    Border, Color, Theme,
    widget::{button, container, rule, scrollable, text, text_editor, text_input},
};

use super::{colors, metrics};

pub(in crate::ui) fn chat_button(
    theme: &Theme,
    status: button::Status,
    selected: bool,
) -> button::Style {
    let background = match (selected, status) {
        (_, button::Status::Pressed) => Some(shade(theme, rgb(0xDDEAEA), rgb(0x303D46))),
        (true, button::Status::Hovered) => Some(shade(theme, rgb(0xCEE8E3), rgb(0x2C4949))),
        (true, _) => Some(shade(theme, rgb(0xD9EFEB), rgb(0x233D3E))),
        (false, button::Status::Hovered) => Some(shade(theme, rgb(0xE9F1F1), rgb(0x28333D))),
        (false, _) => None,
    };
    button::Style {
        background: background.map(Into::into),
        text_color: if status == button::Status::Disabled && !selected {
            theme.palette().text.scale_alpha(colors::DISABLED_ALPHA)
        } else {
            theme.palette().text
        },
        border: Border::default().rounded(metrics::CHAT_ROW_RADIUS),
        ..button::Style::default()
    }
}

pub(in crate::ui) fn error_text(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.palette().danger),
    }
}

const fn rgb(value: u32) -> Color {
    Color::from_rgb8((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

fn input_background(theme: &Theme) -> Color {
    shade(theme, rgb(0xEEF3F3), rgb(0x151D25))
}

pub(in crate::ui) fn focus_color(theme: &Theme) -> Color {
    shade(theme, theme.palette().primary, rgb(0x99EBD6))
}

fn shade(theme: &Theme, light: Color, dark: Color) -> Color {
    if theme.extended_palette().is_dark {
        dark
    } else {
        light
    }
}

pub(in crate::ui) fn muted_text(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(shade(theme, colors::LIGHT_MUTED, colors::DARK_MUTED)),
    }
}

pub(in crate::ui) fn border_color(theme: &Theme) -> Color {
    shade(theme, colors::LIGHT_BORDER, colors::DARK_BORDER)
}

pub(in crate::ui) fn scrollbar(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let mut style = scrollable::default(theme, status);
    let grip = shade(theme, rgb(0x788D91), rgb(0x657782));
    for rail in [&mut style.vertical_rail, &mut style.horizontal_rail] {
        rail.background = None;
        rail.border = Border::default();
        rail.scroller.background = grip.into();
        rail.scroller.border = Border::default().rounded(3.0);
    }
    style
}

pub(in crate::ui) fn divider(theme: &Theme) -> rule::Style {
    rule::Style {
        color: border_color(theme),
        ..rule::default(theme)
    }
}

pub(in crate::ui) fn surface(theme: &Theme) -> container::Style {
    container::Style::default().background(shade(
        theme,
        colors::LIGHT_SURFACE,
        colors::DARK_SURFACE,
    ))
}

pub(in crate::ui) fn popup(theme: &Theme) -> container::Style {
    container::Style::default()
        .background(shade(theme, Color::WHITE, rgb(0x232C35)))
        .border(
            Border::default()
                .width(1)
                .color(border_color(theme))
                .rounded(12),
        )
}

pub(in crate::ui) fn conversation(theme: &Theme) -> container::Style {
    container::Style::default().background(shade(
        theme,
        colors::LIGHT_CONVERSATION,
        colors::DARK_CONVERSATION,
    ))
}

pub(in crate::ui) fn avatar(_: &Theme, chat_id: i64, size: u32) -> container::Style {
    const COLORS: [Color; 6] = [
        rgb(0x3D675F),
        rgb(0x53658A),
        rgb(0x73587B),
        rgb(0x805B49),
        rgb(0x556941),
        rgb(0x4F6474),
    ];
    container::Style::default()
        .background(COLORS[(chat_id.unsigned_abs() % COLORS.len() as u64) as usize])
        .color(Color::WHITE)
        .border(Border::default().rounded(size as f32 / 2.0))
}

pub(in crate::ui) fn badge(theme: &Theme) -> container::Style {
    container::Style::default()
        .background(theme.palette().primary)
        .color(on_accent(theme))
        .border(Border::default().rounded(metrics::BADGE_RADIUS))
}

pub(in crate::ui) fn bubble(
    theme: &Theme,
    outgoing: bool,
    radius: iced::border::Radius,
) -> container::Style {
    let style = if outgoing {
        container::Style::default().background(shade(
            theme,
            colors::LIGHT_OUTGOING,
            colors::DARK_OUTGOING,
        ))
    } else {
        container::Style::default().background(shade(theme, Color::WHITE, colors::DARK_INCOMING))
    };
    style.border(Border::default().rounded(radius))
}

pub(in crate::ui) fn media_badge(_: &Theme) -> container::Style {
    container::Style::default()
        .background(rgb(0x0D171C).scale_alpha(0.82))
        .color(Color::WHITE)
        .border(Border::default().rounded(19.0))
}

pub(in crate::ui) fn media_placeholder(theme: &Theme) -> container::Style {
    container::Style::default()
        .background(input_background(theme))
        .color(shade(theme, colors::LIGHT_MUTED, colors::DARK_MUTED))
        .border(Border::default().rounded(12))
}

pub(in crate::ui) fn media_action(theme: &Theme, status: button::Status) -> button::Style {
    let mut style = toolbar_action(theme, status);
    if style.background.is_none() {
        style.background = Some(input_background(theme).into());
    }
    style.border.radius = 20.0.into();
    style
}

pub(in crate::ui) fn bubble_metadata(theme: &Theme, outgoing: bool) -> text::Style {
    if outgoing {
        text::Style {
            color: Some(shade(theme, rgb(0x41635B), rgb(0xB5CCC5))),
        }
    } else {
        muted_text(theme)
    }
}

pub(in crate::ui) fn accent_text(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.palette().primary),
    }
}

pub(in crate::ui) fn unread_rule(theme: &Theme) -> rule::Style {
    rule::Style {
        color: theme.palette().primary.scale_alpha(0.4),
        ..rule::default(theme)
    }
}

pub(in crate::ui) fn date_chip(theme: &Theme) -> container::Style {
    container::Style::default()
        .background(shade(theme, rgb(0xDEE9E8), rgb(0x253039)))
        .border(Border::default().rounded(12.0))
}

pub(in crate::ui) fn quote(theme: &Theme) -> container::Style {
    container::Style::default()
        .background(theme.palette().text.scale_alpha(colors::HOVER_ALPHA))
        .border(Border::default().rounded(metrics::CHAT_ROW_RADIUS))
}

pub(in crate::ui) fn destructive_action(theme: &Theme, status: button::Status) -> button::Style {
    let mut style = toolbar_action(theme, status);
    if status != button::Status::Disabled {
        style.text_color = theme.palette().danger;
    }
    style
}

pub(in crate::ui) fn viewer_action(theme: &Theme, status: button::Status) -> button::Style {
    let mut style = toolbar_action(theme, status);
    style.text_color = Color::WHITE;
    style.background = Some(match status {
        button::Status::Hovered | button::Status::Pressed => rgb(0x303C46).into(),
        _ => rgb(0x232C35).into(),
    });
    style
}

pub(in crate::ui) fn active_toolbar_action(theme: &Theme, status: button::Status) -> button::Style {
    let mut style = chat_button(theme, status, true);
    style.text_color = theme.palette().primary;
    style
}

pub(in crate::ui) fn toolbar_action(theme: &Theme, status: button::Status) -> button::Style {
    let mut style = chat_button(theme, status, false);
    style.text_color = if status == button::Status::Disabled {
        theme.palette().text.scale_alpha(colors::DISABLED_ALPHA)
    } else {
        shade(theme, colors::LIGHT_MUTED, colors::DARK_MUTED)
    };
    style
}

fn on_accent(theme: &Theme) -> Color {
    shade(theme, Color::WHITE, rgb(0x102A25))
}

pub(in crate::ui) fn primary_action(theme: &Theme, status: button::Status) -> button::Style {
    let mut style = chat_button(theme, status, false);
    let color = match status {
        button::Status::Active => theme.palette().primary,
        button::Status::Hovered => shade(theme, rgb(0x085D51), rgb(0x99EBD6)),
        button::Status::Pressed => shade(theme, rgb(0x094F46), rgb(0x60BFA8)),
        button::Status::Disabled => input_background(theme),
    };
    style.background = Some(color.into());
    if status != button::Status::Disabled {
        style.text_color = on_accent(theme);
    }
    style
}

pub(in crate::ui) fn search(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let mut style = text_input::default(theme, status);
    let focused = matches!(status, text_input::Status::Focused { .. });
    style.background = input_background(theme).into();
    style.border = Border::default()
        .rounded(metrics::EDITOR_RADIUS)
        .width(if focused { 2 } else { 1 })
        .color(if focused {
            focus_color(theme)
        } else {
            border_color(theme)
        });
    style.placeholder = shade(theme, colors::LIGHT_MUTED, colors::DARK_MUTED);
    style
}

pub(in crate::ui) fn composer(theme: &Theme, status: text_editor::Status) -> text_editor::Style {
    let mut style = text_editor::default(theme, status);
    style.background = input_background(theme).into();
    style.border.radius = metrics::EDITOR_RADIUS.into();
    style.placeholder = shade(theme, colors::LIGHT_MUTED, colors::DARK_MUTED);
    let focused = matches!(status, text_editor::Status::Focused { .. });
    style.border.width = if focused { 2.0 } else { 1.0 };
    style.border.color = if focused {
        focus_color(theme)
    } else {
        border_color(theme)
    };
    style
}
