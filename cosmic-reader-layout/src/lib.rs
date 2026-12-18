//! HTML and XHTML to content blocks, and the paginated libcosmic page view
//! that draws them.
//!
//! [`content`] parses documents into [`ContentBlock`]s. The layout modules
//! ([`pagination`], [`measure`], [`render`], [`inline`], [`page_view`]) turn
//! those blocks into pages. [`page_view::PageView`] is the reading surface the
//! EPUB and Markdown readers embed.

pub mod content;
pub mod inline;
pub mod measure;
pub mod page_view;
pub mod pagination;
pub mod render;

use std::collections::HashMap;

pub use content::BlockStyle;
pub use content::ContentBlock;
pub use content::InlineImage;
pub use content::InlineStyle;
pub use content::ListItem;
pub use content::StyleSheet;
pub use content::TableCell;
pub use content::TextAlign;
pub use content::TextOrigin;
pub use content::TextSpan;
pub use content::parse_css;
pub use content::parse_html_fragment;
pub use content::parse_xhtml_with_paths;
use cosmic::widget;

/// Collect stable image handles keyed by data pointer, recursing into nested blocks.
pub fn collect_image_handles(
    blocks: &[ContentBlock],
    map: &mut HashMap<usize, widget::image::Handle>,
) {
    for block in blocks {
        match block {
            ContentBlock::Image { data, .. } if !data.is_empty() => {
                map.insert(
                    data.as_ptr() as usize,
                    widget::image::Handle::from_bytes(data.clone()),
                );
            }
            ContentBlock::LinkedImage { image, .. } => {
                collect_image_handles(std::slice::from_ref(image.as_ref()), map)
            }
            ContentBlock::Figure { blocks, .. } => collect_image_handles(blocks, map),
            ContentBlock::BlockQuote { children } => collect_image_handles(children, map),
            ContentBlock::Footnote { blocks, .. } => collect_image_handles(blocks, map),
            _ => {}
        }
    }
}

/// Stable handles for inline images, keyed by their shared payload pointer.
pub type InlineImageHandles = HashMap<usize, render::BookImage>;

/// Construct image handles once per document, including nested content.
pub fn collect_inline_image_handles(blocks: &[ContentBlock]) -> InlineImageHandles {
    fn spans(spans: &[crate::content::TextSpan], handles: &mut InlineImageHandles) {
        for image in spans.iter().filter_map(|span| span.image.as_ref()) {
            let Some(data) = &image.data else { continue };
            let key = data.as_ptr() as usize;
            handles.entry(key).or_insert_with(|| {
                if image.media_type.as_deref() == Some("image/svg+xml") {
                    render::BookImage::Svg(widget::svg::Handle::from_memory(data.to_vec()))
                } else {
                    let bytes = cosmic::iced::core::Bytes::from_owner(data.clone());
                    render::BookImage::Raster {
                        handle: widget::image::Handle::from_bytes(bytes),
                        natural_width: image.natural_width,
                        natural_height: image.natural_height,
                    }
                }
            });
        }
    }
    fn visit(blocks: &[ContentBlock], handles: &mut InlineImageHandles) {
        for block in blocks {
            match block {
                ContentBlock::Paragraph { spans: content, .. }
                | ContentBlock::Heading { spans: content, .. }
                | ContentBlock::Preformatted { spans: content, .. } => spans(content, handles),
                ContentBlock::UnorderedList { items } | ContentBlock::OrderedList { items, .. } => {
                    for item in items {
                        spans(&item.spans, handles);
                    }
                }
                ContentBlock::Table { rows } => {
                    for cell in rows.iter().flatten() {
                        spans(&cell.spans, handles);
                    }
                }
                ContentBlock::Figure {
                    blocks, caption, ..
                } => {
                    spans(caption, handles);
                    visit(blocks, handles);
                }
                ContentBlock::Footnote { blocks, .. } => visit(blocks, handles),
                ContentBlock::BlockQuote { children } => visit(children, handles),
                ContentBlock::LinkedImage { image, .. } => {
                    visit(std::slice::from_ref(image.as_ref()), handles)
                }
                _ => {}
            }
        }
    }
    let mut handles = HashMap::new();
    visit(blocks, &mut handles);
    handles
}
