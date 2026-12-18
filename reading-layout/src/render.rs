use std::borrow::Cow;

use cosmic::Apply;
use cosmic::Element;
use cosmic::cosmic_theme;
use cosmic::iced::Background;
use cosmic::iced::Border;
use cosmic::iced::Color;
use cosmic::iced::Font;
use cosmic::iced::Length;
use cosmic::iced::Padding;
use cosmic::iced::Pixels;
use cosmic::iced::Size;
use cosmic::iced::advanced::graphics::text::Paragraph;
use cosmic::iced::advanced::text::Paragraph as _;
use cosmic::iced::alignment::Horizontal;
use cosmic::iced::alignment::Vertical;
use cosmic::iced::font;
use cosmic::iced::widget::rich_text;
use cosmic::iced::widget::span;
use cosmic::iced::widget::text::Alignment as TextAlignment;
use cosmic::iced::widget::text::LineHeight;
use cosmic::iced::widget::text::Shaping;
use cosmic::iced::widget::text::Span;
use cosmic::iced::widget::text::Wrapping;
use cosmic::theme;
use cosmic::theme::Container;
use cosmic::widget;

use crate::BlockStyle;
use crate::ContentBlock;
use crate::InlineStyle;
use crate::ListItem;
use crate::TableCell;
use crate::TextAlign;
use crate::TextSpan;
use crate::pagination::BlockCut;
use crate::pagination::char_offset_to_byte;
use crate::pagination::slice_spans;
use crate::pagination::{
    self,
};

const ICON_SIZE: u16 = 16;

/// How a block should be visually highlighted.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BlockHighlight {
    /// No highlight.
    None,
    /// Subtle tint — a search match that is not the current one.
    SearchMatch,
    /// Strong accent — the current search match or a nav-target flash.
    Current,
}

/// User interactions emitted by a rendered block.
#[derive(Clone, Debug)]
pub enum RenderMessage {
    FollowLink(String),
    CopyCodeBlock(String),
    OpenImageViewer(BookImage),
}

#[derive(Clone, Debug)]
pub enum BookImage {
    Raster {
        handle: widget::image::Handle,
        natural_width: u32,
        natural_height: u32,
    },
    Svg(widget::svg::Handle),
}

#[derive(Clone, Copy)]
pub struct RenderContext<'a> {
    pub justify_paragraphs: bool,
    pub font_size: f32,
    pub copy_code_label: fn() -> String,
    pub open_image_label: fn() -> String,
    pub open_link_label: fn() -> String,
    pub family: font::Family,
    pub max_image_height: f32,
    /// Stable image handles keyed by data pointer, to avoid re-creating handles
    /// each frame (which would produce a new ID and prevent async texture reuse).
    pub image_handles: &'a std::collections::HashMap<usize, widget::image::Handle>,
    pub inline_image_handles: &'a std::collections::HashMap<usize, BookImage>,
}

impl RenderContext<'_> {
    pub(crate) fn paragraph_style<'a>(&self, style: &'a BlockStyle) -> Cow<'a, BlockStyle> {
        if self.justify_paragraphs && matches!(style.text_align, None | Some(TextAlign::Left)) {
            Cow::Owned(BlockStyle {
                text_align: Some(TextAlign::Justify),
                ..style.clone()
            })
        } else {
            Cow::Borrowed(style)
        }
    }
}

/// Line height of paragraph text. Rendering and pagination both use it, so
/// pagination measures paragraphs exactly as they are drawn.
const PARAGRAPH_LINE_HEIGHT: LineHeight = LineHeight::Relative(1.4);

/// Font size of a paragraph with `style` at the reader's `font_size`.
pub fn paragraph_font_size(style: &BlockStyle, font_size: f32) -> f32 {
    style
        .font_size_em
        .map(|em| em * font_size)
        .unwrap_or(font_size)
}

/// Font size of a styled heading of `level` with `style` at the reader's
/// `font_size`.
pub fn heading_font_size(level: u8, style: &BlockStyle, font_size: f32) -> f32 {
    let base_size = match level {
        1 => font_size * 2.0,
        2 => font_size * 1.75,
        3 => font_size * 1.5,
        4 => font_size * 1.25,
        _ => font_size * 1.125,
    };
    style
        .font_size_em
        .map(|em| em * base_size)
        .unwrap_or(base_size)
}

/// The spans a paragraph is drawn with: its styled spans, or its plain `text`
/// as a single span in the reader's font.
pub fn paragraph_spans<'a>(
    text: &'a str,
    spans: &'a [TextSpan],
    family: font::Family,
    size: f32,
) -> Vec<Span<'a, RenderMessage>> {
    if spans.is_empty() {
        vec![span(text).font(Font {
            family,
            ..Font::default()
        })]
    } else {
        spans.iter().map(|s| styled_span(s, family, size)).collect()
    }
}

/// Owned variant of [`paragraph_spans`], for paragraphs split across pages.
pub fn owned_paragraph_spans(
    text: String,
    spans: Vec<TextSpan>,
    family: font::Family,
    size: f32,
) -> Vec<Span<'static, RenderMessage>> {
    if spans.is_empty() {
        vec![span(text).font(Font {
            family,
            ..Font::default()
        })]
    } else {
        spans
            .into_iter()
            .map(|s| owned_styled_span(s, family, size))
            .collect()
    }
}

/// Draw paragraph `spans`.
fn paragraph_text<'a>(
    spans: Vec<Span<'a, RenderMessage>>,
    style: &BlockStyle,
    family: font::Family,
    size: f32,
) -> Element<'a, RenderMessage> {
    apply_text_align(
        rich_text(spans)
            .on_link_click(|m| m)
            .size(size)
            .line_height(PARAGRAPH_LINE_HEIGHT)
            .font(Font {
                family,
                ..Font::default()
            })
            .width(Length::Fill)
            .align_x(text_alignment(style))
            .into(),
        style,
    )
}

/// Lay out paragraph `spans` `width` pixels wide exactly as [`paragraph_text`]
/// draws them, excluding the block margins (see [`block_margins`]).
pub fn layout_paragraph(
    spans: &[Span<'_, RenderMessage>],
    style: &BlockStyle,
    family: font::Family,
    size: f32,
    width: f32,
) -> Paragraph {
    Paragraph::with_spans(cosmic::iced::advanced::Text {
        content: spans,
        bounds: Size::new(width, f32::INFINITY),
        size: Pixels(size),
        line_height: PARAGRAPH_LINE_HEIGHT,
        font: Font {
            family,
            ..Font::default()
        },
        align_x: text_alignment(style),
        align_y: Vertical::Top,
        shaping: Shaping::Advanced,
        wrapping: Wrapping::default(),
        ellipsize: Default::default(),
    })
}

/// Convert source spans into logical inline objects for the shared layout.
pub(crate) fn inline_items(spans: &[TextSpan]) -> Vec<crate::inline::InlineItem> {
    spans
        .iter()
        .map(|span| match &span.image {
            Some(image)
                if image.data.as_ref().is_some_and(|data| !data.is_empty())
                    && image.natural_width > 0
                    && image.natural_height > 0 =>
            {
                crate::inline::InlineItem::Image {
                    id: image.id,
                    width: image.natural_width as f32,
                    height: image.natural_height as f32,
                    alt: image.alt.clone(),
                }
            }
            Some(image) => crate::inline::InlineItem::Fallback {
                id: image.id,
                alt: image.alt.clone(),
            },
            None => crate::inline::InlineItem::StyledText(span.clone()),
        })
        .collect()
}

pub(crate) fn inline_prefixed_items(spans: &[TextSpan]) -> Vec<crate::inline::InlineItem> {
    let mut items = inline_items(spans);
    if let Some(first) = items.first_mut() {
        *first = crate::inline::InlineItem::Prefix(spans[0].text.clone());
    }
    items
}

/// Draw the full source through a line-aligned scalar range so page fragments
/// retain the shaping and bidirectional context of the original paragraph.
pub(crate) fn render_inline_paragraph<'a>(
    ctx: &RenderContext<'_>,
    spans: &[TextSpan],
    style: &BlockStyle,
    range: Option<(usize, usize)>,
    highlight: BlockHighlight,
    prefixed: bool,
) -> Element<'a, RenderMessage> {
    let mut images = std::collections::HashMap::new();
    let mut fallback_links = std::collections::HashMap::new();
    for span in spans {
        let Some(image) = &span.image else { continue };
        let Some(data) = image.data.as_ref().filter(|data| !data.is_empty()) else {
            if let Some(link) = &span.link {
                fallback_links.insert(image.id, link.clone());
            }
            continue;
        };
        if image.natural_width == 0 || image.natural_height == 0 {
            if let Some(link) = &span.link {
                fallback_links.insert(image.id, link.clone());
            }
            continue;
        }
        let source = ctx
            .inline_image_handles
            .get(&(data.as_ptr() as usize))
            .cloned()
            .unwrap_or_else(|| {
                if image.media_type.as_deref() == Some("image/svg+xml") {
                    BookImage::Svg(widget::svg::Handle::from_memory(data.to_vec()))
                } else {
                    BookImage::Raster {
                        handle: widget::image::Handle::from_bytes(data.to_vec()),
                        natural_width: image.natural_width,
                        natural_height: image.natural_height,
                    }
                }
            });
        images.insert(image.id, (source, span.link.clone()));
    }
    let widget = crate::inline::InlineWidget {
        items: if prefixed {
            inline_prefixed_items(spans)
        } else {
            inline_items(spans)
        },
        images,
        fallback_links,
        open_image_label: (ctx.open_image_label)(),
        open_link_label: (ctx.open_link_label)(),
        font_size: paragraph_font_size(style, ctx.font_size),
        family: ctx.family,
        max_image_height: (ctx.max_image_height - block_margins(style).0 - block_margins(style).1)
            .max(0.0),
        source_range: range,
        alignment: style.text_align.clone(),
    };
    apply_highlight(apply_text_align(Element::new(widget), style), highlight)
}

/// Render a partial paragraph (split at page boundary) using owned text and span data.
/// The returned element is self-contained — it does not borrow from any local variables.
pub fn render_partial_paragraph<'a>(
    text: String,
    spans: Vec<TextSpan>,
    style: &BlockStyle,
    highlight: BlockHighlight,
    font_size: f32,
    family: font::Family,
) -> Element<'a, RenderMessage> {
    let size = paragraph_font_size(style, font_size);
    apply_highlight(
        paragraph_text(
            owned_paragraph_spans(text, spans, family, size),
            style,
            family,
            size,
        ),
        highlight,
    )
}

/// Line height of code block text, relative to the reader's font size like
/// [`PARAGRAPH_LINE_HEIGHT`], so code lines keep the rhythm of the prose
/// around them. Rendering and pagination both use it.
const PREFORMATTED_LINE_HEIGHT: LineHeight = LineHeight::Relative(1.4);

/// Padding between a code block's background and its text.
pub fn preformatted_padding() -> Padding {
    let cosmic_theme::Spacing {
        space_xxs, space_s, ..
    } = theme::active().cosmic().spacing;
    Padding::from([space_xxs, space_s])
}

/// Draw code block `spans` in the monospace font at the reader's font `size`,
/// wrapping lines too long for the page.
fn preformatted_text<'a>(
    spans: Vec<Span<'a, RenderMessage>>,
    size: f32,
) -> Element<'a, RenderMessage> {
    rich_text(spans)
        .on_link_click(|m| m)
        .size(size)
        .line_height(PREFORMATTED_LINE_HEIGHT)
        .font(cosmic::font::mono())
        .wrapping(Wrapping::WordOrGlyph)
        .width(Length::Fill)
        .into()
}

/// Lay out code block `spans` `width` pixels wide exactly as
/// [`preformatted_text`] draws them, excluding the padding (see
/// [`preformatted_padding`]).
pub fn layout_preformatted(spans: &[Span<'_, RenderMessage>], size: f32, width: f32) -> Paragraph {
    Paragraph::with_spans(cosmic::iced::advanced::Text {
        content: spans,
        bounds: Size::new(width, f32::INFINITY),
        size: Pixels(size),
        line_height: PREFORMATTED_LINE_HEIGHT,
        font: cosmic::font::mono(),
        align_x: Horizontal::Left.into(),
        align_y: Vertical::Top,
        shaping: Shaping::Advanced,
        wrapping: Wrapping::WordOrGlyph,
        ellipsize: Default::default(),
    })
}

/// A code block showing `spans`; `text_to_copy`, when `Some`, adds a copy
/// button that copies it.
fn code_block<'a>(
    spans: Vec<Span<'a, RenderMessage>>,
    size: f32,
    text_to_copy: Option<String>,
    copy_code_label: String,
) -> Element<'a, RenderMessage> {
    let code_block = widget::container(preformatted_text(spans, size))
        .padding(preformatted_padding())
        .class(Container::Secondary)
        .width(Length::Fill);
    if let Some(text) = text_to_copy {
        let copy_button = widget::row::with_children(vec![
            widget::space::horizontal().width(Length::Fill).into(),
            widget::button::icon(widget::icon::from_name("edit-copy-symbolic").size(ICON_SIZE))
                .on_press(RenderMessage::CopyCodeBlock(text))
                .tooltip(copy_code_label)
                .into(),
        ]);
        cosmic::iced::widget::stack(vec![code_block.into(), copy_button.into()]).into()
    } else {
        code_block.into()
    }
}

/// Render a partial preformatted block (split at a page boundary) using owned data.
/// `text` and `spans` must already be sliced to the visible char range by the caller.
/// `full_text_to_copy`, when `Some`, adds a copy button that copies the entire block content.
pub fn render_partial_preformatted(
    text: String,
    spans: Vec<TextSpan>,
    font_size: f32,
    full_text_to_copy: Option<String>,
    copy_code_label: String,
) -> Element<'static, RenderMessage> {
    code_block(
        owned_paragraph_spans(text, spans, cosmic::font::mono().family, font_size),
        font_size,
        full_text_to_copy,
        copy_code_label,
    )
}

pub fn apply_highlight<'a>(
    inner: Element<'a, RenderMessage>,
    highlight: BlockHighlight,
) -> Element<'a, RenderMessage> {
    match highlight {
        BlockHighlight::None => inner,
        BlockHighlight::Current => widget::container(inner)
            .style(|theme: &cosmic::Theme| widget::container::Style {
                background: Some(highlight_background(theme).into()),
                text_color: Some(highlight_text_color(theme)),
                border: Border {
                    radius: theme.cosmic().corner_radii.radius_xl.into(),
                    width: 0.0,
                    color: Color::TRANSPARENT,
                },
                ..Default::default()
            })
            .width(Length::Fill)
            .into(),
        BlockHighlight::SearchMatch => widget::container(inner)
            .style(|theme: &cosmic::Theme| widget::container::Style {
                background: Some(search_match_background(theme).into()),
                border: Border {
                    radius: theme.cosmic().corner_radii.radius_s.into(),
                    width: 0.0,
                    color: Color::TRANSPARENT,
                },
                ..Default::default()
            })
            .width(Length::Fill)
            .into(),
    }
}

impl<'a> RenderContext<'a> {
    pub fn render_block(
        &self,
        block: &'a ContentBlock,
        highlight: BlockHighlight,
    ) -> Element<'a, RenderMessage> {
        apply_highlight(self.render_block_inner(block), highlight)
    }

    fn render_block_inner(&self, block: &'a ContentBlock) -> Element<'a, RenderMessage> {
        let font_size = self.font_size;
        let family = self.family;
        let max_image_height = self.max_image_height;

        let font = Font {
            family,
            ..Font::default()
        };

        match block {
            ContentBlock::LinkedImage { href, image } => {
                let element: Element<'_, RenderMessage> = match image.as_ref() {
                    ContentBlock::Image { data, .. } if !data.is_empty() => {
                        let handle = self
                            .image_handles
                            .get(&(data.as_ptr() as usize))
                            .cloned()
                            .unwrap_or_else(|| widget::image::Handle::from_bytes(data.clone()));
                        widget::container(
                            widget::image(handle)
                                .width(Length::Shrink)
                                .content_fit(cosmic::iced::ContentFit::ScaleDown),
                        )
                        .width(Length::Fill)
                        .max_height(max_image_height)
                        .align_x(Horizontal::Center)
                        .into()
                    }
                    ContentBlock::Svg { content, .. } if !content.is_empty() => {
                        let handle = widget::svg::Handle::from_memory(content.as_bytes().to_vec());
                        widget::container(
                            widget::svg(handle)
                                .width(Length::Shrink)
                                .content_fit(cosmic::iced::ContentFit::ScaleDown),
                        )
                        .width(Length::Fill)
                        .max_height(max_image_height)
                        .align_x(Horizontal::Center)
                        .into()
                    }
                    _ => self.render_block_inner(image),
                };
                widget::mouse_area(element)
                    .on_press(RenderMessage::FollowLink(href.clone()))
                    .into()
            }
            ContentBlock::Heading {
                level,
                spans,
                text,
                style,
            } => {
                let left_aligned;
                let style = if style.text_align == Some(TextAlign::Justify) {
                    left_aligned = BlockStyle {
                        text_align: Some(TextAlign::Left),
                        ..style.clone()
                    };
                    &left_aligned
                } else {
                    style
                };
                let align = text_alignment(style);
                if spans.is_empty() {
                    return apply_text_align(
                        match level {
                            1 => widget::text::title1(text)
                                .font(font)
                                .width(Length::Fill)
                                .align_x(align)
                                .into(),
                            2 => widget::text::title2(text)
                                .font(font)
                                .width(Length::Fill)
                                .align_x(align)
                                .into(),
                            3 => widget::text::title3(text)
                                .font(font)
                                .width(Length::Fill)
                                .align_x(align)
                                .into(),
                            4 => widget::text::title4(text)
                                .font(font)
                                .width(Length::Fill)
                                .align_x(align)
                                .into(),
                            _ => widget::text::heading(text)
                                .font(font)
                                .width(Length::Fill)
                                .align_x(align)
                                .into(),
                        },
                        style,
                    );
                }
                let size = heading_font_size(*level, style, font_size);
                if spans.iter().any(|span| span.image.is_some()) {
                    let inline_style = BlockStyle {
                        font_size_em: Some(size / font_size),
                        ..style.clone()
                    };
                    return render_inline_paragraph(
                        self,
                        spans,
                        &inline_style,
                        None,
                        BlockHighlight::None,
                        false,
                    );
                }
                paragraph_text(
                    paragraph_spans(text, spans, family, size),
                    style,
                    family,
                    size,
                )
            }
            ContentBlock::Paragraph { spans, text, style } => {
                let style = self.paragraph_style(style);
                if spans.iter().any(|span| span.image.is_some()) {
                    return render_inline_paragraph(
                        self,
                        spans,
                        &style,
                        None,
                        BlockHighlight::None,
                        false,
                    );
                }
                let size = paragraph_font_size(&style, font_size);
                paragraph_text(
                    paragraph_spans(text, spans, family, size),
                    &style,
                    family,
                    size,
                )
            }
            ContentBlock::Preformatted { text, spans, .. } => code_block(
                paragraph_spans(text, spans, cosmic::font::mono().family, font_size),
                font_size,
                Some(text.clone()),
                (self.copy_code_label)(),
            ),
            ContentBlock::BlockQuote { .. }
            | ContentBlock::Footnote { .. }
            | ContentBlock::Figure { .. } => {
                self.render_partial_container(block, BlockCut::default(), None)
            }
            ContentBlock::UnorderedList { .. } | ContentBlock::OrderedList { .. } => {
                let (items, ordered_start) = pagination::list_parts(block).unwrap_or_default();
                render_partial_list(items, ordered_start, BlockCut::default(), None, self)
            }
            ContentBlock::Image { data, .. } if !data.is_empty() => {
                let key = data.as_ptr() as usize;
                let handle = self
                    .image_handles
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| widget::image::Handle::from_bytes(data.clone()));
                let container = widget::image(handle.clone())
                    .width(Length::Shrink)
                    .content_fit(cosmic::iced::ContentFit::ScaleDown)
                    .apply(widget::container)
                    .width(Length::Fill)
                    .max_height(max_image_height)
                    .align_x(Horizontal::Center);
                let (natural_width, natural_height) =
                    image::ImageReader::new(std::io::Cursor::new(data.as_slice()))
                        .with_guessed_format()
                        .ok()
                        .and_then(|r| r.into_dimensions().ok())
                        .unwrap_or((0u32, 0u32));
                widget::mouse_area(container)
                    .on_press(RenderMessage::OpenImageViewer(BookImage::Raster {
                        handle,
                        natural_width,
                        natural_height,
                    }))
                    .into()
            }
            ContentBlock::Image { alt, .. } => {
                if !alt.is_empty() {
                    widget::text::body(format!("[{alt}]"))
                        .font(font)
                        .width(Length::Fill)
                        .into()
                } else {
                    widget::Space::new().width(Length::Fill).height(0).into()
                }
            }
            ContentBlock::Svg { content, .. } => {
                // SVG image references are resolved at load time; render directly.
                let handle = widget::svg::Handle::from_memory(content.as_bytes().to_vec());
                let container = widget::svg(handle.clone())
                    .width(Length::Shrink)
                    .content_fit(cosmic::iced::ContentFit::ScaleDown)
                    .apply(widget::container)
                    .width(Length::Fill)
                    .max_height(max_image_height)
                    .align_x(Horizontal::Center);
                widget::mouse_area(container)
                    .on_press(RenderMessage::OpenImageViewer(BookImage::Svg(handle)))
                    .into()
            }
            ContentBlock::Table { rows } => {
                render_table_rows(rows, BlockCut::default(), None, self)
            }
            ContentBlock::HorizontalRule => widget::divider::horizontal::default().into(),
            ContentBlock::Anchor { .. } => widget::Space::new()
                .width(Length::Fixed(0.0))
                .height(Length::Fixed(0.0))
                .into(),
        }
    }

    /// The context container `container` draws its child blocks with: images
    /// no taller than fit inside the container's padding, and in a footnote,
    /// footnote text size.
    pub fn child_context(&self, container: &ContentBlock) -> Self {
        let max_image_height = (self.max_image_height - container_padding(container).y()).max(0.0);
        let font_size = match container {
            ContentBlock::Footnote { .. } => footnote_font_size(self.font_size),
            _ => self.font_size,
        };
        RenderContext {
            font_size,
            max_image_height,
            ..*self
        }
    }

    /// Draw container `block` (see [`container_children`]) from `from` up to
    /// `to` (`None`: to its end). Every part keeps the container's padding and
    /// background; a figure draws its caption on its last part only.
    pub fn render_partial_container(
        &self,
        block: &'a ContentBlock,
        from: BlockCut,
        to: Option<BlockCut>,
    ) -> Element<'a, RenderMessage> {
        let children = container_children(block).unwrap_or_default();
        let end = to
            .map_or(children.len(), |to| {
                to.child + usize::from(to.char_offset > 0)
            })
            .min(children.len());
        let mut col = widget::column::with_capacity(end.saturating_sub(from.child) + 1)
            .spacing(container_child_spacing())
            .width(Length::Fill);
        for (index, child) in children.iter().enumerate().take(end).skip(from.child) {
            let child_from = if index == from.child {
                pagination::container_child_cut(child, from.char_offset)
            } else {
                BlockCut::default()
            };
            let child_to = to
                .filter(|to| to.child == index)
                .map(|to| pagination::container_child_cut(child, to.char_offset));
            col = col.push(self.render_container_child(block, index, child_from, child_to));
        }
        if to.is_none()
            && let Some(caption) = self.figure_caption(block)
        {
            col = col.push(caption);
        }
        match block {
            ContentBlock::BlockQuote { .. } => widget::container(col)
                .padding(container_padding(block))
                .width(Length::Fill)
                .into(),
            ContentBlock::Footnote { .. } => widget::container(col)
                .padding(container_padding(block))
                .class(Container::Secondary)
                .width(Length::Fill)
                .into(),
            _ => col.into(),
        }
    }

    /// Draw child `index` of container `container` from `from` up to `to`
    /// (`None`: to its end). A footnote draws its paragraphs after their
    /// prefix (see [`footnote_paragraph_spans`]), and its other children in
    /// the container's [`child_context`](Self::child_context).
    pub fn render_container_child(
        &self,
        container: &'a ContentBlock,
        index: usize,
        from: BlockCut,
        to: Option<BlockCut>,
    ) -> Element<'a, RenderMessage> {
        let child = &container_children(container).unwrap_or_default()[index];
        match (container, child) {
            (ContentBlock::Footnote { id, .. }, ContentBlock::Paragraph { text, spans, .. }) => {
                if spans.iter().any(|span| span.image.is_some()) {
                    let (full, prefix_len) = inline_footnote_spans(id, index, spans);
                    let start = if from.char_offset == 0 {
                        0
                    } else {
                        prefix_len + from.char_offset
                    };
                    let end = to.map_or(usize::MAX, |to| prefix_len.saturating_add(to.char_offset));
                    let child_ctx = self.child_context(container);
                    return render_inline_paragraph(
                        &child_ctx,
                        &full,
                        &self.paragraph_style(&BlockStyle::default()),
                        Some((start, end)),
                        BlockHighlight::None,
                        true,
                    );
                }
                paragraph_text(
                    footnote_paragraph_spans(
                        id,
                        index,
                        text,
                        spans,
                        from.char_offset,
                        to.map_or(usize::MAX, |to| to.char_offset),
                        self.family,
                        self.font_size,
                    ),
                    &self.paragraph_style(&BlockStyle::default()),
                    self.family,
                    footnote_font_size(self.font_size),
                )
            }
            _ => pagination::render_block_part(
                &self.child_context(container),
                child,
                from,
                to,
                BlockHighlight::None,
            ),
        }
    }

    /// The caption figure `block` draws below its blocks; `None` when it has
    /// none or is not a figure.
    pub fn figure_caption(&self, block: &'a ContentBlock) -> Option<Element<'a, RenderMessage>> {
        let ContentBlock::Figure {
            caption,
            caption_text,
            ..
        } = block
        else {
            return None;
        };
        let family = self.family;
        let caption_size = (self.font_size * 0.85).max(10.0);
        if !caption.is_empty() {
            if caption.iter().any(|span| span.image.is_some()) {
                let style = BlockStyle {
                    font_size_em: Some(caption_size / self.font_size),
                    text_align: Some(TextAlign::Center),
                    ..BlockStyle::default()
                };
                return Some(render_inline_paragraph(
                    self,
                    caption,
                    &style,
                    None,
                    BlockHighlight::None,
                    false,
                ));
            }
            let iced_spans: Vec<_> = caption
                .iter()
                .map(|s| styled_span(s, family, caption_size))
                .collect();
            Some(
                widget::container(
                    rich_text(iced_spans)
                        .on_link_click(|m| m)
                        .size(caption_size),
                )
                .width(Length::Fill)
                .align_x(Horizontal::Center)
                .into(),
            )
        } else if !caption_text.is_empty() {
            Some(
                widget::text::caption(caption_text.as_str())
                    .size(caption_size)
                    .font(Font {
                        family,
                        style: font::Style::Italic,
                        ..Font::default()
                    })
                    .width(Length::Fill)
                    .align_x(Horizontal::Center)
                    .into(),
            )
        } else {
            None
        }
    }
}

/// Padding between the edge of container `block` and its children.
pub fn container_padding(block: &ContentBlock) -> Padding {
    match block {
        ContentBlock::BlockQuote { .. } | ContentBlock::Footnote { .. } => {
            let cosmic_theme::Spacing {
                space_xxs, space_s, ..
            } = theme::active().cosmic().spacing;
            Padding::from([space_xxs, space_s])
        }
        _ => Padding::ZERO,
    }
}

/// Space between the children of a container.
pub fn container_child_spacing() -> f32 {
    theme::active().cosmic().spacing.space_xxs as f32
}

/// The divider a table draws above a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableDivider {
    Light,
    /// Above the first body row after a header row.
    Heavy,
}

/// A row a part of a table draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableRowPart {
    /// Index of the row in the table.
    pub index: usize,
    /// The divider drawn above the row.
    pub divider: TableDivider,
}

/// Whether table row `row` is drawn as a header row: one with a header cell.
fn is_table_header_row(row: &[TableCell]) -> bool {
    row.iter().any(|cell| cell.is_header)
}

/// Number of header rows at the start of table `rows`, the rows a part
/// continuing the table repeats (see [`BlockCut`]): the leading rows with a
/// header cell whose other cells are empty, such as a corner cell. A body row
/// starting with a header cell (a row label) is not one of them, although it
/// is drawn as a header row.
pub fn table_header_rows(rows: &[Vec<TableCell>]) -> usize {
    rows.iter()
        .take_while(|row| {
            is_table_header_row(row)
                && row
                    .iter()
                    .all(|cell| cell.is_header || cell.text.trim().is_empty())
        })
        .count()
}

/// The rows the part of table `rows` from `from` up to `to` (`None`: to its
/// end) draws, in order: the table's header rows when the part repeats them
/// (see [`BlockCut`]), then rows `from.child` up to `to.child`. Each row has a
/// light divider above it, except the first body row after a header row,
/// which has a heavy one.
pub fn table_part_rows(
    rows: &[Vec<TableCell>],
    from: BlockCut,
    to: Option<BlockCut>,
) -> Vec<TableRowPart> {
    let end = to.map_or(rows.len(), |to| to.child).min(rows.len());
    let start = from.child.min(end);
    let repeated = if start > 0 && from.char_offset > 0 {
        table_header_rows(rows).min(start)
    } else {
        0
    };
    let mut seen_header = false;
    let mut heavy_drawn = false;
    (0..repeated)
        .chain(start..end)
        .map(|index| {
            let is_header = is_table_header_row(&rows[index]);
            let divider = if seen_header && !is_header && !heavy_drawn {
                heavy_drawn = true;
                TableDivider::Heavy
            } else {
                TableDivider::Light
            };
            seen_header |= is_header;
            TableRowPart { index, divider }
        })
        .collect()
}

/// Draw the part of table `rows` from `from` up to `to` (`None`: to its end):
/// the rows [`table_part_rows`] lists, one below the other.
pub fn render_table_rows<'a>(
    rows: &'a [Vec<TableCell>],
    from: BlockCut,
    to: Option<BlockCut>,
    ctx: &RenderContext<'_>,
) -> Element<'a, RenderMessage> {
    let parts = table_part_rows(rows, from, to);
    let mut col = widget::column::with_capacity(parts.len())
        .spacing(0)
        .width(Length::Fill);
    for part in parts {
        col = col.push(render_table_row(&rows[part.index], part.divider, ctx));
    }
    widget::container(col).width(Length::Fill).into()
}

/// Draw table row `row` below `divider`, its header cells in bold.
pub fn render_table_row<'a>(
    row: &'a [TableCell],
    divider: TableDivider,
    ctx: &RenderContext<'_>,
) -> Element<'a, RenderMessage> {
    let font_size = ctx.font_size;
    let family = ctx.family;
    let cosmic_theme::Spacing {
        space_xxs, space_s, ..
    } = theme::active().cosmic().spacing;

    let mut row_widget = widget::Row::new().width(Length::Fill);

    for cell in row {
        if cell.spans.iter().any(|span| span.image.is_some()) {
            let mut spans = cell.spans.clone();
            if cell.is_header {
                for span in &mut spans {
                    span.style.bold = true;
                }
            }
            let cell_ctx = RenderContext {
                max_image_height: (ctx.max_image_height - 2.0 * f32::from(space_xxs)).max(0.0),
                ..*ctx
            };
            let content = render_inline_paragraph(
                &cell_ctx,
                &spans,
                &BlockStyle::default(),
                None,
                BlockHighlight::None,
                false,
            );
            row_widget = row_widget.push(
                widget::container(content)
                    .padding([space_xxs, space_s])
                    .width(Length::FillPortion(1)),
            );
            continue;
        }
        let cell_spans: Vec<cosmic::iced::widget::text::Span<'_, RenderMessage>> =
            if !cell.spans.is_empty() {
                cell.spans
                    .iter()
                    .map(|s| {
                        let mut sp = styled_span(s, family, font_size);
                        // Force bold for header cells whose spans aren't already bold.
                        if cell.is_header && !s.style.bold {
                            let font = sp.font.unwrap_or_default();
                            sp = sp.font(Font {
                                weight: font::Weight::Bold,
                                ..font
                            });
                        }
                        sp
                    })
                    .collect()
            } else if !cell.text.is_empty() {
                let mut s = span(cell.text.as_str());
                if cell.is_header {
                    s = s.font(Font {
                        family,
                        weight: font::Weight::Bold,
                        ..Font::default()
                    });
                } else {
                    s = s.font(Font {
                        family,
                        ..Font::default()
                    });
                }
                vec![s]
            } else {
                vec![]
            };

        let cell_content: Element<'_, RenderMessage> = if !cell_spans.is_empty() {
            rich_text(cell_spans)
                .on_link_click(|m| m)
                .size(font_size)
                .width(Length::Fill)
                .into()
        } else {
            widget::Space::new().width(Length::Fill).height(0).into()
        };

        row_widget = row_widget.push(
            widget::container(cell_content)
                .padding([space_xxs, space_s])
                .width(Length::FillPortion(1)),
        );
    }

    let divider: Element<'_, RenderMessage> = match divider {
        TableDivider::Light => widget::divider::horizontal::light().into(),
        TableDivider::Heavy => widget::divider::horizontal::heavy().into(),
    };
    widget::column::with_capacity(2)
        .push(divider)
        .push(row_widget)
        .width(Length::Fill)
        .into()
}

/// Alignment shared by paragraph layout and drawing.
fn text_alignment(style: &BlockStyle) -> TextAlignment {
    match style.text_align {
        Some(TextAlign::Center) => TextAlignment::Center,
        Some(TextAlign::Right) => TextAlignment::Right,
        Some(TextAlign::Justify) => TextAlignment::Justified,
        _ => TextAlignment::Left,
    }
}

/// Top and bottom margin in pixels from `style` (em converted at a 16px base).
pub fn block_margins(style: &BlockStyle) -> (f32, f32) {
    (
        style.margin_top_em.unwrap_or(0.0) * 16.0,
        style.margin_bottom_em.unwrap_or(0.0) * 16.0,
    )
}

/// Wrap `el` in a container that applies margin-top / margin-bottom from `style`.
/// If no margins are set the element is returned as-is.
fn apply_text_align<'a>(
    el: Element<'a, RenderMessage>,
    style: &BlockStyle,
) -> Element<'a, RenderMessage> {
    use cosmic::iced::widget::container;
    let has_margin = style.margin_top_em.is_some() || style.margin_bottom_em.is_some();
    if !has_margin {
        return el;
    }
    let (top, bottom) = block_margins(style);
    container(el)
        .padding(cosmic::iced::Padding {
            top,
            bottom,
            left: 0.0,
            right: 0.0,
        })
        .width(Length::Fill)
        .into()
}

fn style_span<'a>(
    mut s: cosmic::iced::widget::text::Span<'a, RenderMessage>,
    family: font::Family,
    font_size: f32,
    inline: &InlineStyle,
    color: Option<[u8; 3]>,
    font_size_em: Option<f32>,
    link: Option<String>,
) -> cosmic::iced::widget::text::Span<'a, RenderMessage> {
    let weight = if inline.bold {
        font::Weight::Bold
    } else {
        font::Weight::Normal
    };
    let font_style = if inline.italic {
        font::Style::Italic
    } else {
        font::Style::Normal
    };
    s = s.font(Font {
        family,
        weight,
        style: font_style,
        ..Font::default()
    });
    if inline.underline {
        s = s.underline(true);
    }
    if inline.strikethrough {
        s = s.strikethrough(true);
    }
    if inline.monospaced {
        s = s.font(cosmic::font::mono());
        let theme = cosmic::theme::active();
        let background = theme.cosmic().secondary(false);
        s = s.background(Background::Color(background.base.into()));
        if color.is_none() {
            s = s.color(background.on);
        }
    }
    if let Some([r, g, b]) = color {
        s = s.color(cosmic::iced::Color::from_rgb8(r, g, b));
    }
    if let Some(em) = font_size_em {
        s = s.size(em * font_size);
    }
    if let Some(href) = link {
        s = s.link(RenderMessage::FollowLink(href));
        if color.is_none() {
            s = s.color(theme::active().cosmic().accent_color());
        }
    }
    s
}

fn owned_styled_span(
    ts: TextSpan,
    family: font::Family,
    font_size: f32,
) -> cosmic::iced::widget::text::Span<'static, RenderMessage> {
    style_span(
        span(ts.text),
        family,
        font_size,
        &ts.style,
        ts.color,
        ts.font_size_em,
        ts.link,
    )
}

/// What a page shows of one list item: characters `start..end` of item
/// `index`, after `prefix` when it shows the item from its beginning.
#[derive(Debug)]
pub struct ListItemPart {
    pub index: usize,
    pub prefix: Option<String>,
    pub start: usize,
    pub end: usize,
}

/// The prefix drawn before list item `index`: a bullet, or, in a list
/// numbered from `ordered_start`, the item's number.
fn list_item_prefix(ordered_start: Option<u32>, index: usize) -> String {
    match ordered_start {
        Some(start) => format!("  {}. ", start as usize + index),
        None => "  \u{2022} ".to_string(),
    }
}

/// The parts of list `items` (numbered from `ordered_start` when ordered)
/// shown from `from` up to `to` (`None`: to the end of the list). A cut at
/// character 0 of an item falls between items.
pub fn list_item_parts(
    items: &[ListItem],
    ordered_start: Option<u32>,
    from: BlockCut,
    to: Option<BlockCut>,
) -> Vec<ListItemPart> {
    (from.child..items.len())
        .take_while(|&index| {
            to.is_none_or(|to| index < to.child || (index == to.child && to.char_offset > 0))
        })
        .map(|index| {
            let start = if index == from.child {
                from.char_offset
            } else {
                0
            };
            let end = match to {
                Some(to) if index == to.child => to.char_offset,
                _ => usize::MAX,
            };
            ListItemPart {
                index,
                prefix: (start == 0).then(|| list_item_prefix(ordered_start, index)),
                start,
                end,
            }
        })
        .collect()
}

/// The spans list item `part` of `item` is drawn with: its prefix, then the
/// item's text as a paragraph's.
pub fn list_item_part_spans<'a>(
    item: &'a ListItem,
    part: &ListItemPart,
    family: font::Family,
    size: f32,
) -> Vec<Span<'a, RenderMessage>> {
    prefixed_spans(
        part.prefix.clone(),
        &item.text,
        &item.spans,
        part.start,
        part.end,
        family,
        size,
    )
}

/// The spans characters `start..end` of a paragraph's `text` (styled by
/// `spans`) are drawn with, after `prefix`.
fn prefixed_spans<'a>(
    prefix: Option<String>,
    text: &'a str,
    spans: &'a [TextSpan],
    start: usize,
    end: usize,
    family: font::Family,
    size: f32,
) -> Vec<Span<'a, RenderMessage>> {
    let prefix = prefix.map(|prefix| {
        span(prefix).font(Font {
            family,
            ..Font::default()
        })
    });
    let text = if start == 0 && end == usize::MAX {
        paragraph_spans(text, spans, family, size)
    } else {
        let char_count = text.chars().count();
        let start = start.min(char_count);
        let end = end.min(char_count);
        owned_paragraph_spans(
            text[char_offset_to_byte(text, start)..char_offset_to_byte(text, end)].to_string(),
            slice_spans(spans, start, end),
            family,
            size,
        )
    };
    prefix.into_iter().chain(text).collect()
}

/// Font size of a footnote's text at the reader's `font_size`.
pub fn footnote_font_size(font_size: f32) -> f32 {
    (font_size * 0.8).max(10.0)
}

/// The prefix drawn before characters from `start` on of paragraph `index`
/// of footnote `id`: the footnote's label before its first paragraph, as an
/// ordered list numbers an item, and else an indent as wide as the label, so
/// the paragraphs line up with the text after it.
fn footnote_prefix(id: &str, index: usize, start: usize) -> String {
    // Strip any non-digit prefix, so "fn1" gives "1", "fn-2" gives "2".
    let digits = id.rfind(|c: char| !c.is_ascii_digit()).map_or(0, |i| i + 1);
    let label = if digits < id.len() { &id[digits..] } else { id };
    let label = format!("  {label}.\u{a0}");
    if index == 0 && start == 0 {
        label
    } else {
        "\u{a0}".repeat(label.chars().count())
    }
}

pub(crate) fn inline_footnote_spans(
    id: &str,
    index: usize,
    source: &[TextSpan],
) -> (Vec<TextSpan>, usize) {
    let prefix = footnote_prefix(id, index, 0);
    let length = prefix.chars().count();
    let mut spans = vec![TextSpan {
        origins: Vec::new(),
        text: prefix,
        image: None,
        style: Default::default(),
        link: None,
        color: None,
        font_size_em: None,
    }];
    spans.extend(source.iter().cloned());
    (spans, length)
}

/// The spans characters `start..end` of paragraph `index` (`text` styled by
/// `spans`) of footnote `id` are drawn with, after the paragraph's prefix
/// (see [`footnote_prefix`]), at the reader's `font_size`.
#[allow(clippy::too_many_arguments)]
pub fn footnote_paragraph_spans<'a>(
    id: &str,
    index: usize,
    text: &'a str,
    spans: &'a [TextSpan],
    start: usize,
    end: usize,
    family: font::Family,
    font_size: f32,
) -> Vec<Span<'a, RenderMessage>> {
    prefixed_spans(
        Some(footnote_prefix(id, index, start)),
        text,
        spans,
        start,
        end,
        family,
        footnote_font_size(font_size),
    )
}

/// The child blocks of a block quote, footnote or figure, which draw them in
/// a column; `None` for other blocks.
pub fn container_children(block: &ContentBlock) -> Option<&[ContentBlock]> {
    match block {
        ContentBlock::BlockQuote { children } => Some(children),
        ContentBlock::Footnote { blocks, .. } | ContentBlock::Figure { blocks, .. } => Some(blocks),
        _ => None,
    }
}

/// Space between the items of a list.
pub fn list_item_spacing() -> f32 {
    theme::active().cosmic().spacing.space_xxs as f32
}

/// Lay out list item `spans` `width` pixels wide exactly as
/// [`render_partial_list`] draws them.
pub fn layout_list_item(
    spans: &[Span<'_, RenderMessage>],
    family: font::Family,
    size: f32,
    width: f32,
) -> Paragraph {
    layout_paragraph(spans, &BlockStyle::default(), family, size, width)
}

pub(crate) fn inline_list_spans(
    item: &ListItem,
    ordered_start: Option<u32>,
    index: usize,
) -> (Vec<TextSpan>, usize) {
    let prefix = list_item_prefix(ordered_start, index);
    let length = prefix.chars().count();
    let mut spans = vec![TextSpan {
        origins: Vec::new(),
        text: prefix,
        image: None,
        style: Default::default(),
        link: None,
        color: None,
        font_size_em: None,
    }];
    spans.extend(item.spans.iter().cloned());
    (spans, length)
}

/// Draw list `items` (numbered from `ordered_start` when ordered) from `from`
/// up to `to` (`None`: to the end of the list), each item as a paragraph at
/// the reader's `font_size`.
pub fn render_partial_list<'a>(
    items: &'a [ListItem],
    ordered_start: Option<u32>,
    from: BlockCut,
    to: Option<BlockCut>,
    ctx: &RenderContext<'_>,
) -> Element<'a, RenderMessage> {
    let font_size = ctx.font_size;
    let family = ctx.family;
    let parts = list_item_parts(items, ordered_start, from, to);
    let mut col = widget::column::with_capacity(parts.len())
        .spacing(list_item_spacing())
        .width(Length::Fill);
    for part in &parts {
        let item = &items[part.index];
        if item.spans.iter().any(|span| span.image.is_some()) {
            let (spans, prefix_len) = inline_list_spans(item, ordered_start, part.index);
            let start = if part.start == 0 {
                0
            } else {
                prefix_len + part.start
            };
            let end = prefix_len.saturating_add(part.end);
            col = col.push(render_inline_paragraph(
                ctx,
                &spans,
                &BlockStyle::default(),
                Some((start, end)),
                BlockHighlight::None,
                true,
            ));
            continue;
        }
        col = col.push(paragraph_text(
            list_item_part_spans(&items[part.index], part, family, font_size),
            &BlockStyle::default(),
            family,
            font_size,
        ));
    }
    col.into()
}

fn styled_span<'a>(
    ts: &'a TextSpan,
    family: font::Family,
    font_size: f32,
) -> cosmic::iced::widget::text::Span<'a, RenderMessage> {
    style_span(
        span(ts.text.as_str()),
        family,
        font_size,
        &ts.style,
        ts.color,
        ts.font_size_em,
        ts.link.clone(),
    )
}

fn highlight_background(theme: &cosmic::Theme) -> cosmic::iced::Color {
    let accent = theme.cosmic().accent.base;
    cosmic::iced::Color::from_rgba(
        accent.color.red,
        accent.color.green,
        accent.color.blue,
        accent.alpha,
    )
}

fn highlight_text_color(theme: &cosmic::Theme) -> cosmic::iced::Color {
    let accent = theme.cosmic().accent.on;
    cosmic::iced::Color::from_rgba(
        accent.color.red,
        accent.color.green,
        accent.color.blue,
        accent.alpha,
    )
}

fn search_match_background(theme: &cosmic::Theme) -> cosmic::iced::Color {
    let accent = theme.cosmic().accent.base;
    cosmic::iced::Color::from_rgba(accent.color.red, accent.color.green, accent.color.blue, 0.2)
}

#[cfg(test)]
mod justification_tests {
    use super::*;

    #[test]
    fn clicking_a_linked_image_follows_its_link() {
        use cosmic::iced::core::clipboard;
        use cosmic::iced::core::mouse;
        use cosmic::iced::runtime::user_interface::Cache;
        use cosmic::iced::runtime::user_interface::UserInterface;
        let block = ContentBlock::LinkedImage {
            href: "https://example.com".into(),
            image: Box::new(ContentBlock::Svg {
                alt: "image".into(),
                content:
                    "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"40\"></svg>"
                        .into(),
                style: BlockStyle::default(),
                aspect_ratio: Some(1.0),
            }),
        };
        let handles = Default::default();
        let ctx = RenderContext {
            justify_paragraphs: false,
            font_size: 16.0,
            copy_code_label: String::new,
            open_image_label: || "Open image".into(),
            open_link_label: || "Open link".into(),
            family: font::Family::SansSerif,
            max_image_height: 100.0,
            image_handles: &handles,
            inline_image_handles: &Default::default(),
        };
        let mut renderer = crate::measure::headless_renderer();
        let mut ui = UserInterface::build(
            ctx.render_block(&block, BlockHighlight::None),
            Size::new(200.0, 100.0),
            Cache::default(),
            &mut renderer,
        );
        let mut messages = Vec::new();
        ui.update(
            &[cosmic::iced::Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Left,
            ))],
            mouse::Cursor::Available(cosmic::iced::Point::new(100.0, 10.0)),
            &mut renderer,
            &mut clipboard::Null,
            &mut messages,
        );
        assert!(
            matches!(messages.as_slice(), [RenderMessage::FollowLink(href)] if href == "https://example.com")
        );
    }

    #[test]
    fn justification_override_preserves_explicit_center_and_right_alignment() {
        let ctx = RenderContext {
            justify_paragraphs: true,
            font_size: 16.0,
            copy_code_label: String::new,
            open_image_label: || "Open image".into(),
            open_link_label: || "Open link".into(),
            family: font::Family::SansSerif,
            max_image_height: 400.0,
            image_handles: &Default::default(),
            inline_image_handles: &Default::default(),
        };
        for (input, expected) in [
            (None, TextAlign::Justify),
            (Some(TextAlign::Left), TextAlign::Justify),
            (Some(TextAlign::Center), TextAlign::Center),
            (Some(TextAlign::Right), TextAlign::Right),
        ] {
            let style = BlockStyle {
                text_align: input,
                ..BlockStyle::default()
            };
            assert_eq!(ctx.paragraph_style(&style).text_align, Some(expected));
        }
    }

    #[test]
    fn justification_fills_wrapped_lines_and_leaves_the_last_line_ragged() {
        let width = 240.0;
        let size = 16.0;
        let family = font::Family::SansSerif;
        let spans = vec![
            span("The first sentence has several words and "),
            span("a link").link(RenderMessage::FollowLink("#note".into())),
            span(" with more words. The last line is short."),
        ];
        let left = BlockStyle::default();
        let justified = BlockStyle {
            text_align: Some(TextAlign::Justify),
            ..BlockStyle::default()
        };
        let left_layout = layout_paragraph(&spans, &left, family, size, width);
        let justified_layout = layout_paragraph(&spans, &justified, family, size, width);
        let left_widths: Vec<_> = left_layout
            .buffer()
            .layout_runs()
            .map(|run| run.line_w)
            .collect();
        let justified_widths: Vec<_> = justified_layout
            .buffer()
            .layout_runs()
            .map(|run| run.line_w)
            .collect();
        assert!(justified_widths.len() > 1);
        assert_eq!(justified_widths.len(), left_widths.len());
        let (last, wrapped) = justified_widths.split_last().unwrap();
        assert!(
            wrapped.iter().all(|line| (line - width).abs() < 1.0),
            "{justified_widths:?}"
        );
        assert!((*last - left_widths.last().unwrap()).abs() < 1.0);
        assert!(*last < width - 1.0);
    }
}
