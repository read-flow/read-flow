//! EPUB chapter loading and a reusable libcosmic reading surface.
//!
//! Use [`reader::Reader`] for a paginated book with chapter navigation and a
//! restorable position, or [`page_view::PageView`] in a host that manages its
//! own reader state. Hosts supply persistence and handle view messages.

pub mod measure;
pub mod page_view;
pub mod pagination;
pub mod reader;
pub mod render;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use cosmic::widget;
use epub::ContentBlock;
use epub::Document as _;
use epub::EpubDocument;
use epub::StyleSheet;

#[derive(Clone, Debug)]
pub struct EpubChapter {
    pub label: String,
    /// Resolved zip path for this spine item (e.g. `OEBPS/Text/ch1.xhtml`).
    pub href: String,
    blocks: Arc<[ContentBlock]>,
    /// DOM node paths parallel to `blocks`, one per top-level block.
    /// Each path is a sequence of 0-based element-child indices starting from
    /// within `<html>` (body index first, then block index within body).
    block_paths: Vec<Vec<u32>>,
    /// Stable image handles keyed by the raw pointer of each image's data `Vec`.
    /// Created once so the handle ID is stable across frames; required because
    /// the wgpu renderer decodes images asynchronously keyed by handle ID —
    /// a fresh `Handle::from_bytes` call per frame would produce a new ID each
    /// time, preventing the decoded texture from ever being found in the cache.
    /// The pointer is valid for the lifetime of this chapter (data lives in `blocks`).
    image_handles: HashMap<usize, widget::image::Handle>,
    inline_image_handles: InlineImageHandles,
    /// Raw XHTML source for debug display.
    pub raw_html: String,
}

impl EpubChapter {
    pub fn blocks(&self) -> &[ContentBlock] {
        &self.blocks
    }

    /// Locate a top-level target, including footnotes represented as blocks.
    pub fn block_for_fragment(&self, fragment: &str) -> Option<usize> {
        self.blocks.iter().position(|block| {
            matches!(block, ContentBlock::Anchor { id } | ContentBlock::Footnote { id, .. } if id == fragment)
        })
    }

    /// Build a locator for a top-level block in the reading order.
    pub fn locator(&self, chapter_idx: usize, block_idx: usize) -> epub::Locator {
        let node_path = self.block_paths.get(block_idx).cloned().unwrap_or_default();
        epub::Locator {
            spine_index: chapter_idx as u32,
            node_path,
            char_offset: 0,
        }
    }

    /// Find the flat block index in `chapter` whose stored node path best matches `target`.
    /// "Best match" means the stored path is the longest prefix of `target`, giving
    /// paragraph-level granularity for any CFI including text-node sub-offsets.
    /// Of blocks sharing that path, such as the parts of a paragraph split
    /// around a large image, the first wins.
    pub fn block_index_for_path(&self, target: &[u32]) -> usize {
        if target.is_empty() {
            return 0;
        }
        // `max_by_key` keeps the last maximum, so walk backwards.
        self.block_paths
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, p)| !p.is_empty() && target.starts_with(p.as_slice()))
            .max_by_key(|(_, p)| p.len())
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    pub fn image_handles(&self) -> &HashMap<usize, widget::image::Handle> {
        &self.image_handles
    }

    pub fn inline_image_handles(&self) -> &InlineImageHandles {
        &self.inline_image_handles
    }

    fn new(
        label: String,
        href: String,
        blocks: Vec<ContentBlock>,
        block_paths: Vec<Vec<u32>>,
        raw_html: String,
    ) -> Self {
        let blocks: Arc<[ContentBlock]> = blocks.into();
        let mut image_handles = HashMap::new();
        collect_image_handles(&blocks, &mut image_handles);
        let inline_image_handles = collect_inline_image_handles(&blocks);
        Self {
            label,
            href,
            blocks,
            block_paths,
            image_handles,
            inline_image_handles,
            raw_html,
        }
    }
}

/// Resolve embedded SVG image references in-place at chapter load time, so that
/// rendering doesn't need to read from the zip archive on every frame.
fn resolve_svg_blocks(blocks: &mut Vec<ContentBlock>, chapter_href: &str, doc: &EpubDocument) {
    for block in blocks {
        match block {
            ContentBlock::Svg { content, .. } => {
                *content =
                    epub::content::resolve_svg_images(content, chapter_href, &mut |img_path| {
                        match doc.resolve_resource(img_path) {
                            Ok(img_data) => {
                                let media_type = epub::content::guess_media_type(img_path);
                                Some((img_data, media_type))
                            }
                            Err(e) => {
                                tracing::info!(
                                    "SVG image resource not found in chapter \
                                 {chapter_href}: {img_path} ({e})"
                                );
                                None
                            }
                        }
                    });
            }
            ContentBlock::Figure { blocks, .. } => resolve_svg_blocks(blocks, chapter_href, doc),
            ContentBlock::BlockQuote { children } => {
                resolve_svg_blocks(children, chapter_href, doc)
            }
            ContentBlock::Footnote { blocks, .. } => resolve_svg_blocks(blocks, chapter_href, doc),
            _ => {}
        }
    }
}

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
    fn spans(spans: &[epub::content::TextSpan], handles: &mut InlineImageHandles) {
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

/// Load the linear chapters of an EPUB. Call from a blocking thread.
pub fn load_epub_chapters(
    path: &Path,
) -> Result<(String, Vec<EpubChapter>, EpubDocument), epub::EpubError> {
    let epub_doc = EpubDocument::open(path)?;

    let title = epub_doc.metadata().title.clone().unwrap_or_default();

    let spine = epub_doc.spine().to_vec();
    let mut chapters = Vec::with_capacity(spine.len());

    for (idx, item) in spine.iter().filter(|item| item.linear).enumerate() {
        let mut label = item
            .label
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| item.id.clone());
        if label.is_empty() {
            label = format!("Chapter {}", idx + 1);
        }

        let (blocks, block_paths, raw_html) = match epub_doc.resolve_resource(&item.href) {
            Ok(data) => parse_chapter(&epub_doc, &item.href, &data),
            Err(e) => {
                tracing::warn!("failed to resolve spine item {}: {e}", item.href);
                (Vec::new(), Vec::new(), String::new())
            }
        };

        chapters.push(EpubChapter::new(
            label,
            item.href.clone(),
            blocks,
            block_paths,
            raw_html,
        ));
    }

    Ok((title, chapters, epub_doc))
}

/// Load an archive chapter reached through a link outside the linear spine.
pub fn load_linked_chapter(doc: &EpubDocument, href: &str) -> Result<EpubChapter, epub::EpubError> {
    let data = doc.resolve_resource(href)?;
    let (blocks, block_paths, raw_html) = parse_chapter(doc, href, &data);
    Ok(EpubChapter::new(
        href.to_owned(),
        href.to_owned(),
        blocks,
        block_paths,
        raw_html,
    ))
}

fn parse_chapter(
    doc: &EpubDocument,
    href: &str,
    data: &[u8],
) -> (Vec<ContentBlock>, Vec<Vec<u32>>, String) {
    let raw_html = String::from_utf8_lossy(data).into_owned();
    let stylesheet = load_chapter_stylesheets(&raw_html, href, doc);
    let (mut blocks, block_paths) =
        epub::content::parse_xhtml_with_paths(data, href, &stylesheet, &mut |img_path| match doc
            .resolve_resource(img_path)
        {
            Ok(img_data) => Some((img_data, epub::content::guess_media_type(img_path))),
            Err(error) => {
                tracing::info!("image resource not found in chapter {href}: {img_path} ({error})");
                None
            }
        });
    resolve_svg_blocks(&mut blocks, href, doc);
    (blocks, block_paths, raw_html)
}

/// Extract `<link rel="stylesheet" href="...">` references and inline `<style>` blocks
/// from XHTML and load/parse them into a merged `StyleSheet`.
fn load_chapter_stylesheets(xhtml: &str, chapter_href: &str, doc: &EpubDocument) -> StyleSheet {
    let mut stylesheet = StyleSheet::empty();
    let base = epub::content::base_dir(chapter_href);

    // Extract linked external stylesheets: <link rel="stylesheet" href="..." />
    for segment in xhtml.split("<link") {
        let Some(end) = segment.find('>') else {
            continue;
        };
        let tag_content = &segment[..end];
        let lower = tag_content.to_ascii_lowercase();
        if !lower.contains("stylesheet") {
            continue;
        }
        let href = extract_attr_value(tag_content, "href");
        let Some(href) = href else { continue };

        let resolved = epub::content::resolve_href(base, href);
        match doc.resolve_resource(&resolved) {
            Ok(css_data) => {
                let css_text = String::from_utf8_lossy(&css_data);
                let sheet = epub::content::parse_css(&css_text);
                stylesheet.merge(sheet);
            }
            Err(e) => {
                tracing::debug!("failed to load stylesheet {resolved}: {e}");
            }
        }
    }

    // Extract inline <style> blocks from the <head>.
    let lower_xhtml = xhtml.to_ascii_lowercase();
    let mut search_start = 0;
    while let Some(tag_start) = lower_xhtml[search_start..].find("<style") {
        let abs_tag_start = search_start + tag_start;
        // Find the closing '>' of the opening tag (may have attributes like type="text/css")
        let Some(tag_end) = lower_xhtml[abs_tag_start..].find('>') else {
            break;
        };
        let content_start = abs_tag_start + tag_end + 1;
        let Some(close_pos) = lower_xhtml[content_start..].find("</style") else {
            break;
        };
        let css_text = &xhtml[content_start..content_start + close_pos];
        let sheet = epub::content::parse_css(css_text);
        stylesheet.merge(sheet);
        search_start = content_start + close_pos + "</style".len();
    }

    stylesheet
}

/// Extract the value of an HTML attribute from a tag fragment.
/// Handles both single and double-quoted values.
fn extract_attr_value<'a>(tag_content: &'a str, attr_name: &str) -> Option<&'a str> {
    // Find the attribute name (case-insensitive)
    let lower = tag_content.to_ascii_lowercase();
    let attr_pos = lower.find(attr_name)?;
    let rest = &tag_content[attr_pos + attr_name.len()..];
    // Skip whitespace and '='
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=')?;
    let rest = rest.trim_start();
    // Extract quoted value
    if let Some(rest) = rest.strip_prefix('"') {
        let end = rest.find('"')?;
        Some(&rest[..end])
    } else if let Some(rest) = rest.strip_prefix('\'') {
        let end = rest.find('\'')?;
        Some(&rest[..end])
    } else {
        // Unquoted value (up to whitespace or >)
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        if end > 0 { Some(&rest[..end]) } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_handles_share_payload_and_remain_stable_for_cloned_spans() {
        let blocks = epub::content::parse_html_with_image_resolver(
            b"<p>before <img src='x.png' alt='x'> after</p>",
            &mut |_| Some((vec![1, 2, 3], "image/png".into())),
        );
        let ContentBlock::Paragraph { spans, .. } = &blocks[0] else {
            panic!("expected paragraph")
        };
        let original = spans.iter().find(|span| span.image.is_some()).unwrap();
        let duplicate = original.clone();
        let data = original
            .image
            .as_ref()
            .unwrap()
            .data
            .as_ref()
            .unwrap()
            .clone();
        let key = data.as_ptr() as usize;
        let duplicate_block = ContentBlock::Paragraph {
            text: "\u{fffc}".into(),
            spans: vec![duplicate],
            style: Default::default(),
        };
        let mut blocks = blocks;
        blocks.push(duplicate_block);
        let handles = collect_inline_image_handles(&blocks);
        assert_eq!(handles.len(), 1);
        let render::BookImage::Raster { handle, .. } = &handles[&key] else {
            panic!("expected raster")
        };
        let cloned_handle = handle.clone();
        assert_eq!(handle, &cloned_handle);
        let widget::image::Handle::Bytes(_, bytes) = handle else {
            panic!("expected bytes")
        };
        assert_eq!(bytes.as_ptr(), data.as_ptr());
        assert_eq!(
            handles.get(&key).map(|h| match h {
                render::BookImage::Raster { handle, .. } => handle,
                _ => unreachable!(),
            }),
            Some(&cloned_handle)
        );
    }

    #[test]
    fn inline_svg_handle_is_reused() {
        let blocks = epub::content::parse_html_with_image_resolver(
            b"<p>A <img src='x.svg' alt='x'> B</p>",
            &mut |_| Some((b"<svg viewBox='0 0 3 2'/>".to_vec(), "image/svg+xml".into())),
        );
        let ContentBlock::Paragraph { spans, .. } = &blocks[0] else {
            panic!("expected paragraph")
        };
        let image = spans.iter().find_map(|span| span.image.as_ref()).unwrap();
        let key = image.data.as_ref().unwrap().as_ptr() as usize;
        let handles = collect_inline_image_handles(&blocks);
        let render::BookImage::Svg(handle) = &handles[&key] else {
            panic!("expected svg")
        };
        let cloned = handle.clone();
        assert_eq!(handle, &cloned);
        assert!(
            matches!(handles.get(&key), Some(render::BookImage::Svg(cached)) if cached == &cloned)
        );
    }

    #[test]
    fn split_nested_list_locators_resolve_to_the_original_block() {
        let html =
            b"<html><body><ol><li>one<ul><li>nested</li></ul></li><li>two</li></ol></body></html>";
        let (blocks, paths) = epub::content::parse_xhtml_with_paths(
            html,
            "chapter.xhtml",
            &epub::StyleSheet::empty(),
            &mut |_| None,
        );
        let chapter = EpubChapter::new(
            "Chapter".into(),
            "chapter.xhtml".into(),
            blocks,
            paths,
            String::new(),
        );
        for index in 0..chapter.blocks().len() {
            let locator = chapter.locator(0, index);
            assert_eq!(chapter.block_index_for_path(&locator.node_path), index);
        }
    }

    #[test]
    fn locator_of_a_paragraph_split_around_a_large_image_resolves_to_its_first_part() {
        let html = b"<html><body><p>Intro</p><p>Before <img src='big.svg' alt='big'/> after</p></body></html>";
        let (blocks, paths) = epub::content::parse_xhtml_with_paths(
            html,
            "chapter.xhtml",
            &epub::StyleSheet::empty(),
            &mut |_| {
                Some((
                    b"<svg width='400' height='300'/>".to_vec(),
                    "image/svg+xml".into(),
                ))
            },
        );
        let chapter = EpubChapter::new(
            "Chapter".into(),
            "chapter.xhtml".into(),
            blocks,
            paths,
            String::new(),
        );
        assert_eq!(chapter.blocks().len(), 4);
        for index in 1..4 {
            let locator = chapter.locator(0, index);
            assert_eq!(chapter.block_index_for_path(&locator.node_path), 1);
        }
    }

    #[test]
    fn cloned_chapter_keeps_its_image_handle() {
        let chapter = EpubChapter::new(
            "Chapter".into(),
            "chapter.xhtml".into(),
            vec![ContentBlock::Image {
                alt: "Illustration".into(),
                data: vec![1, 2, 3],
                media_type: "image/png".into(),
                natural_width: 0,
                natural_height: 0,
            }],
            vec![vec![1, 0]],
            String::new(),
        );
        let cloned = chapter.clone();
        let ContentBlock::Image { data, .. } = &cloned.blocks()[0] else {
            panic!("expected the chapter image");
        };
        let key = data.as_ptr() as usize;
        assert_eq!(cloned.image_handles()[&key], chapter.image_handles()[&key]);
    }

    fn showcase() -> Vec<EpubChapter> {
        let (_, chapters, _) =
            load_epub_chapters(read_flow_fixtures::showcase_epub()).expect("load the showcase");
        chapters
    }

    /// Names of the kinds of content in `blocks`, nested content included.
    /// The match is exhaustive, so a new kind of block fails to compile here
    /// until the showcase EPUB shows it too.
    fn content_kinds(blocks: &[ContentBlock]) -> Vec<&'static str> {
        let has_inline_image = |spans: &[epub::TextSpan]| spans.iter().any(|s| s.image.is_some());
        blocks
            .iter()
            .flat_map(|block| match block {
                ContentBlock::Heading { .. } => vec!["heading"],
                ContentBlock::Paragraph { spans, .. } if has_inline_image(spans) => {
                    vec!["paragraph", "inline image"]
                }
                ContentBlock::Paragraph { .. } => vec!["paragraph"],
                ContentBlock::Preformatted { .. } => vec!["preformatted"],
                ContentBlock::BlockQuote { children } => {
                    [vec!["block quote"], content_kinds(children)].concat()
                }
                ContentBlock::UnorderedList { .. } => vec!["unordered list"],
                ContentBlock::OrderedList { .. } => vec!["ordered list"],
                ContentBlock::Image { .. } => vec!["image"],
                ContentBlock::LinkedImage { image, .. } => [
                    vec!["linked image"],
                    content_kinds(std::slice::from_ref(image)),
                ]
                .concat(),
                ContentBlock::Svg { .. } => vec!["svg"],
                ContentBlock::Table { .. } => vec!["table"],
                ContentBlock::HorizontalRule => vec!["horizontal rule"],
                ContentBlock::Footnote { blocks, .. } => {
                    [vec!["footnote"], content_kinds(blocks)].concat()
                }
                ContentBlock::Anchor { .. } => vec!["anchor"],
                ContentBlock::Figure { blocks, .. } => {
                    [vec!["figure"], content_kinds(blocks)].concat()
                }
            })
            .collect()
    }

    #[test]
    fn showcase_shows_every_kind_of_content() {
        let kinds: std::collections::BTreeSet<_> = showcase()
            .iter()
            .flat_map(|chapter| content_kinds(chapter.blocks()))
            .collect();
        let expected = [
            "anchor",
            "block quote",
            "figure",
            "footnote",
            "heading",
            "horizontal rule",
            "image",
            "inline image",
            "linked image",
            "ordered list",
            "paragraph",
            "preformatted",
            "svg",
            "table",
            "unordered list",
        ];
        assert_eq!(kinds, expected.into_iter().collect());
    }

    #[test]
    fn showcase_keeps_loose_text_in_reading_order() {
        let chapters = showcase();
        let chapter = chapters
            .iter()
            .find(|chapter| chapter.href.ends_with("irregular.xhtml"))
            .expect("the irregular markup chapter");
        fn texts(blocks: &[ContentBlock]) -> Vec<String> {
            blocks
                .iter()
                .flat_map(|block| match block {
                    ContentBlock::Paragraph { text, .. } => vec![text.clone()],
                    ContentBlock::BlockQuote { children } => texts(children),
                    _ => Vec::new(),
                })
                .collect()
        }
        let numbers: Vec<u32> = texts(chapter.blocks())
            .iter()
            .filter_map(|text| {
                let text = text.trim_start_matches("> ");
                text.split_once(". ")?.0.parse().ok()
            })
            .collect();
        assert_eq!(numbers, (1..=9).collect::<Vec<_>>());
    }
}
pub mod inline;
