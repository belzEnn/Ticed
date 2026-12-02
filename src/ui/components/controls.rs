use std::time::Duration;

use iced::{
    Color, Element, Event, Length, Rectangle, Renderer, Size, Theme,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, renderer,
        widget::{Tree, tree},
    },
    mouse,
    widget::{button, container, text, tooltip},
};

use crate::app;

use super::super::theme::appearance;

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Menu,
    Search,
    Close,
    Send,
    Save,
    Down,
}

impl Icon {
    // Each row encodes the filled pixels of an original 12 × 12 icon.
    fn mask(self) -> [u16; 12] {
        match self {
            Self::Menu => [0, 0, 0x3fc, 0x3fc, 0, 0x3fc, 0x3fc, 0, 0x3fc, 0x3fc, 0, 0],
            Self::Search => [
                0x0f0, 0x108, 0x204, 0x204, 0x204, 0x204, 0x108, 0x0f0, 0x018, 0x00c, 0x006, 0x002,
            ],
            Self::Close => [
                0, 0x402, 0x606, 0x30c, 0x198, 0x0f0, 0x0f0, 0x198, 0x30c, 0x606, 0x402, 0,
            ],
            Self::Send => [
                0x002, 0x00e, 0x03a, 0x0ca, 0x30a, 0xc0a, 0x3fa, 0x0ca, 0x03a, 0x00e, 0x002, 0,
            ],
            Self::Save => [
                0, 0x002, 0x006, 0x00c, 0x018, 0x830, 0xc60, 0x6c0, 0x380, 0x100, 0, 0,
            ],
            Self::Down => [
                0, 0x060, 0x060, 0x060, 0x060, 0x060, 0x264, 0x36c, 0x1f8, 0x0f0, 0x060, 0,
            ],
        }
    }
}

impl Widget<app::Message, Theme, Renderer> for Icon {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(18.0), Length::Fixed(18.0))
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, _: &layout::Limits) -> layout::Node {
        layout::Node::new(Size::new(18.0, 18.0))
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        self.paint(renderer, layout.position(), style.text_color);
    }
}

impl Icon {
    pub(super) fn paint(self, renderer: &mut Renderer, origin: iced::Point, color: Color) {
        use iced::advanced::Renderer as _;
        for (y, mut bits) in self.mask().into_iter().enumerate() {
            while bits != 0 {
                let right = bits.trailing_zeros();
                let count = (bits >> right).trailing_ones();
                bits &= !(((1 << count) - 1) << right);
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: origin.x + (12 - count - right) as f32 * 1.5,
                            y: origin.y + y as f32 * 1.5,
                            width: count as f32 * 1.5,
                            height: 1.5,
                        },
                        ..renderer::Quad::default()
                    },
                    color,
                );
            }
        }
    }
}

pub(super) fn icon_button<'a>(
    icon: Icon,
    label: &'static str,
    size: u32,
    action: Option<app::Message>,
    style: fn(&Theme, button::Status) -> button::Style,
) -> Element<'a, app::Message> {
    tooltip(
        button(container(Element::new(icon)).center(size))
            .width(size)
            .height(size)
            .padding(0)
            .style(style)
            .on_press_maybe(action),
        text(label).size(12),
        tooltip::Position::FollowCursor,
    )
    .delay(Duration::from_millis(450))
    .style(appearance::popup)
    .into()
}

pub(in crate::ui) struct Divider {
    pub dragging: bool,
    pub sidebar_width: f32,
}

impl Divider {
    fn hit(layout: Layout<'_>, cursor: mouse::Cursor) -> bool {
        let mut bounds = layout.bounds();
        bounds.x -= 3.5;
        bounds.width = 8.0;
        cursor.is_over(bounds)
    }
}

impl Widget<app::Message, Theme, Renderer> for Divider {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Option<iced::advanced::mouse::Click>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(None::<iced::advanced::mouse::Click>)
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(1.0), Length::Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(Size::new(1.0, limits.max().height))
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let color: Color = if self.dragging || Self::hit(layout, cursor) {
            theme.palette().primary
        } else {
            appearance::border_color(theme)
        };
        renderer.fill_quad(
            renderer::Quad {
                bounds: layout.bounds(),
                ..renderer::Quad::default()
            },
            color,
        );
    }

    fn mouse_interaction(
        &self,
        _: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        if self.dragging || Self::hit(layout, cursor) {
            mouse::Interaction::ResizingHorizontally
        } else {
            mouse::Interaction::None
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, app::Message>,
        _: &Rectangle,
    ) {
        let action = match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                if Self::hit(layout, cursor) =>
            {
                let Some(position) = cursor.position() else {
                    return;
                };
                let previous = tree
                    .state
                    .downcast_mut::<Option<iced::advanced::mouse::Click>>();
                let click =
                    iced::advanced::mouse::Click::new(position, mouse::Button::Left, *previous);
                *previous = Some(click);
                if click.kind() == iced::advanced::mouse::click::Kind::Double {
                    app::Message::ResetSidebarWidth
                } else {
                    app::Message::StartSidebarDrag {
                        origin: position.x,
                        width: self.sidebar_width,
                    }
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if self.dragging => {
                if let Some(click) = tree
                    .state
                    .downcast_mut::<Option<iced::advanced::mouse::Click>>()
                    && (position.x - click.position().x).abs() > 5.0
                {
                    *tree
                        .state
                        .downcast_mut::<Option<iced::advanced::mouse::Click>>() = None;
                }
                app::Message::MoveSidebarDivider(position.x)
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if self.dragging => {
                app::Message::FinishSidebarDrag
            }
            _ => return,
        };
        shell.publish(action);
        shell.capture_event();
    }
}
