use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InlineStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub monospaced: bool,
}

#[derive(Clone, Debug)]
pub struct InlineImage {
    pub id: usize,
    pub alt: String,
    pub data: Option<Arc<[u8]>>,
    pub media_type: Option<String>,
    pub natural_width: u32,
    pub natural_height: u32,
}

/// Source identity of a rendered scalar, used to migrate Markdown positions.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TextOrigin {
    Text {
        event: usize,
        scalar: usize,
    },
    Image {
        occurrence: usize,
    },
    Synthetic {
        element: usize,
        kind: u8,
        ordinal: usize,
    },
}

#[derive(Clone, Debug)]
pub struct TextSpan {
    /// Per-scalar source identities; empty for spans without provenance.
    pub origins: Vec<TextOrigin>,
    /// An inline image occupies one object replacement character in `text`.
    pub image: Option<InlineImage>,
    pub text: String,
    pub style: InlineStyle,
    /// Href from an enclosing `<a>` element, if any.
    pub link: Option<String>,
    /// Per-span color override from `color: ...` in a `style` attribute.
    pub color: Option<[u8; 3]>,
    /// Per-span font-size multiplier from `font-size: ...` in a `style` attribute.
    pub font_size_em: Option<f32>,
}

/// Horizontal text alignment derived from a `text-align` CSS property.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

/// Block-level style properties extracted from a `style="..."` attribute or CSS stylesheet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlockStyle {
    pub text_align: Option<TextAlign>,
    /// `font-size` expressed as an em multiplier (1.0 = normal body size).
    pub font_size_em: Option<f32>,
    /// RGB color from `color: #rrggbb` / `color: rgb(r,g,b)`.
    pub color: Option<[u8; 3]>,
    /// Top margin as em multiplier.
    pub margin_top_em: Option<f32>,
    /// Bottom margin as em multiplier.
    pub margin_bottom_em: Option<f32>,
}

impl BlockStyle {
    /// Merge `other` on top of `self`: values present in `other` override `self`.
    pub fn merge(self, other: BlockStyle) -> BlockStyle {
        BlockStyle {
            text_align: other.text_align.or(self.text_align),
            font_size_em: other.font_size_em.or(self.font_size_em),
            color: other.color.or(self.color),
            margin_top_em: other.margin_top_em.or(self.margin_top_em),
            margin_bottom_em: other.margin_bottom_em.or(self.margin_bottom_em),
        }
    }
}

#[derive(Clone, Debug)]
pub enum ContentBlock {
    Heading {
        level: u8,
        text: String,
        spans: Vec<TextSpan>,
        style: BlockStyle,
    },
    Paragraph {
        text: String,
        spans: Vec<TextSpan>,
        style: BlockStyle,
    },
    Preformatted {
        text: String,
        spans: Vec<TextSpan>,
        style: BlockStyle,
        /// Language declared on the code element, if present.
        language: Option<String>,
    },
    BlockQuote {
        children: Vec<ContentBlock>,
    },
    UnorderedList {
        items: Vec<ListItem>,
    },
    OrderedList {
        start: u32,
        items: Vec<ListItem>,
    },
    Image {
        alt: String,
        data: Vec<u8>,
        media_type: String,
        /// Natural pixel width decoded from image data; 0 if unknown.
        natural_width: u32,
        /// Natural pixel height decoded from image data; 0 if unknown.
        natural_height: u32,
    },
    /// An image whose activation follows a link instead of opening the image viewer.
    LinkedImage {
        href: String,
        image: Box<ContentBlock>,
    },
    Svg {
        alt: String,
        content: String,
        style: BlockStyle,
        /// Width-to-height ratio from the SVG `viewBox` attribute (`w / h`).
        /// `None` if no viewBox was found or it could not be parsed.
        aspect_ratio: Option<f32>,
    },
    Table {
        rows: Vec<Vec<TableCell>>,
    },
    HorizontalRule,
    /// A footnote body, identified by its HTML `id` attribute.
    /// Produced by `<aside epub:type="footnote">` or `<li>` elements inside
    /// a footnote-section container (`class="footnotes"`, `role="doc-endnotes"`, etc.).
    Footnote {
        id: String,
        blocks: Vec<ContentBlock>,
    },
    /// A zero-height marker block representing an HTML element that carries an
    /// `id` attribute.  Emitted immediately before the element's content so
    /// that `build_anchor_map` can map the id to an absolute y-offset in the
    /// rendered block stream.  Invisible in all rendered views.
    Anchor {
        id: String,
    },
    /// A `<figure>` element: inner content blocks (typically an image) followed
    /// by an optional `<figcaption>` rendered below as a smaller italic caption.
    Figure {
        blocks: Vec<ContentBlock>,
        /// Spans from the `<figcaption>` element; may be empty.
        caption: Vec<TextSpan>,
        /// Plain-text version of the caption (concatenated span text).
        caption_text: String,
    },
}

#[derive(Clone, Debug)]
pub struct ListItem {
    pub text: String,
    pub spans: Vec<TextSpan>,
    pub style: BlockStyle,
}

#[derive(Clone, Debug)]
pub struct TableCell {
    pub text: String,
    pub spans: Vec<TextSpan>,
    pub is_header: bool,
}
