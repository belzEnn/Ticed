use std::borrow::Cow;

use iced::{
    Element, Fill, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Theme,
    advanced::{
        Layout, Widget, layout, renderer,
        text::{self, Paragraph, Renderer as _},
        widget::{Tree, tree},
    },
    mouse,
};

use super::super::theme::appearance;

type TextParagraph = <Renderer as text::Renderer>::Paragraph;

#[derive(Default)]
struct LineCache {
    content: String,
    width: f32,
    font: Font,
    size: u32,
    line_height: f32,
    paragraph: TextParagraph,
    elided: Option<TextParagraph>,
}

struct SingleLine<'a> {
    content: Cow<'a, str>,
    font: Font,
    size: u32,
    line_height: f32,
    muted: bool,
}

pub(super) fn line<'a, Message: 'a>(
    value: impl Into<Cow<'a, str>>,
    font: Font,
    size: u32,
    line_height: f32,
    muted: bool,
) -> Element<'a, Message> {
    Element::new(SingleLine {
        content: value.into(),
        font,
        size,
        line_height,
        muted,
    })
}

impl SingleLine<'_> {
    fn shape(&self, value: &str) -> TextParagraph {
        TextParagraph::with_text(text::Text {
            content: value,
            bounds: Size::new(f32::INFINITY, self.line_height),
            font: self.font,
            size: Pixels(self.size as f32),
            line_height: text::LineHeight::Absolute(Pixels(self.line_height)),
            align_x: text::Alignment::Left,
            align_y: iced::alignment::Vertical::Top,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
        })
    }

    fn shorten(&self, full: &TextParagraph, width: f32) -> TextParagraph {
        let ellipsis = self.shape("…");
        let available = width - ellipsis.min_width();
        if available <= 0.0 {
            return ellipsis;
        }
        // Hit testing returns shaped grapheme boundaries. Try both visual
        // directions so a logical prefix works for RTL and mixed titles too.
        let mut best = None;
        let mut best_offset = 0;
        for step in 0..8 {
            let at = (available - self.size as f32 * step as f32 / 3.0).max(0.0);
            for x in [at, full.min_width() - at] {
                let Some(text::Hit::CharOffset(offset)) =
                    full.hit_test(Point::new(x, self.line_height / 2.0))
                else {
                    continue;
                };
                if offset <= best_offset || offset >= self.content.len() {
                    continue;
                }
                let Some(prefix) = self.content.get(..offset) else {
                    continue;
                };
                let trial = self.shape(&format!("{}…", prefix.trim_end()));
                if trial.min_width() <= width {
                    best = Some(trial);
                    best_offset = offset;
                }
            }
            if best.is_some() {
                break;
            }
        }
        best.unwrap_or(ellipsis)
    }
}

impl<Message> Widget<Message, Theme, Renderer> for SingleLine<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<LineCache>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(LineCache::default())
    }
    fn size(&self) -> Size<Length> {
        Size::new(Fill, Length::Fixed(self.line_height))
    }

    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let max_width = limits.max().width;
        let max_width = if max_width.is_finite() {
            max_width
        } else {
            8192.0
        };
        let cache = tree.state.downcast_mut::<LineCache>();
        let reshaped = cache.content != self.content
            || cache.font != self.font
            || cache.size != self.size
            || cache.line_height != self.line_height;
        if reshaped {
            cache.content.clear();
            cache.content.push_str(&self.content);
            cache.font = self.font;
            cache.size = self.size;
            cache.line_height = self.line_height;
            cache.paragraph = self.shape(&self.content);
        }
        // During a drag, a few pixels of extra whitespace can be reused
        // without re-shaping every clipped title in the sidebar.
        let width = (max_width / 8.0).floor() * 8.0;
        if reshaped || width != cache.width {
            cache.width = width;
            cache.elided = (cache.paragraph.min_width() > max_width)
                .then(|| self.shorten(&cache.paragraph, width));
        } else if cache.elided.is_none() && cache.paragraph.min_width() > max_width {
            cache.elided = Some(self.shorten(&cache.paragraph, width));
        }
        layout::Node::new(Size::new(max_width, self.line_height))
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
        let Some(clip) = layout.bounds().intersection(viewport) else {
            return;
        };
        let color = if self.muted {
            appearance::muted_text(theme)
                .color
                .unwrap_or(style.text_color)
        } else {
            style.text_color
        };
        let cache = tree.state.downcast_ref::<LineCache>();
        let paragraph = cache.elided.as_ref().unwrap_or(&cache.paragraph);
        renderer.fill_paragraph(paragraph, layout.position(), color, clip);
    }
}
