use iced::{
    Element, Fill,
    advanced::widget::Id,
    widget::{button, column, container, image, row, scrollable, text, text_input, tooltip},
};

use crate::app::{self, EmojiCategory, Message};

use super::super::theme::appearance;
use super::controls::{Icon, focus_button, grid_button, icon_button, popup_surface};

struct Emoji {
    glyph: &'static str,
    name: &'static str,
    image_index: usize,
}

const CATALOG: [(EmojiCategory, &str, &[Emoji]); 5] = [
    (
        EmojiCategory::Smileys,
        "Smileys",
        &[
            Emoji {
                glyph: "😀",
                image_index: 0,
                name: "grinning face",
            },
            Emoji {
                glyph: "😊",
                image_index: 1,
                name: "smiling face",
            },
            Emoji {
                glyph: "😂",
                image_index: 2,
                name: "tears of joy",
            },
            Emoji {
                glyph: "🤣",
                image_index: 3,
                name: "rolling on the floor laughing",
            },
            Emoji {
                glyph: "🙂",
                image_index: 4,
                name: "slightly smiling face",
            },
            Emoji {
                glyph: "😉",
                image_index: 5,
                name: "winking face",
            },
            Emoji {
                glyph: "😍",
                image_index: 6,
                name: "heart eyes",
            },
            Emoji {
                glyph: "🥰",
                image_index: 7,
                name: "smiling face with hearts",
            },
            Emoji {
                glyph: "😎",
                image_index: 8,
                name: "sunglasses",
            },
            Emoji {
                glyph: "🤔",
                image_index: 9,
                name: "thinking face",
            },
            Emoji {
                glyph: "😅",
                image_index: 10,
                name: "sweat smile",
            },
            Emoji {
                glyph: "😴",
                image_index: 11,
                name: "sleeping face",
            },
            Emoji {
                glyph: "😭",
                image_index: 12,
                name: "crying face",
            },
            Emoji {
                glyph: "😮",
                image_index: 13,
                name: "surprised face",
            },
            Emoji {
                glyph: "🙃",
                image_index: 14,
                name: "upside-down face",
            },
            Emoji {
                glyph: "🥳",
                image_index: 15,
                name: "partying face",
            },
            Emoji {
                glyph: "🙄",
                image_index: 16,
                name: "rolling eyes",
            },
            Emoji {
                glyph: "🫠",
                image_index: 17,
                name: "melting face",
            },
            Emoji {
                glyph: "🤗",
                image_index: 18,
                name: "hugging face",
            },
            Emoji {
                glyph: "😬",
                image_index: 19,
                name: "grimacing face",
            },
            Emoji {
                glyph: "😃",
                image_index: 20,
                name: "grinning with big eyes",
            },
            Emoji {
                glyph: "😄",
                image_index: 21,
                name: "grinning with smiling eyes",
            },
            Emoji {
                glyph: "😁",
                image_index: 22,
                name: "beaming smile",
            },
            Emoji {
                glyph: "😆",
                image_index: 23,
                name: "squinting grin",
            },
            Emoji {
                glyph: "🥹",
                image_index: 24,
                name: "holding back tears",
            },
            Emoji {
                glyph: "☺️",
                image_index: 25,
                name: "smiling face",
            },
            Emoji {
                glyph: "😇",
                image_index: 26,
                name: "halo",
            },
            Emoji {
                glyph: "😘",
                image_index: 27,
                name: "blowing a kiss",
            },
            Emoji {
                glyph: "😗",
                image_index: 28,
                name: "kissing face",
            },
            Emoji {
                glyph: "😙",
                image_index: 29,
                name: "kissing with smiling eyes",
            },
            Emoji {
                glyph: "😚",
                image_index: 30,
                name: "kissing with closed eyes",
            },
            Emoji {
                glyph: "😋",
                image_index: 31,
                name: "savoring food",
            },
            Emoji {
                glyph: "😛",
                image_index: 32,
                name: "tongue out",
            },
            Emoji {
                glyph: "😜",
                image_index: 33,
                name: "winking tongue",
            },
            Emoji {
                glyph: "🤪",
                image_index: 34,
                name: "zany face",
            },
            Emoji {
                glyph: "😝",
                image_index: 35,
                name: "squinting tongue",
            },
            Emoji {
                glyph: "🤑",
                image_index: 36,
                name: "money mouth",
            },
            Emoji {
                glyph: "🤓",
                image_index: 37,
                name: "nerd face",
            },
            Emoji {
                glyph: "🤩",
                image_index: 38,
                name: "star struck",
            },
            Emoji {
                glyph: "😏",
                image_index: 39,
                name: "smirking",
            },
            Emoji {
                glyph: "😒",
                image_index: 40,
                name: "unamused",
            },
            Emoji {
                glyph: "😞",
                image_index: 41,
                name: "disappointed",
            },
            Emoji {
                glyph: "😔",
                image_index: 42,
                name: "pensive",
            },
            Emoji {
                glyph: "😟",
                image_index: 43,
                name: "worried",
            },
            Emoji {
                glyph: "😕",
                image_index: 44,
                name: "confused",
            },
            Emoji {
                glyph: "🙁",
                image_index: 45,
                name: "slightly frowning",
            },
            Emoji {
                glyph: "☹️",
                image_index: 46,
                name: "frowning face",
            },
            Emoji {
                glyph: "😣",
                image_index: 47,
                name: "persevering",
            },
            Emoji {
                glyph: "😖",
                image_index: 48,
                name: "confounded",
            },
            Emoji {
                glyph: "😫",
                image_index: 49,
                name: "tired",
            },
            Emoji {
                glyph: "😩",
                image_index: 50,
                name: "weary",
            },
            Emoji {
                glyph: "🥺",
                image_index: 51,
                name: "pleading",
            },
            Emoji {
                glyph: "😢",
                image_index: 52,
                name: "crying",
            },
            Emoji {
                glyph: "😤",
                image_index: 53,
                name: "steam from nose",
            },
            Emoji {
                glyph: "😠",
                image_index: 54,
                name: "angry",
            },
            Emoji {
                glyph: "😡",
                image_index: 55,
                name: "enraged",
            },
            Emoji {
                glyph: "🤬",
                image_index: 56,
                name: "swearing",
            },
            Emoji {
                glyph: "🤯",
                image_index: 57,
                name: "exploding head",
            },
            Emoji {
                glyph: "😳",
                image_index: 58,
                name: "flushed",
            },
            Emoji {
                glyph: "🥵",
                image_index: 59,
                name: "hot face",
            },
            Emoji {
                glyph: "🥶",
                image_index: 60,
                name: "cold face",
            },
            Emoji {
                glyph: "😱",
                image_index: 61,
                name: "screaming",
            },
            Emoji {
                glyph: "😨",
                image_index: 62,
                name: "fearful",
            },
            Emoji {
                glyph: "😰",
                image_index: 63,
                name: "anxious",
            },
            Emoji {
                glyph: "😥",
                image_index: 64,
                name: "sad but relieved",
            },
            Emoji {
                glyph: "😓",
                image_index: 65,
                name: "downcast with sweat",
            },
            Emoji {
                glyph: "🤭",
                image_index: 66,
                name: "hand over mouth",
            },
            Emoji {
                glyph: "🤫",
                image_index: 67,
                name: "shushing",
            },
            Emoji {
                glyph: "🤥",
                image_index: 68,
                name: "lying face",
            },
            Emoji {
                glyph: "😶",
                image_index: 69,
                name: "no mouth",
            },
            Emoji {
                glyph: "😐",
                image_index: 70,
                name: "neutral",
            },
            Emoji {
                glyph: "😑",
                image_index: 71,
                name: "expressionless",
            },
            Emoji {
                glyph: "😯",
                image_index: 72,
                name: "hushed",
            },
            Emoji {
                glyph: "😲",
                image_index: 73,
                name: "astonished",
            },
            Emoji {
                glyph: "🥱",
                image_index: 74,
                name: "yawning",
            },
            Emoji {
                glyph: "😦",
                image_index: 75,
                name: "frowning open mouth",
            },
            Emoji {
                glyph: "😧",
                image_index: 76,
                name: "anguished",
            },
            Emoji {
                glyph: "😪",
                image_index: 77,
                name: "sleepy",
            },
            Emoji {
                glyph: "🤤",
                image_index: 78,
                name: "drooling",
            },
            Emoji {
                glyph: "😮‍💨",
                image_index: 79,
                name: "exhaling",
            },
            Emoji {
                glyph: "🤐",
                image_index: 80,
                name: "zipper mouth",
            },
            Emoji {
                glyph: "🥴",
                image_index: 81,
                name: "woozy",
            },
            Emoji {
                glyph: "🤢",
                image_index: 82,
                name: "nauseated",
            },
            Emoji {
                glyph: "🤮",
                image_index: 83,
                name: "vomiting",
            },
            Emoji {
                glyph: "🤧",
                image_index: 84,
                name: "sneezing",
            },
            Emoji {
                glyph: "😷",
                image_index: 85,
                name: "face mask",
            },
            Emoji {
                glyph: "🤒",
                image_index: 86,
                name: "thermometer",
            },
            Emoji {
                glyph: "🤕",
                image_index: 87,
                name: "head bandage",
            },
        ],
    ),
    (
        EmojiCategory::People,
        "People",
        &[
            Emoji {
                glyph: "👋",
                image_index: 88,
                name: "waving hand",
            },
            Emoji {
                glyph: "👍",
                image_index: 89,
                name: "thumbs up",
            },
            Emoji {
                glyph: "👏",
                image_index: 90,
                name: "clapping hands",
            },
            Emoji {
                glyph: "🙌",
                image_index: 91,
                name: "raising hands",
            },
            Emoji {
                glyph: "🙏",
                image_index: 92,
                name: "folded hands",
            },
            Emoji {
                glyph: "✌️",
                image_index: 93,
                name: "victory hand",
            },
            Emoji {
                glyph: "🤝",
                image_index: 94,
                name: "handshake",
            },
            Emoji {
                glyph: "👩‍💻",
                image_index: 95,
                name: "woman technologist",
            },
            Emoji {
                glyph: "🧑‍🔧",
                image_index: 96,
                name: "mechanic",
            },
            Emoji {
                glyph: "🫶",
                image_index: 97,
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
                image_index: 98,
                name: "herb leaf",
            },
            Emoji {
                glyph: "🌱",
                image_index: 99,
                name: "seedling",
            },
            Emoji {
                glyph: "🌻",
                image_index: 100,
                name: "sunflower",
            },
            Emoji {
                glyph: "🌙",
                image_index: 101,
                name: "crescent moon",
            },
            Emoji {
                glyph: "☀️",
                image_index: 102,
                name: "sun",
            },
            Emoji {
                glyph: "🌧️",
                image_index: 103,
                name: "cloud with rain",
            },
            Emoji {
                glyph: "🐈",
                image_index: 104,
                name: "cat",
            },
            Emoji {
                glyph: "🐕",
                image_index: 105,
                name: "dog",
            },
            Emoji {
                glyph: "🦋",
                image_index: 106,
                name: "butterfly",
            },
            Emoji {
                glyph: "🏔️",
                image_index: 107,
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
                image_index: 108,
                name: "coffee",
            },
            Emoji {
                glyph: "🍵",
                image_index: 109,
                name: "tea",
            },
            Emoji {
                glyph: "🍕",
                image_index: 110,
                name: "pizza",
            },
            Emoji {
                glyph: "🥐",
                image_index: 111,
                name: "croissant",
            },
            Emoji {
                glyph: "🍎",
                image_index: 112,
                name: "red apple",
            },
            Emoji {
                glyph: "🍋",
                image_index: 113,
                name: "lemon",
            },
            Emoji {
                glyph: "🍫",
                image_index: 114,
                name: "chocolate",
            },
            Emoji {
                glyph: "🎂",
                image_index: 115,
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
                image_index: 116,
                name: "red heart",
            },
            Emoji {
                glyph: "💚",
                image_index: 117,
                name: "green heart",
            },
            Emoji {
                glyph: "✨",
                image_index: 118,
                name: "sparkles",
            },
            Emoji {
                glyph: "⭐",
                image_index: 119,
                name: "star",
            },
            Emoji {
                glyph: "✅",
                image_index: 120,
                name: "check mark",
            },
            Emoji {
                glyph: "❗",
                image_index: 121,
                name: "exclamation mark",
            },
            Emoji {
                glyph: "🎉",
                image_index: 122,
                name: "party popper",
            },
            Emoji {
                glyph: "💬",
                image_index: 123,
                name: "speech balloon",
            },
            Emoji {
                glyph: "🔥",
                image_index: 124,
                name: "fire",
            },
            Emoji {
                glyph: "📌",
                image_index: 125,
                name: "pushpin",
            },
        ],
    ),
];

fn emoji_image(index: usize) -> Option<image::Handle> {
    const GLYPH_BYTES: usize = 36 * 36 * 4;
    static GLYPHS: std::sync::OnceLock<Box<[image::Handle]>> = std::sync::OnceLock::new();
    GLYPHS
        .get_or_init(|| {
            include_bytes!("noto-3d-emoji.rgba")
                .chunks_exact(GLYPH_BYTES)
                .map(|rgba| image::Handle::from_rgba(36, 36, rgba.to_vec()))
                .collect()
        })
        .get(index)
        .cloned()
}

fn tabs(state: &app::State) -> Element<'_, Message> {
    let stickers = state.sticker_picker().is_some();
    row![
        focus_button(
            button("Emoji")
                .style(move |theme, status| appearance::chat_button(theme, status, !stickers)),
            stickers.then_some(Message::ShowEmojiTab),
            None
        ),
        focus_button(
            button("Stickers")
                .style(move |theme, status| appearance::chat_button(theme, status, stickers)),
            (!stickers && state.can_send_stickers()).then_some(Message::ShowStickersTab),
            None
        ),
        iced::widget::space().width(Fill),
        icon_button(
            Icon::Close,
            "Close selector (Esc)",
            28,
            Some(Message::CloseEmoji),
            appearance::toolbar_action
        ),
    ]
    .align_y(iced::Alignment::Center)
    .into()
}

fn sticker_grid<'a>(
    state: &'a app::State,
    picker: &'a app::StickerPicker,
    width: f32,
) -> Element<'a, Message> {
    let packs = match picker.packs.as_ref() {
        None => return text("Loading sticker packs…").into(),
        Some(Err(error)) => {
            return column![
                text(*error),
                button("Retry").on_press(Message::ShowStickersTab)
            ]
            .spacing(8)
            .into();
        }
        Some(Ok(packs)) if packs.is_empty() => return text("No installed sticker packs").into(),
        Some(Ok(packs)) => packs,
    };
    let mut pack_buttons = row![].spacing(4);
    for pack in packs {
        let selected = picker.selected == Some(pack.id);
        pack_buttons = pack_buttons.push(focus_button(
            button(text(pack.title.as_ref()).size(12))
                .style(move |theme, status| appearance::chat_button(theme, status, selected)),
            Some(Message::SelectStickerPack(pack.id)),
            None,
        ));
    }
    let list = scrollable(pack_buttons).direction(scrollable::Direction::Horizontal(
        scrollable::Scrollbar::new().width(4).scroller_width(4),
    ));
    let grid: Element<'_, Message> = match (picker.selected, picker.stickers.as_ref()) {
        (_, None) => text("Loading stickers…").into(),
        (Some(id), Some(Err(error))) => column![
            text(*error),
            button("Retry").on_press(Message::SelectStickerPack(id))
        ]
        .spacing(8)
        .into(),
        (_, Some(Ok(stickers))) if stickers.is_empty() => text("This sticker pack is empty").into(),
        (Some(id), Some(Ok(stickers))) => {
            const CELL: f32 = 57.0;
            const STEP: f32 = 61.0;
            let columns = ((width - 24.0) / STEP).floor().max(1.0) as usize;
            let mut grid = column![].spacing(STEP - CELL);
            for stickers in stickers.chunks(columns) {
                let mut cells = row![].spacing(STEP - CELL);
                for sticker in stickers {
                    let graphic: Element<'_, Message> = sticker
                        .preview
                        .as_ref()
                        .and_then(|source| state.sticker_preview(source))
                        .map_or_else(
                            || {
                                text(if sticker.emoji.is_empty() {
                                    "Sticker"
                                } else {
                                    sticker.emoji.as_ref()
                                })
                                .size(18)
                                .into()
                            },
                            |handle| image(handle.clone()).width(49).height(49).into(),
                        );
                    cells = cells.push(focus_button(
                        button(container(graphic).center(CELL))
                            .width(CELL)
                            .height(CELL)
                            .padding(0)
                            .style(appearance::toolbar_action),
                        state
                            .can_send_stickers()
                            .then_some(Message::SendSticker(sticker.file_id)),
                        None,
                    ));
                }
                grid = grid.push(cells);
            }
            scrollable(grid)
                .id("sticker-grid")
                .height(Fill)
                .on_scroll(move |viewport| {
                    let y = viewport.absolute_offset().y;
                    let start = (y / STEP).floor() as usize * columns;
                    let end = ((y + viewport.bounds().height) / STEP).ceil() as usize * columns;
                    Message::StickersVisible {
                        set_id: id,
                        start,
                        end,
                    }
                })
                .into()
        }
        (None, Some(_)) => text("Choose a sticker pack").into(),
    };
    column![list, grid].spacing(8).height(Fill).into()
}

pub(in crate::ui) fn view(state: &app::State, width: f32, height: f32) -> Element<'_, Message> {
    let Some(picker) = state.emoji_picker() else {
        return iced::widget::space().into();
    };
    if let Some(stickers) = state.sticker_picker() {
        return popup_surface(
            container(column![tabs(state), sticker_grid(state, stickers, width)].spacing(6))
                .width(width)
                .height(height)
                .padding(10)
                .into(),
            None,
            8.0,
        );
    }
    let mut categories = row![].spacing(3);
    for (category, label) in std::iter::once((EmojiCategory::Recent, "Recent"))
        .filter(|_| !state.recent_emojis().is_empty())
        .chain(CATALOG.iter().map(|&(category, name, _)| (category, name)))
    {
        let selected = picker.category == category && picker.query.is_empty();
        let glyph = match category {
            EmojiCategory::Recent => "◷",
            EmojiCategory::Smileys => "☺",
            EmojiCategory::People => "👋",
            EmojiCategory::Nature => "🌿",
            EmojiCategory::Food => "☕",
            EmojiCategory::Symbols => "♡",
        };
        categories = categories.push(tooltip(
            focus_button(
                button(text(glyph).size(17))
                    .width(31)
                    .height(29)
                    .padding(3)
                    .style(move |theme, status| appearance::chat_button(theme, status, selected)),
                Some(Message::SelectEmojiCategory(category)),
                None,
            ),
            text(label).size(12),
            tooltip::Position::Top,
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
    let columns = (((width - 22.0) / 36.0) as usize).clamp(1, 8);
    let cell_count = emojis.len();
    let mut grid = column![].spacing(3).width(Fill);
    for (grid_row, chunk) in emojis.chunks(columns).enumerate() {
        let mut cells = row![].spacing(4);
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
            let graphic: Element<'_, Message> = emoji_image(emoji.image_index).map_or_else(
                || text(emoji.glyph).size(21).into(),
                |handle| image(handle).width(24).height(24).into(),
            );
            let cell = grid_button(
                button(container(graphic).center(32))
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
    let content = container(
        column![
            tabs(state),
            text_input("Search emoji", &picker.query)
                .id("emoji-search")
                .size(13)
                .padding([8, 10])
                .style(appearance::search)
                .on_input(Message::EmojiSearchChanged),
            scrollable(grid).id("emoji-grid").height(Fill),
            scrollable(categories)
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(4).scroller_width(4)
                ))
                .width(Fill),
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
