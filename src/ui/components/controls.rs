use std::time::Duration;

use iced::{
    Color, Element, Event, Length, Rectangle, Renderer, Size, Theme,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, renderer,
        widget::{Id, Operation, Tree, operation, tree},
    },
    keyboard::{self, key::Named},
    mouse,
    widget::{button, container, text, tooltip},
};

use crate::app;

use super::super::theme::appearance;

#[derive(Clone, Copy)]
pub(in crate::ui) enum Icon {
    Menu,
    Search,
    Close,
    Send,
    Save,
    Down,
    Emoji,
    Microphone,
    Attach,
    Download,
    Play,
    File,
    Retry,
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
            Self::Emoji => [
                0x0f0, 0x108, 0x204, 0x402, 0x492, 0x492, 0x402, 0x50a, 0x294, 0x1e8, 0x108, 0x0f0,
            ],
            Self::Microphone => [
                0x060, 0x090, 0x090, 0x090, 0x090, 0x090, 0x264, 0x204, 0x108, 0x0f0, 0x060, 0x0f0,
            ],
            Self::Attach => [
                0x01c, 0x032, 0x062, 0x0cc, 0x198, 0x332, 0x666, 0x4cc, 0x598, 0x530, 0x460, 0x380,
            ],
            Self::Download => [
                0, 0x060, 0x060, 0x060, 0x264, 0x36c, 0x1f8, 0x0f0, 0x060, 0, 0x7fe, 0x7fe,
            ],
            Self::Play => [
                0, 0x200, 0x380, 0x3e0, 0x3f8, 0x3fe, 0x3f8, 0x3e0, 0x380, 0x200, 0, 0,
            ],
            Self::File => [
                0x3c0, 0x260, 0x230, 0x218, 0x3f8, 0x208, 0x278, 0x208, 0x278, 0x208, 0x3f8, 0,
            ],
            Self::Retry => [
                0x1f0, 0x30c, 0x406, 0x40e, 0x01e, 0x03e, 0, 0x402, 0x606, 0x30c, 0x1f8, 0,
            ],
        }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Icon {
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

pub(in crate::ui) fn icon_button<'a, Message: Clone + 'a>(
    icon: Icon,
    label: &'static str,
    size: u32,
    action: Option<Message>,
    style: fn(&Theme, button::Status) -> button::Style,
) -> Element<'a, Message> {
    tooltip(
        focus_button(
            button(container(Element::new(icon)).center(size))
                .width(size)
                .height(size)
                .padding(0)
                .style(style),
            action,
            None,
        ),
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
    pub dock: bool,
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
                        dock: self.dock,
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

pub(in crate::ui) fn focus_button<'a, Message: Clone + 'a>(
    button: button::Button<'a, Message>,
    action: Option<Message>,
    id: Option<Id>,
) -> Element<'a, Message> {
    Element::new(FocusButton {
        content: button.on_press_maybe(action.clone()).into(),
        action,
        id,
        navigation: None,
    })
}

pub(super) fn grid_button<'a, Message: Clone + 'a>(
    button: button::Button<'a, Message>,
    action: Message,
    id: Id,
    navigation: [Option<Message>; 4],
) -> Element<'a, Message> {
    Element::new(FocusButton {
        content: button.on_press(action.clone()).into(),
        action: Some(action),
        id: Some(id),
        navigation: Some(navigation),
    })
}

struct FocusButton<'a, Message> {
    content: Element<'a, Message>,
    action: Option<Message>,
    id: Option<Id>,
    navigation: Option<[Option<Message>; 4]>,
}

struct ButtonFocus {
    focused: bool,
    id: Option<Id>,
}

impl operation::Focusable for ButtonFocus {
    fn is_focused(&self) -> bool {
        self.focused
    }
    fn focus(&mut self) {
        self.focused = true;
    }
    fn unfocus(&mut self) {
        self.focused = false;
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for FocusButton<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<ButtonFocus>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(ButtonFocus {
            focused: false,
            id: self.id.clone(),
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        let focus = tree.state.downcast_mut::<ButtonFocus>();
        if focus.id != self.id || self.action.is_none() {
            focus.focused = false;
            focus.id.clone_from(&self.id);
        }
        tree.diff_children(&[&self.content]);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if self.action.is_some() {
            operation.focusable(
                self.id.as_ref(),
                layout.bounds(),
                tree.state.downcast_mut::<ButtonFocus>(),
            );
        }
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        if tree.state.downcast_ref::<ButtonFocus>().focused
            && let Some(clip) = viewport.intersection(&layout.bounds())
        {
            renderer.with_layer(clip, |renderer| {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: layout.bounds(),
                        border: iced::Border::default()
                            .width(2)
                            .color(appearance::focus_color(theme))
                            .rounded(8),
                        ..renderer::Quad::default()
                    },
                    Color::TRANSPARENT,
                )
            });
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let focus = tree.state.downcast_mut::<ButtonFocus>();
        if focus.focused
            && let Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key),
                modifiers,
                repeat,
                ..
            }) = event
            && !modifiers.control()
            && !modifiers.alt()
            && !modifiers.logo()
        {
            let action = match key {
                Named::Enter | Named::Space if !repeat => self.action.as_ref(),
                key => {
                    let index = match key {
                        Named::ArrowLeft => Some(0),
                        Named::ArrowRight => Some(1),
                        Named::ArrowUp => Some(2),
                        Named::ArrowDown => Some(3),
                        _ => None,
                    };
                    index.and_then(|index| self.navigation.as_ref()?.get(index)?.as_ref())
                }
            };
            if let Some(action) = action {
                shell.publish(action.clone());
                shell.capture_event();
                return;
            }
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: iced::Vector,
    ) -> Option<iced::advanced::overlay::Element<'a, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

pub(in crate::ui) fn disable_interaction(
    element: Element<'_, app::Message>,
    disabled: bool,
) -> Element<'_, app::Message> {
    if disabled {
        Element::new(InteractionGate(element))
    } else {
        element
    }
}

struct InteractionGate<'a>(Element<'a, app::Message>);

impl Widget<app::Message, Theme, Renderer> for InteractionGate<'_> {
    fn size(&self) -> Size<Length> {
        self.0.as_widget().size()
    }
    fn tag(&self) -> tree::Tag {
        self.0.as_widget().tag()
    }
    fn state(&self) -> tree::State {
        self.0.as_widget().state()
    }
    fn children(&self) -> Vec<Tree> {
        self.0.as_widget().children()
    }
    fn diff(&self, tree: &mut Tree) {
        self.0.as_widget().diff(tree);
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.0.as_widget_mut().layout(tree, renderer, limits)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.0.as_widget().draw(
            tree,
            renderer,
            theme,
            style,
            layout,
            mouse::Cursor::Unavailable,
            viewport,
        );
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        _: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, app::Message>,
        viewport: &Rectangle,
    ) {
        if matches!(
            event,
            Event::Window(iced::window::Event::RedrawRequested(_))
        ) {
            self.0.as_widget_mut().update(
                tree,
                event,
                layout,
                mouse::Cursor::Unavailable,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }
}

pub(super) fn popup_surface<'a>(
    content: Element<'a, app::Message>,
    animation: Option<(iced::time::Instant, Duration)>,
    rise: f32,
) -> Element<'a, app::Message> {
    Element::new(PopupSurface {
        content,
        animation,
        rise,
    })
}

struct PopupSurface<'a> {
    content: Element<'a, app::Message>,
    animation: Option<(iced::time::Instant, Duration)>,
    rise: f32,
}

impl Widget<app::Message, Theme, Renderer> for PopupSurface<'_> {
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }
    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }
    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }
    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(tree, layout, renderer, operation);
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let Some(clip) = viewport.intersection(&layout.bounds()) else {
            return;
        };
        let progress = self.animation.map_or(1.0, |(started, duration)| {
            let normalized = (iced::time::Instant::now()
                .saturating_duration_since(started)
                .as_secs_f32()
                / duration.as_secs_f32())
            .clamp(0.0, 1.0);
            1.0 - (1.0 - normalized).powi(3)
        });
        let bounds = layout.bounds();
        let panel = appearance::popup(theme);
        renderer.with_layer(clip, |renderer| {
            if let Some(iced::Background::Color(color)) = panel.background {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds,
                        border: panel.border,
                        ..renderer::Quad::default()
                    },
                    color,
                );
                if progress < 1.0 {
                    let shift = iced::Vector::new(0.0, self.rise * (1.0 - progress));
                    renderer.fill_quad(
                        renderer::Quad {
                            bounds: bounds + shift,
                            border: panel.border,
                            ..renderer::Quad::default()
                        },
                        theme.palette().primary.scale_alpha(0.08 * (1.0 - progress)),
                    );
                }
            }
            self.content
                .as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
        });
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, app::Message>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
        if let Event::Window(iced::window::Event::RedrawRequested(now)) = event
            && self
                .animation
                .is_some_and(|(started, duration)| *now < started + duration)
        {
            shell.request_redraw();
        }
    }

    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: iced::Vector,
    ) -> Option<iced::advanced::overlay::Element<'a, app::Message, Theme, Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}
