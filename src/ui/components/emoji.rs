use iced::{
    Element, Fill,
    advanced::widget::Id,
    widget::{button, column, container, row, scrollable, text, text_input, tooltip},
};

use crate::app::{self, EmojiCategory, Message};

use super::super::theme::{appearance, typography as ty};
use super::controls::{Icon, focus_button, grid_button, icon_button, popup_surface};

struct Emoji {
    glyph: &'static str,
    name: &'static str,
}

const CATALOG: [(EmojiCategory, &str, &[Emoji]); 5] = [
    (
        EmojiCategory::Smileys,
        "Smileys",
        &[
            Emoji {
                glyph: "😀",
                name: "grinning face",
            },
            Emoji {
                glyph: "😊",
                name: "smiling face",
            },
            Emoji {
                glyph: "😂",
                name: "tears of joy",
            },
            Emoji {
                glyph: "🤣",
                name: "rolling on the floor laughing",
            },
            Emoji {
                glyph: "🙂",
                name: "slightly smiling face",
            },
            Emoji {
                glyph: "😉",
                name: "winking face",
            },
            Emoji {
                glyph: "😍",
                name: "heart eyes",
            },
            Emoji {
                glyph: "🥰",
                name: "smiling face with hearts",
            },
            Emoji {
                glyph: "😎",
                name: "sunglasses",
            },
            Emoji {
                glyph: "🤔",
                name: "thinking face",
            },
            Emoji {
                glyph: "😅",
                name: "sweat smile",
            },
            Emoji {
                glyph: "😴",
                name: "sleeping face",
            },
            Emoji {
                glyph: "😭",
                name: "crying face",
            },
            Emoji {
                glyph: "😮",
                name: "surprised face",
            },
            Emoji {
                glyph: "🙃",
                name: "upside-down face",
            },
            Emoji {
                glyph: "🥳",
                name: "partying face",
            },
            Emoji {
                glyph: "🙄",
                name: "rolling eyes",
            },
            Emoji {
                glyph: "🫠",
                name: "melting face",
            },
            Emoji {
                glyph: "🤗",
                name: "hugging face",
            },
            Emoji {
                glyph: "😬",
                name: "grimacing face",
            },
        ],
    ),
    (
        EmojiCategory::People,
        "People",
        &[
            Emoji {
                glyph: "👋",
                name: "waving hand",
            },
            Emoji {
                glyph: "👍",
                name: "thumbs up",
            },
            Emoji {
                glyph: "👏",
                name: "clapping hands",
            },
            Emoji {
                glyph: "🙌",
                name: "raising hands",
            },
            Emoji {
                glyph: "🙏",
                name: "folded hands",
            },
            Emoji {
                glyph: "✌️",
                name: "victory hand",
            },
            Emoji {
                glyph: "🤝",
                name: "handshake",
            },
            Emoji {
                glyph: "👩‍💻",
                name: "woman technologist",
            },
            Emoji {
                glyph: "🧑‍🔧",
                name: "mechanic",
            },
            Emoji {
                glyph: "🫶",
                name: "heart hands",
            },
        ],
    ),
    (
        EmojiCategory::Nature,
        "Nature",
        &[
            Emoji {
                glyph: "🌿",
                name: "herb leaf",
            },
            Emoji {
                glyph: "🌱",
                name: "seedling",
            },
            Emoji {
                glyph: "🌻",
                name: "sunflower",
            },
            Emoji {
                glyph: "🌙",
                name: "crescent moon",
            },
            Emoji {
                glyph: "☀️",
                name: "sun",
            },
            Emoji {
                glyph: "🌧️",
                name: "cloud with rain",
            },
            Emoji {
                glyph: "🐈",
                name: "cat",
            },
            Emoji {
                glyph: "🐕",
                name: "dog",
            },
            Emoji {
                glyph: "🦋",
                name: "butterfly",
            },
            Emoji {
                glyph: "🏔️",
                name: "snow-capped mountain",
            },
        ],
    ),
    (
        EmojiCategory::Food,
        "Food",
        &[
            Emoji {
                glyph: "☕",
                name: "coffee",
            },
            Emoji {
                glyph: "🍵",
                name: "tea",
            },
            Emoji {
                glyph: "🍕",
                name: "pizza",
            },
            Emoji {
                glyph: "🥐",
                name: "croissant",
            },
            Emoji {
                glyph: "🍎",
                name: "red apple",
            },
            Emoji {
                glyph: "🍋",
                name: "lemon",
            },
            Emoji {
                glyph: "🍫",
                name: "chocolate",
            },
            Emoji {
                glyph: "🎂",
                name: "birthday cake",
            },
        ],
    ),
    (
        EmojiCategory::Symbols,
        "Symbols",
        &[
            Emoji {
                glyph: "❤️",
                name: "red heart",
            },
            Emoji {
                glyph: "💚",
                name: "green heart",
            },
            Emoji {
                glyph: "✨",
                name: "sparkles",
            },
            Emoji {
                glyph: "⭐",
                name: "star",
            },
            Emoji {
                glyph: "✅",
                name: "check mark",
            },
            Emoji {
                glyph: "❗",
                name: "exclamation mark",
            },
            Emoji {
                glyph: "🎉",
                name: "party popper",
            },
            Emoji {
                glyph: "💬",
                name: "speech balloon",
            },
            Emoji {
                glyph: "🔥",
                name: "fire",
            },
            Emoji {
                glyph: "📌",
                name: "pushpin",
            },
        ],
    ),
];

pub(in crate::ui) fn view(state: &app::State, width: f32, height: f32) -> Element<'_, Message> {
    let Some(picker) = state.emoji_picker() else {
        return iced::widget::space().into();
    };
    let mut categories = row![].spacing(2);
    for (category, label) in std::iter::once((EmojiCategory::Recent, "Recent"))
        .filter(|_| !state.recent_emojis().is_empty())
        .chain(CATALOG.iter().map(|&(category, name, _)| (category, name)))
    {
        let selected = picker.category == category && picker.query.is_empty();
        categories = categories.push(focus_button(
            button(text(label).size(12))
                .padding([5, 7])
                .style(move |theme, status| appearance::chat_button(theme, status, selected)),
            Some(Message::SelectEmojiCategory(category)),
            None,
        ));
    }
    let query = picker.query.trim().to_ascii_lowercase();
    let emojis = if !query.is_empty() {
        CATALOG
            .iter()
            .flat_map(|(_, _, group)| group.iter())
            .filter(|emoji| emoji.name.contains(&query) || emoji.glyph.contains(&query))
            .collect::<Vec<_>>()
    } else if picker.category == EmojiCategory::Recent {
        state
            .recent_emojis()
            .iter()
            .filter_map(|glyph| {
                CATALOG
                    .iter()
                    .flat_map(|(_, _, group)| group.iter())
                    .find(|emoji| emoji.glyph == *glyph)
            })
            .collect()
    } else {
        CATALOG
            .iter()
            .filter(|(category, _, _)| *category == picker.category)
            .flat_map(|(_, _, group)| group.iter())
            .collect()
    };
    let columns = (((width - 20.0 + 3.0) / 35.0) as usize).clamp(1, 8);
    let cell_count = emojis.len();
    let mut grid = column![].spacing(3).width(Fill);
    for (grid_row, chunk) in emojis.chunks(columns).enumerate() {
        let mut cells = row![].spacing(3);
        for (col, emoji) in chunk.iter().enumerate() {
            let index = grid_row * columns + col;
            let navigate = |target: Option<usize>| {
                target
                    .filter(|&target| target < cell_count)
                    .map(|index| Message::FocusEmoji {
                        index,
                        row: index / columns,
                    })
            };
            let navigation = [
                navigate(index.checked_sub(1).filter(|_| col > 0)),
                navigate((col + 1 < columns).then_some(index + 1)),
                navigate(index.checked_sub(columns)),
                navigate(Some(index + columns)),
            ];
            let active = picker.active == Some(index);
            let cell = grid_button(
                button(container(text(emoji.glyph).size(21)).center(32))
                    .width(32)
                    .height(32)
                    .padding(0)
                    .style(move |theme, status| appearance::chat_button(theme, status, active)),
                Message::InsertEmoji(emoji.glyph),
                Id::from(format!("emoji-{index}")),
                navigation,
            );
            cells = cells.push(
                tooltip(
                    cell,
                    text(emoji.name).size(12),
                    tooltip::Position::FollowCursor,
                )
                .delay(std::time::Duration::from_millis(450))
                .style(appearance::popup),
            );
        }
        grid = grid.push(cells);
    }
    if emojis.is_empty() {
        grid = grid.push(
            text("No matching emoji")
                .size(13)
                .style(appearance::muted_text),
        );
    }
    let close = icon_button(
        Icon::Close,
        "Close emoji (Esc)",
        36,
        Some(Message::CloseEmoji),
        appearance::toolbar_action,
    );
    let content = container(
        column![
            row![
                text("Emoji").size(16).font(ty::HEADING_FONT).width(Fill),
                close
            ]
            .align_y(iced::Alignment::Center),
            text_input("Search emoji", &picker.query)
                .id("emoji-search")
                .size(13)
                .padding([8, 10])
                .style(appearance::search)
                .on_input(Message::EmojiSearchChanged),
            scrollable(categories)
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(4).scroller_width(4)
                ))
                .width(Fill),
            scrollable(grid).id("emoji-grid").height(Fill),
        ]
        .spacing(6),
    )
    .width(width)
    .height(height)
    .padding(10)
    .into();
    let animation =
        (!state.reduce_motion()).then_some((picker.opened, std::time::Duration::from_millis(175)));
    popup_surface(content, animation, 8.0)
}
