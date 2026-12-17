mod classify;
mod end_tag;
mod start_tag;
mod state;
mod util;

use html5ever::tokenizer::BufferQueue;
use html5ever::tokenizer::Tag;
use html5ever::tokenizer::TagKind;
use html5ever::tokenizer::Token;
use html5ever::tokenizer::TokenSink;
use html5ever::tokenizer::TokenSinkResult;
use html5ever::tokenizer::Tokenizer;
use html5ever::tokenizer::TokenizerOpts;
use state::ContentSink;
use state::in_preformatted;
use util::PendingImage;
// Re-export for stylesheet.rs (uses `super::parser::parse_css_declarations`)
pub(crate) use util::parse_css_declarations;

use super::block::BlockStyle;
use super::block::ContentBlock;
use super::block::InlineStyle;
use super::block::TextSpan;
use super::resolve::base_dir;
use super::resolve::resolve_href;
use super::stylesheet::StyleSheet;

impl TokenSink for ContentSink {
    type Handle = ();

    fn process_token(&self, token: Token, _line_number: u64) -> TokenSinkResult<Self::Handle> {
        let mut state = self.state.borrow_mut();

        match token {
            Token::TagToken(Tag {
                kind: TagKind::StartTag,
                ref name,
                ref attrs,
                self_closing,
                ..
            }) => {
                let tag_name = name.as_ref();
                state.element_event += 1;
                start_tag::handle_start_tag(&mut state, tag_name, attrs, self_closing);
            }

            Token::TagToken(Tag {
                kind: TagKind::EndTag,
                ref name,
                ..
            }) => {
                let tag_name = name.as_ref();

                if state.skip_depth > 0 {
                    state.skip_depth -= 1;
                    return TokenSinkResult::Continue;
                }

                let entry = if state.stack.last().is_some_and(|e| e.tag == tag_name) {
                    let e = state.stack.pop().unwrap();
                    // Clear children-depth slot so sibling elements start their
                    // child counts from 0, not inherited from this element's subtree.
                    state.clear_child_count_for_closed_element();
                    e
                } else {
                    return TokenSinkResult::Continue;
                };

                end_tag::handle_end_tag(&mut state, tag_name, entry);
            }

            Token::CharacterTokens(text) => {
                if state.skip_depth > 0 {
                    return TokenSinkResult::Continue;
                }
                let event = state.text_event;
                state.text_event += 1;
                let capture_origins = state.capture_origins;
                let in_pre = in_preformatted(&state.stack);
                let in_svg = state.stack.iter().any(|e| e.tag == "svg");
                if let Some(entry) = state.stack.last_mut() {
                    // Accumulate raw content for SVG elements (including text and tags)
                    if in_svg {
                        // Find the SVG entry to accumulate content
                        if let Some(svg_entry) = state.stack.iter_mut().find(|e| e.tag == "svg") {
                            svg_entry.svg_content.push_str(&text);
                        }
                    } else if in_pre {
                        entry.text.push_str(&text);
                        if capture_origins {
                            entry.text_origins.extend(text.chars().enumerate().map(
                                |(scalar, _)| crate::content::block::TextOrigin::Text {
                                    event,
                                    scalar,
                                },
                            ));
                        }
                    } else {
                        // Check whether the accumulated content (text buffer or last span)
                        // already ends with a space to avoid doubling.
                        let prev_ends_with_space = if !entry.text.is_empty() {
                            entry.text.ends_with(' ')
                        } else {
                            entry.spans.last().is_some_and(|s| s.text.ends_with(' '))
                        };
                        if capture_origins {
                            let (normalized, origins) =
                                util::normalize_html_whitespace_with_origins(
                                    &text,
                                    prev_ends_with_space,
                                    event,
                                );
                            entry.text.push_str(&normalized);
                            entry.text_origins.extend(origins);
                        } else {
                            entry.text.push_str(&util::normalize_html_whitespace(
                                &text,
                                prev_ends_with_space,
                            ));
                        }
                    }
                }
            }

            Token::DoctypeToken(_) => {}
            Token::CommentToken(_) => {}
            Token::NullCharacterToken => {}
            Token::EOFToken => {}
            Token::ParseError(_) => {}
        }

        TokenSinkResult::Continue
    }
}

/// Tallest natural height, in pixels, of an image an EPUB paragraph keeps
/// inline with its text; a taller one is drawn as a block between the text
/// before and after it.
pub const LARGE_INLINE_IMAGE_HEIGHT: u32 = 64;

/// Tokenize `xhtml`, resolve images, and return `(blocks, paths)`.
/// All other public parse functions delegate here.
fn run_parser<F>(
    xhtml: &[u8],
    chapter_href: Option<&str>,
    stylesheet: &StyleSheet,
    resolve_image: &mut F,
    legacy_markdown_images: bool,
    capture_origins: bool,
) -> (Vec<ContentBlock>, Vec<Vec<u32>>, Vec<(Vec<usize>, usize)>)
where
    F: FnMut(&str) -> Option<(Vec<u8>, String)>,
{
    let html_str = String::from_utf8_lossy(xhtml);
    let sink = ContentSink::new(
        chapter_href,
        stylesheet.clone(),
        legacy_markdown_images,
        capture_origins,
    );
    let tokenizer = Tokenizer::new(sink, TokenizerOpts::default());
    let buf = BufferQueue::default();
    buf.push_back(html5ever::tendril::StrTendril::from(html_str.as_ref()));
    let _ = tokenizer.feed(&buf);
    tokenizer.end();
    let (mut blocks, mut paths, pending_images) = tokenizer.sink.into_blocks_and_pending();
    let image_origins = if capture_origins {
        legacy_image_origins(&blocks)
    } else {
        Vec::new()
    };
    if !pending_images.is_empty() {
        resolve_images(&mut blocks, &pending_images, resolve_image);
    }
    paths.resize(blocks.len(), vec![]);
    if chapter_href.is_some() {
        (blocks, paths) = split_large_inline_images(blocks, paths);
    }
    (blocks, paths, image_origins)
}

/// Split each paragraph of `blocks` around its inline images taller than
/// [`LARGE_INLINE_IMAGE_HEIGHT`], which become block images between the text
/// before and after them. Every part keeps the paragraph's path in `paths`.
fn split_large_inline_images(
    blocks: Vec<ContentBlock>,
    paths: Vec<Vec<u32>>,
) -> (Vec<ContentBlock>, Vec<Vec<u32>>) {
    blocks
        .into_iter()
        .zip(paths)
        .flat_map(|(block, path)| {
            let parts = split_block(block);
            let count = parts.len();
            parts.into_iter().zip(std::iter::repeat_n(path, count))
        })
        .unzip()
}

/// `block` with its paragraphs, also those nested in containers, split around
/// their large inline images.
fn split_block(block: ContentBlock) -> Vec<ContentBlock> {
    let split_all =
        |blocks: Vec<ContentBlock>| blocks.into_iter().flat_map(split_block).collect::<Vec<_>>();
    match block {
        ContentBlock::Paragraph { text, spans, style } => {
            if !spans.iter().any(is_large_inline_image) {
                return vec![ContentBlock::Paragraph { text, spans, style }];
            }
            let mut parts = Vec::new();
            let mut run = Vec::new();
            for span in spans {
                if is_large_inline_image(&span) {
                    parts.extend(paragraph_from_spans(std::mem::take(&mut run), &style));
                    parts.extend(block_image(span));
                } else {
                    run.push(span);
                }
            }
            parts.extend(paragraph_from_spans(run, &style));
            parts
        }
        ContentBlock::BlockQuote { children } => vec![ContentBlock::BlockQuote {
            children: split_all(children),
        }],
        ContentBlock::Figure {
            blocks,
            caption,
            caption_text,
        } => vec![ContentBlock::Figure {
            blocks: split_all(blocks),
            caption,
            caption_text,
        }],
        ContentBlock::Footnote { id, blocks } => vec![ContentBlock::Footnote {
            id,
            blocks: split_all(blocks),
        }],
        other => vec![other],
    }
}

fn is_large_inline_image(span: &TextSpan) -> bool {
    span.image.as_ref().is_some_and(|image| {
        image.data.is_some() && image.natural_height > LARGE_INLINE_IMAGE_HEIGHT
    })
}

/// A paragraph of `spans` without the whitespace at its ends; `None` when no
/// text remains. EPUB spans carry no origins, so trimming keeps them in step.
fn paragraph_from_spans(mut spans: Vec<TextSpan>, style: &BlockStyle) -> Option<ContentBlock> {
    if let Some(first) = spans.first_mut() {
        first.text = first.text.trim_start().to_owned();
    }
    if let Some(last) = spans.last_mut() {
        last.text = last.text.trim_end().to_owned();
    }
    spans.retain(|span| !span.text.is_empty());
    let text: String = spans.iter().map(|span| span.text.as_str()).collect();
    (!text.is_empty()).then(|| ContentBlock::Paragraph {
        text,
        spans,
        style: style.clone(),
    })
}

/// The block image an inline image `span` draws, linked when the span is.
fn block_image(span: TextSpan) -> Option<ContentBlock> {
    let image = span.image?;
    let data = image.data?;
    let block = if image.media_type.as_deref() == Some("image/svg+xml") {
        let content = String::from_utf8_lossy(&data).into_owned();
        ContentBlock::Svg {
            alt: image.alt,
            aspect_ratio: parse_viewbox_aspect_ratio(&content),
            content,
            style: BlockStyle::default(),
        }
    } else {
        ContentBlock::Image {
            alt: image.alt,
            data: data.to_vec(),
            media_type: image.media_type.unwrap_or_default(),
            natural_width: image.natural_width,
            natural_height: image.natural_height,
        }
    };
    Some(match span.link {
        Some(href) => ContentBlock::LinkedImage {
            href,
            image: Box::new(block),
        },
        None => block,
    })
}

fn legacy_image_origins(blocks: &[ContentBlock]) -> Vec<(Vec<usize>, usize)> {
    fn walk(blocks: &[ContentBlock], path: &mut Vec<usize>, result: &mut Vec<(Vec<usize>, usize)>) {
        for (index, block) in blocks.iter().enumerate() {
            path.push(index);
            let mut item = block;
            while let ContentBlock::LinkedImage { image, .. } = item {
                item = image;
            }
            match item {
                ContentBlock::Paragraph { spans, .. }
                    if spans.len() == 1 && spans[0].image.is_some() =>
                {
                    result.push((path.clone(), spans[0].image.as_ref().unwrap().id));
                }
                ContentBlock::Image { alt, .. } | ContentBlock::Svg { alt, .. } => {
                    if let Some(id) = alt.strip_prefix('\0').and_then(|id| id.parse().ok()) {
                        result.push((path.clone(), id));
                    }
                }
                ContentBlock::BlockQuote { children } => walk(children, path, result),
                ContentBlock::Figure { blocks, .. } | ContentBlock::Footnote { blocks, .. } => {
                    walk(blocks, path, result)
                }
                _ => {}
            }
            path.pop();
        }
    }
    let mut result = Vec::new();
    walk(blocks, &mut Vec::new(), &mut result);
    result
}

/// Parse XHTML content into structured content blocks.
///
/// - `xhtml`: raw XHTML bytes
/// - `chapter_href`: the zip path of this chapter (e.g. `"OEBPS/Text/ch1.xhtml"`),
///   used to resolve relative image paths
/// - `stylesheet`: CSS stylesheet for class-based styling
/// - `resolve_image`: callback that takes a resolved zip path and returns
///   `(data, media_type)` or `None` if the resource can't be found
pub fn parse_xhtml<F>(
    xhtml: &[u8],
    chapter_href: &str,
    stylesheet: &StyleSheet,
    resolve_image: &mut F,
) -> Vec<ContentBlock>
where
    F: FnMut(&str) -> Option<(Vec<u8>, String)>,
{
    run_parser(
        xhtml,
        Some(chapter_href),
        stylesheet,
        resolve_image,
        false,
        false,
    )
    .0
}

/// Parse HTML while leaving image locations unchanged for the host to resolve.
pub fn parse_html_with_image_resolver<F>(html: &[u8], resolve_image: &mut F) -> Vec<ContentBlock>
where
    F: FnMut(&str) -> Option<(Vec<u8>, String)>,
{
    run_parser(
        html,
        None,
        &StyleSheet::empty(),
        resolve_image,
        false,
        false,
    )
    .0
}

/// Parse Markdown HTML with scalar provenance for position migration.
pub fn parse_markdown_html_with_origins<F>(
    html: &[u8],
    resolve_image: &mut F,
) -> (Vec<ContentBlock>, Vec<(Vec<usize>, usize)>)
where
    F: FnMut(&str) -> Option<(Vec<u8>, String)>,
{
    let (blocks, _, origins) =
        run_parser(html, None, &StyleSheet::empty(), resolve_image, false, true);
    (blocks, origins)
}

/// Parse Markdown-generated HTML using the legacy block-image representation.
/// This is intended for migrating positions saved before inline images.
pub fn parse_legacy_markdown_html<F>(html: &[u8], resolve_image: &mut F) -> Vec<ContentBlock>
where
    F: FnMut(&str) -> Option<(Vec<u8>, String)>,
{
    run_parser(html, None, &StyleSheet::empty(), resolve_image, true, false).0
}

/// Parse legacy Markdown HTML and retain paths to image occurrences before resolution.
pub fn parse_legacy_markdown_html_with_image_origins<F>(
    html: &[u8],
    resolve_image: &mut F,
) -> (Vec<ContentBlock>, Vec<(Vec<usize>, usize)>)
where
    F: FnMut(&str) -> Option<(Vec<u8>, String)>,
{
    let (blocks, _, origins) =
        run_parser(html, None, &StyleSheet::empty(), resolve_image, true, true);
    (blocks, origins)
}

/// Like [`parse_xhtml`] but also returns a parallel vector of DOM node paths,
/// one per top-level block.
///
/// Each path is a slice of 0-based element-child indices starting from within
/// the `<html>` element (i.e. the first entry is the index of `<body>` among
/// `<html>`'s element children, typically `1`).  This encodes the same
/// information as the within-document part of an EPUB CFI after the `!`.
pub fn parse_xhtml_with_paths<F>(
    xhtml: &[u8],
    chapter_href: &str,
    stylesheet: &StyleSheet,
    resolve_image: &mut F,
) -> (Vec<ContentBlock>, Vec<Vec<u32>>)
where
    F: FnMut(&str) -> Option<(Vec<u8>, String)>,
{
    let (blocks, paths, _) = run_parser(
        xhtml,
        Some(chapter_href),
        stylesheet,
        resolve_image,
        false,
        false,
    );
    (blocks, paths)
}

/// Resolve embedded image references in SVG content by converting xlink:href to data URIs.
/// This allows SVG with embedded images to render properly when the SVG renderer doesn't
/// have access to the EPUB's resource resolution system.
pub fn resolve_svg_images<F>(svg_content: &str, chapter_href: &str, resolve_image: &mut F) -> String
where
    F: FnMut(&str) -> Option<(Vec<u8>, String)>,
{
    use regex::Regex;

    // Simple regex-based approach to find and replace xlink:href attributes
    let re = Regex::new(r#"<image([^>]*?)\s+xlink:href="([^"]*)"([^>]*?)>"#).unwrap();

    let result = re.replace_all(svg_content, |caps: &regex::Captures| {
        let before_href = &caps[1];
        let href = &caps[2];
        let after_href = &caps[3];

        // Resolve the href against the chapter's directory (handles all relative
        // forms: "file.jpg", "./file.jpg", "../dir/file.jpg", data: URIs, etc.)
        let resolved_path = resolve_href(base_dir(chapter_href), href);

        // Resolve the image reference
        if let Some((image_data, media_type)) = resolve_image(&resolved_path) {
            // Convert to data URI
            use base64::Engine;
            let base64_data = base64::engine::general_purpose::STANDARD.encode(&image_data);
            let data_uri = format!("data:{};base64,{}", media_type, base64_data);

            format!(
                r#"<image{} xlink:href="{}"{}>"#,
                before_href, data_uri, after_href
            )
        } else {
            // Keep original if resolution fails
            format!(
                r#"<image{} xlink:href="{}"{}>"#,
                before_href, href, after_href
            )
        }
    });

    result.to_string()
}

/// Decode the pixel dimensions of a raster image from raw bytes without full decoding.
/// Returns `(0, 0)` if the format is unsupported or the data is corrupt.
fn decode_image_dimensions(data: &[u8]) -> (u32, u32) {
    image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok())
        .unwrap_or((0, 0))
}

/// Extract intrinsic SVG dimensions, falling back to its viewBox.
fn svg_image_dimensions(data: &[u8]) -> (u32, u32) {
    use quick_xml::events::Event;
    fn dimension(value: &str) -> Option<u32> {
        let value = value.trim();
        let (number, scale) = [
            ("px", 1.0),
            ("in", 96.0),
            ("cm", 96.0 / 2.54),
            ("mm", 96.0 / 25.4),
            ("pt", 96.0 / 72.0),
            ("pc", 16.0),
            ("q", 96.0 / 101.6),
        ]
        .into_iter()
        .find_map(|(unit, scale)| value.strip_suffix(unit).map(|number| (number, scale)))
        .unwrap_or((value, 1.0));
        let pixels = number.trim().parse::<f32>().ok()? * scale;
        (pixels.is_finite() && pixels > 0.0).then(|| pixels.round().max(1.0) as u32)
    }
    let mut reader = quick_xml::Reader::from_reader(data);
    loop {
        match reader.read_event() {
            Ok(Event::Start(element) | Event::Empty(element))
                if element.local_name().as_ref() == "svg" =>
            {
                let mut width = None;
                let mut height = None;
                let mut viewbox = None;
                for attr in element.attributes().flatten() {
                    let value = attr.value;
                    match attr.key.as_ref() {
                        "width" => width = dimension(&value),
                        "height" => height = dimension(&value),
                        "viewBox" => {
                            let values: Vec<f32> = value
                                .split(|c: char| c.is_ascii_whitespace() || c == ',')
                                .filter(|v| !v.is_empty())
                                .filter_map(|v| v.parse().ok())
                                .collect();
                            if values.len() == 4
                                && values[2].is_finite()
                                && values[3].is_finite()
                                && values[2] > 0.0
                                && values[3] > 0.0
                            {
                                viewbox = Some((values[2], values[3]));
                            }
                        }
                        _ => {}
                    }
                }
                return match (width, height, viewbox) {
                    (Some(w), Some(h), _) => (w, h),
                    (Some(w), None, Some((vw, vh))) => (
                        w,
                        ((w as f64 * f64::from(vh) / f64::from(vw)).round() as u32).max(1),
                    ),
                    (None, Some(h), Some((vw, vh))) => (
                        ((h as f64 * f64::from(vw) / f64::from(vh)).round() as u32).max(1),
                        h,
                    ),
                    (None, None, Some((w, h))) => {
                        ((w.round() as u32).max(1), (h.round() as u32).max(1))
                    }
                    (width, height, None) => (width.unwrap_or(300), height.unwrap_or(150)),
                };
            }
            Ok(Event::Eof) | Err(_) => return (0, 0),
            _ => {}
        }
    }
}

/// Search an SVG source string for a `viewBox` attribute and return the width/height ratio.
pub fn parse_viewbox_aspect_ratio(svg: &str) -> Option<f32> {
    let idx = svg.find("viewBox")?;
    let rest = svg[idx + "viewBox".len()..]
        .trim_start()
        .strip_prefix('=')?;
    let rest = rest.trim_start();
    let vb = if let Some(s) = rest.strip_prefix('"') {
        s.split('"').next()?
    } else {
        let s = rest.strip_prefix('\'')?;
        s.split('\'').next()?
    };
    util::parse_viewbox_str(vb)
}

/// Build a fallback `ContentBlock` for an unresolvable image.
/// Non-empty `alt` → paragraph with bracketed text; empty → `HorizontalRule` (will be filtered).
fn alt_text_fallback(alt: &str) -> ContentBlock {
    if !alt.is_empty() {
        let alt_text = format!("[{alt}]");
        ContentBlock::Paragraph {
            spans: vec![TextSpan {
                origins: Vec::new(),
                image: None,
                text: alt_text.clone(),
                style: InlineStyle::default(),
                link: None,
                color: None,
                font_size_em: None,
            }],
            text: alt_text,
            style: BlockStyle::default(),
        }
    } else {
        ContentBlock::HorizontalRule
    }
}

/// Walk the block tree and resolve placeholder Image blocks.
fn resolve_images<F>(
    blocks: &mut [ContentBlock],
    pending: &[(usize, PendingImage)],
    resolve_image: &mut F,
) where
    F: FnMut(&str) -> Option<(Vec<u8>, String)>,
{
    fn resolve_spans<F>(
        spans: &mut [TextSpan],
        pending: &[(usize, PendingImage)],
        resolve_image: &mut F,
    ) where
        F: FnMut(&str) -> Option<(Vec<u8>, String)>,
    {
        for span in spans {
            if let Some(image) = &mut span.image
                && let Some((_, pending)) = pending.iter().find(|(id, _)| *id == image.id)
                && let Some((data, media_type)) = resolve_image(&pending.resolved_path)
            {
                (image.natural_width, image.natural_height) = if media_type == "image/svg+xml" {
                    svg_image_dimensions(&data)
                } else {
                    decode_image_dimensions(&data)
                };
                image.data = Some(data.into());
                image.media_type = Some(media_type);
            }
        }
    }
    for block in blocks.iter_mut() {
        // A paragraph containing only an image remains a block image, retaining
        // the existing reader behavior for standalone Markdown images.
        if let ContentBlock::Paragraph { spans, .. } = &*block
            && spans.len() == 1
            && let Some(image) = &spans[0].image
            && let Some((_, pending_image)) = pending.iter().find(|(id, _)| *id == image.id)
        {
            let alt = format!("\0{}", image.id);
            let media_type =
                crate::content::resolve::guess_media_type(&pending_image.resolved_path);
            let image_block = if media_type == "image/svg+xml" {
                ContentBlock::Svg {
                    alt,
                    content: String::new(),
                    style: BlockStyle::default(),
                    aspect_ratio: None,
                }
            } else {
                ContentBlock::Image {
                    alt,
                    data: Vec::new(),
                    media_type,
                    natural_width: 0,
                    natural_height: 0,
                }
            };
            *block = if let Some(href) = &spans[0].link {
                ContentBlock::LinkedImage {
                    href: href.clone(),
                    image: Box::new(image_block),
                }
            } else {
                image_block
            };
        }
        match block {
            ContentBlock::Paragraph { spans, .. }
            | ContentBlock::Heading { spans, .. }
            | ContentBlock::Preformatted { spans, .. } => {
                resolve_spans(spans, pending, resolve_image)
            }
            ContentBlock::UnorderedList { items } | ContentBlock::OrderedList { items, .. } => {
                for item in items {
                    resolve_spans(&mut item.spans, pending, resolve_image);
                }
            }
            ContentBlock::Table { rows } => {
                for cell in rows.iter_mut().flatten() {
                    resolve_spans(&mut cell.spans, pending, resolve_image);
                }
            }
            ContentBlock::Image {
                alt,
                data,
                media_type,
                natural_width,
                natural_height,
            } if data.is_empty() => {
                // This is a placeholder — find matching pending image
                if let Some((_, img)) = pending.iter().find(|(id, _)| *alt == format!("\0{id}")) {
                    *alt = img.alt.clone();
                    if let Some((resolved_data, resolved_mt)) = resolve_image(&img.resolved_path) {
                        if resolved_mt == "image/svg+xml" {
                            let svg = String::from_utf8_lossy(&resolved_data).into_owned();
                            *block = ContentBlock::Svg {
                                alt: img.alt.clone(),
                                aspect_ratio: parse_viewbox_aspect_ratio(&svg),
                                content: svg,
                                style: BlockStyle::default(),
                            };
                            continue;
                        }
                        (*natural_width, *natural_height) = decode_image_dimensions(&resolved_data);
                        *data = resolved_data;
                        *media_type = resolved_mt;
                    } else {
                        *block = alt_text_fallback(alt);
                    }
                }
            }
            ContentBlock::Svg {
                alt,
                content,
                aspect_ratio,
                ..
            } if content.is_empty() => {
                // This is a placeholder SVG from img tag - find matching pending image
                if let Some((_, img)) = pending.iter().find(|(id, _)| *alt == format!("\0{id}")) {
                    *alt = img.alt.clone();
                    if let Some((resolved_data, resolved_mt)) = resolve_image(&img.resolved_path) {
                        if resolved_mt == "image/svg+xml" {
                            let svg_str = String::from_utf8_lossy(&resolved_data).into_owned();
                            *aspect_ratio = parse_viewbox_aspect_ratio(&svg_str);
                            *content = svg_str;
                        } else {
                            let (natural_width, natural_height) =
                                decode_image_dimensions(&resolved_data);
                            *block = ContentBlock::Image {
                                alt: img.alt.clone(),
                                data: resolved_data,
                                media_type: resolved_mt,
                                natural_width,
                                natural_height,
                            };
                        }
                    } else {
                        *block = alt_text_fallback(alt);
                    }
                }
            }
            ContentBlock::BlockQuote { children } => {
                resolve_images(children, pending, resolve_image);
            }
            ContentBlock::LinkedImage { image, .. } => {
                resolve_images(std::slice::from_mut(image.as_mut()), pending, resolve_image);
            }
            ContentBlock::Figure {
                blocks, caption, ..
            } => {
                resolve_spans(caption, pending, resolve_image);
                resolve_images(blocks, pending, resolve_image);
            }
            ContentBlock::Footnote { blocks, .. } => {
                resolve_images(blocks, pending, resolve_image);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use assert4rs::Assert;

    use super::util::normalize_html_whitespace;
    use super::util::parse_css_color;
    use super::util::parse_css_length_as_em;
    use super::util::parse_inline_style;
    use super::*;
    use crate::TextAlign;

    #[test]
    fn html_images_remain_inline_in_all_text_containers() {
        let html = br#"<h2>Before <img src='one' alt='first'> after</h2><p>A <a href='/target'><span><img src='two' alt='second'></span></a> B</p><ul><li>List <img src='one' alt='third'> end</li></ul><table><tr><td>Cell <img src='missing' alt='fourth'> end</td></tr></table>"#;
        let blocks = parse_html_with_image_resolver(html, &mut |src| {
            (src != "missing").then(|| (src.as_bytes().to_vec(), "image/png".into()))
        });
        let spans = match &blocks[0] {
            ContentBlock::Heading { spans, .. } => spans,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            spans.iter().map(|s| s.text.as_str()).collect::<String>(),
            "Before \u{fffc} after"
        );
        assert_eq!(spans[1].image.as_ref().unwrap().id, 0);
        let spans = match &blocks[1] {
            ContentBlock::Paragraph { spans, .. } => spans,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            spans.iter().map(|s| s.text.as_str()).collect::<String>(),
            "A \u{fffc} B"
        );
        assert_eq!(spans[1].link.as_deref(), Some("/target"));
        assert_eq!(
            spans[1].image.as_ref().unwrap().data.as_deref(),
            Some(b"two".as_slice())
        );
        let cloned = spans[1].clone();
        assert!(std::sync::Arc::ptr_eq(
            spans[1].image.as_ref().unwrap().data.as_ref().unwrap(),
            cloned.image.as_ref().unwrap().data.as_ref().unwrap(),
        ));
        let items = match &blocks[2] {
            ContentBlock::UnorderedList { items } => items,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            items[0]
                .spans
                .iter()
                .find_map(|s| s.image.as_ref())
                .unwrap()
                .id,
            2
        );
        let rows = match &blocks[3] {
            ContentBlock::Table { rows } => rows,
            other => panic!("{other:?}"),
        };
        let image = rows[0][0]
            .spans
            .iter()
            .find_map(|s| s.image.as_ref())
            .unwrap();
        assert_eq!(
            (image.id, image.alt.as_str(), image.data.as_ref()),
            (3, "fourth", None)
        );
    }

    #[test]
    fn svg_dimensions_and_footnote_images_preserve_image_span() {
        assert_eq!(
            svg_image_dimensions(br#"<svg width="120px" viewBox="0 0 30 10"/>"#),
            (120, 40)
        );
        assert_eq!(
            svg_image_dimensions(br#"<svg viewBox="0,0,30,10"/>"#),
            (30, 10)
        );
        assert_eq!(
            svg_image_dimensions(br#"<svg width="1in" height="25.4mm"/>"#),
            (96, 96)
        );
        assert_eq!(svg_image_dimensions(br#"<svg/>"#), (300, 150));
        assert_eq!(
            svg_image_dimensions(br#"<svg width="100" viewBox="0 0 .5 1"/>"#),
            (100, 200)
        );
        let blocks = parse_html_with_image_resolver(br##"<p>X <a href="#user-content-fn-1"><img src="i.svg" alt="note"></a> Y</p><figure><figcaption>Caption <img src="i.svg" alt="icon"></figcaption></figure>"##, &mut |_| Some((br#"<svg viewBox="0 0 30 10"/>"#.to_vec(), "image/svg+xml".into())));
        let ContentBlock::Paragraph { spans, .. } = &blocks[0] else {
            panic!("{:?}", blocks[0])
        };
        let span = spans.iter().find(|s| s.image.is_some()).unwrap();
        assert_eq!(span.text, "\u{fffc}");
        assert_eq!(
            (
                span.image.as_ref().unwrap().natural_width,
                span.image.as_ref().unwrap().natural_height
            ),
            (30, 10)
        );
        let figure = blocks
            .iter()
            .find_map(|block| {
                if let ContentBlock::Figure { caption, .. } = block {
                    Some(caption)
                } else {
                    None
                }
            })
            .unwrap();
        assert!(
            figure
                .iter()
                .find_map(|span| span.image.as_ref())
                .unwrap()
                .data
                .is_some()
        );
    }

    fn parse(html: &str) -> Vec<ContentBlock> {
        parse_xhtml(
            html.as_bytes(),
            "OEBPS/Text/ch1.xhtml",
            &StyleSheet::empty(),
            &mut |_| None,
        )
    }

    fn parse_with_paths(html: &str) -> (Vec<ContentBlock>, Vec<Vec<u32>>) {
        parse_xhtml_with_paths(
            html.as_bytes(),
            "OEBPS/Text/ch1.xhtml",
            &StyleSheet::empty(),
            &mut |_| None,
        )
    }

    #[test]
    fn split_nested_lists_keep_distinct_paths() {
        let (blocks, paths) = parse_with_paths(
            "<html><body><ol><li>one<ul><li>nested</li></ul></li><li>two</li></ol></body></html>",
        );
        assert_eq!(blocks.len(), 3);
        assert!(paths.iter().all(|path| !path.is_empty()));
        assert_ne!(paths[0], paths[1]);
        assert_ne!(paths[1], paths[2]);
        assert_ne!(paths[0], paths[2]);
        assert_eq!(
            paths[0],
            vec![0, 0],
            "the first segment keeps the original list path"
        );
        assert_eq!(paths[1], vec![0, 0, 0, 0]);
        assert_eq!(paths[2], vec![0, 0, 1]);
    }

    // ── Node-path / CFI tests ─────────────────────────────────────────────────

    /// `<head>` must be counted as an element child of `<html>` so that `<body>`
    /// receives child index 1 (CFI step 4), matching epub.js's DOM-based CFI.
    #[test]
    fn head_counted_so_body_gets_index_1() {
        let (_blocks, paths) = parse_with_paths(
            "<html><head><title>T</title></head><body><p>A</p><p>B</p></body></html>",
        );
        // body is html's 2nd element child (index 1); first paragraph is body's 1st (index 0)
        Assert::that(&_blocks).has_length(2);
        assert_eq!(paths[0], vec![1, 0], "first paragraph: body=1, p=0");
        assert_eq!(paths[1], vec![1, 1], "second paragraph: body=1, p=1");
    }

    /// `<br>` and `<hr>` must be counted so siblings get correct indices.
    #[test]
    fn void_elements_counted_as_siblings() {
        // body has: <p>(0), <hr/>(1), <p>(2)
        let (_blocks, paths) = parse_with_paths(
            "<html><head></head><body><p>first</p><hr/><p>second</p></body></html>",
        );
        let para_paths: Vec<_> = paths.iter().filter(|p| !p.is_empty()).collect();
        // First <p>: body(1), p(0) → step 4/2
        // Second <p>: body(1), p(2) → step 4/6  (hr at index 1 is counted)
        assert!(
            para_paths.iter().any(|p| **p == vec![1u32, 0]),
            "first p at index 0"
        );
        assert!(
            para_paths.iter().any(|p| **p == vec![1u32, 2]),
            "second p at index 2 (hr counted)"
        );
    }

    /// paths vector must stay in sync with blocks vector (same length).
    #[test]
    fn paths_length_matches_blocks() {
        let (blocks, paths) = parse_with_paths(
            "<html><head></head><body>\
             <p>text</p><hr/><p>more</p>\
             </body></html>",
        );
        assert_eq!(
            blocks.len(),
            paths.len(),
            "paths and blocks must have equal length"
        );
    }

    #[test]
    fn parses_paragraph() {
        let blocks = parse("<html><body><p>Hello world</p></body></html>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, spans, .. } => {
                Assert::that(text).is("Hello world");
                Assert::that(spans).has_length(1);
                Assert::that(spans[0].text.clone()).is("Hello world");
                Assert::that(spans[0].style.clone()).is(InlineStyle::default());
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn parses_headings() {
        let blocks = parse("<h1>Title</h1><h2>Subtitle</h2><h3>Section</h3>");
        Assert::that(&blocks).has_length(3);
        match &blocks[0] {
            ContentBlock::Heading { level: 1, text, .. } => Assert::that(text).is("Title"),
            other => panic!("expected Heading h1, got {other:?}"),
        };
        match &blocks[1] {
            ContentBlock::Heading { level: 2, text, .. } => Assert::that(text).is("Subtitle"),
            other => panic!("expected Heading h2, got {other:?}"),
        };
        match &blocks[2] {
            ContentBlock::Heading { level: 3, text, .. } => Assert::that(text).is("Section"),
            other => panic!("expected Heading h3, got {other:?}"),
        };
    }

    #[test]
    fn skips_empty_paragraphs() {
        let blocks = parse("<p></p><p>  </p><p>content</p>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, .. } => Assert::that(text).is("content"),
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn condense_white_space() {
        let blocks = parse("<p></p><p>  </p><p>content</p>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, .. } => Assert::that(text).is("content"),
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn parses_unordered_list() {
        let blocks = parse("<ul><li>one</li><li>two</li><li>three</li></ul>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::UnorderedList { items } => {
                let texts: Vec<&str> = items.iter().map(|i| i.text.as_str()).collect();
                Assert::that(texts).is_eq_to(vec!["one", "two", "three"]);
            }
            other => panic!("expected UnorderedList, got {other:?}"),
        };
    }

    #[test]
    fn parses_ordered_list() {
        let blocks = parse("<ol start=\"5\"><li>a</li><li>b</li></ol>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::OrderedList { start, items } => {
                Assert::that(*start).is(5);
                Assert::that(items).has_length(2);
                Assert::that(items[0].text.clone()).is("a");
            }
            other => panic!("expected OrderedList, got {other:?}"),
        };
    }

    #[test]
    fn parses_blockquote() {
        let blocks = parse("<blockquote><p>Quoted text</p></blockquote>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::BlockQuote { children } => {
                Assert::that(children).has_length(1);
                match &children[0] {
                    ContentBlock::Paragraph { text, .. } => Assert::that(text).is("Quoted text"),
                    other => panic!("expected Paragraph inside blockquote, got {other:?}"),
                };
            }
            other => panic!("expected BlockQuote, got {other:?}"),
        };
    }

    #[test]
    fn parses_preformatted() {
        let blocks = parse("<pre>  code here\n  indented</pre>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Preformatted { text, .. } => {
                assert!(
                    text.starts_with("  code here"),
                    "leading whitespace must be preserved: {text:?}"
                );
                assert!(text.contains("\n  indented"));
            }
            other => panic!("expected Preformatted, got {other:?}"),
        };
    }

    #[test]
    fn parses_horizontal_rule() {
        let blocks = parse("<p>before</p><hr/><p>after</p>");
        Assert::that(&blocks).has_length(3);
        assert!(matches!(blocks[1], ContentBlock::HorizontalRule));
    }

    #[test]
    fn inline_bold_produces_styled_spans() {
        let blocks = parse("<p>This is <strong>bold</strong> text</p>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, spans, .. } => {
                Assert::that(text).is("This is bold text");
                let got: Vec<(&str, bool)> = spans
                    .iter()
                    .map(|s| (s.text.as_str(), s.style.bold))
                    .collect();
                Assert::that(got).is_eq_to(vec![
                    ("This is ", false),
                    ("bold", true),
                    (" text", false),
                ]);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn inline_italic_produces_styled_spans() {
        let blocks = parse("<p>This is <em>italic</em> text</p>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, spans, .. } => {
                Assert::that(text).is("This is italic text");
                assert!(spans[1].style.italic);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn nested_bold_italic_produces_combined_style() {
        let blocks = parse("<p><strong><em>bold italic</em></strong></p>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, spans, .. } => {
                Assert::that(text).is("bold italic");
                Assert::that(spans).has_length(1);
                assert!(spans[0].style.bold);
                assert!(spans[0].style.italic);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn underline_and_strikethrough() {
        let blocks = parse("<p><u>underlined</u> and <del>deleted</del></p>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { spans, .. } => {
                assert!(spans[0].style.underline);
                assert!(spans[2].style.strikethrough);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn inline_styling_in_list_items() {
        let blocks = parse("<ul><li>normal <strong>bold</strong> text</li></ul>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::UnorderedList { items } => {
                Assert::that(items).has_length(1);
                Assert::that(items[0].text.clone()).is("normal bold text");
                Assert::that(&items[0].spans).has_length(3);
                assert!(items[0].spans[1].style.bold);
            }
            other => panic!("expected UnorderedList, got {other:?}"),
        };
    }

    #[test]
    fn transparent_containers_promote_children() {
        let blocks = parse("<div><p>inside div</p></div><section><p>inside section</p></section>");
        Assert::that(&blocks).has_length(2);
        match &blocks[0] {
            ContentBlock::Paragraph { text, .. } => Assert::that(text).is("inside div"),
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn styled_div_direct_text_emits_styled_paragraph() {
        let blocks = parse_with_css(
            r#"<div class="part">Part One</div>"#,
            "div.part { text-align: center; font-size: 0.7em; }",
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, style, .. } => {
                Assert::that(text).is("Part One");
                Assert::that(style.text_align.clone()).is_some(TextAlign::Center);
                Assert::that(style.font_size_em).is_some(0.7);
            }
            other => panic!("expected styled Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn unstyled_div_direct_text_promotes_without_style() {
        let blocks = parse("<div>plain text</div>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, style, .. } => {
                Assert::that(text).is("plain text");
                Assert::that(style.clone()).is(BlockStyle::default());
            }
            other => panic!("expected plain Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn styled_div_with_block_children_promotes_children() {
        // Div with block-level children: children promoted (style not applied)
        let blocks = parse_with_css(
            r#"<div class="part"><p>Inner paragraph</p></div>"#,
            "div.part { text-align: center; }",
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, .. } => Assert::that(text).is("Inner paragraph"),
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn image_with_resolver() {
        let png_data = vec![0x89, 0x50, 0x4E, 0x47];
        let data_clone = png_data.clone();
        let blocks = parse_xhtml(
            b"<img src=\"../Images/cover.png\" alt=\"Cover\"/>",
            "OEBPS/Text/ch1.xhtml",
            &StyleSheet::empty(),
            &mut move |path| {
                if path == "OEBPS/Images/cover.png" {
                    Some((data_clone.clone(), "image/png".to_string()))
                } else {
                    None
                }
            },
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Image {
                alt,
                data,
                media_type,
                ..
            } => {
                Assert::that(alt).is("Cover");
                Assert::that(data).is(&png_data);
                Assert::that(media_type).is("image/png");
            }
            other => panic!("expected Image, got {other:?}"),
        };
    }

    #[test]
    fn image_fallback_to_alt_text() {
        let blocks = parse("<img src=\"missing.png\" alt=\"A picture\"/>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, .. } => Assert::that(text).is("[A picture]"),
            other => panic!("expected fallback Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn skips_head_and_script() {
        let blocks = parse(
            "<html><head><title>Skip</title><style>body{}</style></head><body><p>Keep</p><script>alert(1)</script></body></html>",
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, .. } => Assert::that(text).is("Keep"),
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn head_with_void_elements_does_not_swallow_body() {
        let blocks = parse(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml">
<head>
  <meta charset="UTF-8"/>
  <title>Test</title>
  <link rel="stylesheet" href="style.css"/>
</head>
<body>
  <h1>Chapter One</h1>
  <p>Body text here.</p>
</body>
</html>"#,
        );
        assert!(
            blocks.len() >= 2,
            "expected at least 2 blocks, got {}: {blocks:?}",
            blocks.len()
        );
        match &blocks[0] {
            ContentBlock::Heading { level: 1, text, .. } => Assert::that(text).is("Chapter One"),
            other => panic!("expected Heading h1, got {other:?}"),
        };
        match &blocks[1] {
            ContentBlock::Paragraph { text, .. } => Assert::that(text).is("Body text here."),
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn br_inserts_newline() {
        let blocks = parse("<p>line one<br/>line two</p>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, .. } => {
                assert!(text.contains("line one"));
                assert!(text.contains("line two"));
                assert!(text.contains('\n'));
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn link_text_not_duplicated() {
        // Regression: <a> was transparent — its text must appear exactly once.
        let blocks = parse("<p>Click <a href=\"ch2.xhtml\">here</a> for more.</p>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, spans, .. } => {
                Assert::that(text).is("Click here for more.");
                let here_count = spans.iter().filter(|s| s.text.contains("here")).count();
                assert_eq!(here_count, 1, "link text duplicated in spans: {spans:?}");
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn link_href_captured_on_span() {
        let blocks = parse("<p>Go to <a href=\"ch2.xhtml\">chapter two</a>.</p>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { spans, .. } => {
                let linked: Vec<_> = spans.iter().filter(|s| s.link.is_some()).collect();
                Assert::that(&linked).has_length(1);
                Assert::that(linked[0].text.clone()).is("chapter two");
                Assert::that(linked[0].link.as_deref()).is_some("ch2.xhtml");
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn link_with_styled_content_not_duplicated() {
        // Link containing bold text must not duplicate either the bold span or the plain text.
        let blocks = parse("<p>See <a href=\"ch2.xhtml\"><strong>bold link</strong></a> here.</p>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, spans, .. } => {
                Assert::that(text).is("See bold link here.");
                let bold_link_count = spans
                    .iter()
                    .filter(|s| s.text.contains("bold link"))
                    .count();
                assert_eq!(bold_link_count, 1, "bold link text duplicated: {spans:?}");
                // The bold span must also carry the link
                let bold_span = spans.iter().find(|s| s.text.contains("bold link")).unwrap();
                assert!(bold_span.style.bold);
                Assert::that(bold_span.link.as_deref()).is_some("ch2.xhtml");
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn plain_spans_have_no_link() {
        let blocks = parse("<p>No links here.</p>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { spans, .. } => {
                assert!(spans.iter().all(|s| s.link.is_none()));
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn parses_simple_table() {
        let blocks = parse(
            "<table>\
               <thead><tr><th>Name</th><th>Value</th></tr></thead>\
               <tbody><tr><td>Foo</td><td>42</td></tr></tbody>\
             </table>",
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Table { rows } => {
                Assert::that(rows).has_length(2);
                Assert::that(&rows[0]).has_length(2);
                assert!(rows[0][0].is_header);
                Assert::that(rows[0][0].text.clone()).is("Name");
                assert!(rows[0][1].is_header);
                Assert::that(rows[0][1].text.clone()).is("Value");
                assert!(!rows[1][0].is_header);
                Assert::that(rows[1][0].text.clone()).is("Foo");
                assert!(!rows[1][1].is_header);
                Assert::that(rows[1][1].text.clone()).is("42");
            }
            other => panic!("expected Table, got {other:?}"),
        };
    }

    #[test]
    fn parses_table_without_thead() {
        let blocks =
            parse("<table><tr><td>A</td><td>B</td></tr><tr><td>C</td><td>D</td></tr></table>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Table { rows } => {
                Assert::that(rows).has_length(2);
                Assert::that(rows[0][0].text.clone()).is("A");
                Assert::that(rows[0][1].text.clone()).is("B");
                Assert::that(rows[1][0].text.clone()).is("C");
            }
            other => panic!("expected Table, got {other:?}"),
        };
    }

    #[test]
    fn table_cell_with_inline_styles() {
        let blocks = parse("<table><tr><td>plain</td><td><strong>bold</strong></td></tr></table>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Table { rows } => {
                Assert::that(&rows[0]).has_length(2);
                Assert::that(rows[0][0].text.clone()).is("plain");
                Assert::that(rows[0][1].text.clone()).is("bold");
                Assert::that(&rows[0][1].spans).has_length(1);
                assert!(rows[0][1].spans[0].style.bold);
            }
            other => panic!("expected Table, got {other:?}"),
        };
    }

    #[test]
    fn table_cell_with_paragraph_child() {
        // <p> inside <td> — content should be extracted from children
        let blocks = parse("<table><tr><td><p>Cell content</p></td></tr></table>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Table { rows } => {
                Assert::that(&rows[0]).has_length(1);
                Assert::that(rows[0][0].text.clone()).is("Cell content");
            }
            other => panic!("expected Table, got {other:?}"),
        };
    }

    #[test]
    fn epub3_aside_footnote() {
        let blocks = parse(
            r##"<p>Text<sup><a href="#fn1">1</a></sup>.</p>
               <aside epub:type="footnote" id="fn1"><p>Footnote text.</p></aside>"##,
        );
        // Should have a Paragraph and a Footnote
        Assert::that(&blocks).has_length(2);
        match &blocks[1] {
            ContentBlock::Footnote { id, blocks } => {
                Assert::that(id).is("fn1");
                Assert::that(blocks).has_length(1);
                match &blocks[0] {
                    ContentBlock::Paragraph { text, .. } => Assert::that(text).is("Footnote text."),
                    other => panic!("expected Paragraph inside Footnote, got {other:?}"),
                };
            }
            other => panic!("expected Footnote, got {other:?}"),
        };
    }

    #[test]
    fn pandoc_footnotes_section() {
        // Pandoc-style: <section class="footnotes"><ol><li id="fn1">…</li></ol></section>
        let blocks = parse(
            r##"<p>Text<a href="#fn1"><sup>1</sup></a>.</p>
               <section class="footnotes" role="doc-endnotes">
                 <ol>
                   <li id="fn1"><p>First note.</p></li>
                   <li id="fn2"><p>Second note.</p></li>
                 </ol>
               </section>"##,
        );
        let footnotes: Vec<_> = blocks
            .iter()
            .filter(|b| matches!(b, ContentBlock::Footnote { .. }))
            .collect();
        Assert::that(&footnotes).has_length(2);
        match &footnotes[0] {
            ContentBlock::Footnote { id, blocks } => {
                Assert::that(id).is("fn1");
                match &blocks[0] {
                    ContentBlock::Paragraph { text, .. } => Assert::that(text).is("First note."),
                    other => panic!("expected Paragraph, got {other:?}"),
                };
            }
            other => panic!("expected Footnote, got {other:?}"),
        };
        match &footnotes[1] {
            ContentBlock::Footnote { id, .. } => Assert::that(id).is("fn2"),
            other => panic!("expected Footnote, got {other:?}"),
        };
    }

    #[test]
    fn aside_without_footnote_type_is_transparent() {
        // A plain <aside> with no epub:type should promote its children normally
        let blocks = parse("<aside><p>Side content</p></aside>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, .. } => Assert::that(text).is("Side content"),
            other => panic!("expected transparent aside → Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn fragment_only_link_does_not_create_footnote() {
        // A pure #anchor link in the text body should still render as a linked span
        let blocks = parse(r##"<p>See <a href="#fn1">note 1</a>.</p>"##);
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { spans, .. } => {
                let linked = spans.iter().find(|s| s.link.is_some()).unwrap();
                Assert::that(linked.link.as_deref()).is_some("#fn1");
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn inline_anchor_id_emits_anchor_before_paragraph() {
        // Pandoc-style: <a id="fnref1" href="#fn1"> — the id should become an
        // Anchor block before the containing paragraph so that the footnote's
        // back-reference link (href="#fnref1") can navigate to the call site.
        let blocks = parse(r##"<p>Text <a id="fnref1" href="#fn1">1</a> continues.</p>"##);
        // Expect: Anchor { id: "fnref1" }, Paragraph { ... }
        assert_eq!(
            blocks.len(),
            2,
            "expected Anchor + Paragraph, got {blocks:?}"
        );
        match &blocks[0] {
            ContentBlock::Anchor { id } => Assert::that(id).is("fnref1"),
            other => panic!("expected Anchor, got {other:?}"),
        };
        match &blocks[1] {
            ContentBlock::Paragraph { spans, .. } => {
                let linked = spans.iter().find(|s| s.link.is_some()).unwrap();
                Assert::that(linked.link.as_deref()).is_some("#fn1");
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn multiple_inline_anchor_ids_each_get_anchor_before_paragraph() {
        // Two references to the same footnote, each with a distinct id.
        let blocks = parse(
            r##"<p>First <a id="fnref1" href="#fn1">1</a>.</p>
                <p>Second <a id="fnref1-1" href="#fn1">1</a>.</p>"##,
        );
        // Expect: Anchor fnref1, Paragraph, Anchor fnref1-1, Paragraph
        assert_eq!(blocks.len(), 4, "got {blocks:?}");
        assert!(matches!(&blocks[0], ContentBlock::Anchor { id } if id == "fnref1"));
        assert!(matches!(&blocks[1], ContentBlock::Paragraph { .. }));
        assert!(matches!(&blocks[2], ContentBlock::Anchor { id } if id == "fnref1-1"));
        assert!(matches!(&blocks[3], ContentBlock::Paragraph { .. }));
    }

    #[test]
    fn self_closing_anchor_does_not_swallow_subsequent_siblings() {
        // XHTML self-closing named anchors like <a id="link1"/> must not leave
        // an unclosed entry on the stack. If they do, every subsequent sibling
        // element is silently consumed and lost (including </body>).
        let blocks = parse(r##"<p><a id="link1"/>First paragraph.</p><p>Second paragraph.</p>"##);
        let paragraphs: Vec<_> = blocks
            .iter()
            .filter(|b| matches!(b, ContentBlock::Paragraph { .. }))
            .collect();
        assert_eq!(
            paragraphs.len(),
            2,
            "both paragraphs must be present: {blocks:?}"
        );
    }

    // --- normalize_html_whitespace unit tests ---

    #[test]
    fn normalize_collapses_spaces() {
        Assert::that(normalize_html_whitespace("a  b   c", false)).is("a b c");
    }

    #[test]
    fn normalize_collapses_tabs_and_newlines() {
        Assert::that(normalize_html_whitespace("a\t\nb", false)).is("a b");
    }

    #[test]
    fn normalize_suppresses_leading_space_when_prev_ends_with_space() {
        Assert::that(normalize_html_whitespace(" world", true)).is("world");
    }

    #[test]
    fn normalize_keeps_leading_space_when_prev_does_not_end_with_space() {
        Assert::that(normalize_html_whitespace(" world", false)).is(" world");
    }

    // --- Integration-level whitespace tests ---

    #[test]
    fn inline_whitespace_collapsed_in_paragraph() {
        // Multi-line source like EPUB XML often has newlines and extra spaces
        let blocks = parse("<p>Hello\n  world</p>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, .. } => Assert::that(text).is("Hello world"),
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn whitespace_preserved_inside_pre() {
        let blocks = parse("<pre>line one\n  indented\nline three</pre>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Preformatted { text, .. } => {
                assert!(text.contains('\n'), "newlines must be kept in <pre>");
                assert!(
                    text.contains("  indented"),
                    "indentation must be kept in <pre>"
                );
            }
            other => panic!("expected Preformatted, got {other:?}"),
        };
    }

    #[test]
    fn pre_with_css_class_colors_applied() {
        // Pandoc syntax-highlighting: `code span.kw` rules should apply color to
        // `<span class="kw">` inside `<pre><code>`.
        use crate::content::stylesheet::parse_css;
        let css = "code span.kw { color: #007020; font-weight: bold; }
                   code span.co { color: #60a0b0; font-style: italic; }";
        let stylesheet = parse_css(css);
        let html = r#"<pre class="sourceCode"><code class="sourceCode rust"><span class="kw">fn</span> main() <span class="co">// comment</span></code></pre>"#;
        let blocks = parse_xhtml(
            html.as_bytes(),
            "OEBPS/Text/ch1.xhtml",
            &stylesheet,
            &mut |_| None,
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Preformatted { spans, .. } => {
                let kw = spans.iter().find(|s| s.text == "fn").expect("kw span");
                assert_eq!(kw.color, Some([0x00, 0x70, 0x20]), "keyword color");
                assert!(kw.style.bold, "keyword bold");
                let co = spans
                    .iter()
                    .find(|s| s.text == "// comment")
                    .expect("co span");
                assert_eq!(co.color, Some([0x60, 0xa0, 0xb0]), "comment color");
                assert!(co.style.italic, "comment italic");
            }
            other => panic!("expected Preformatted, got {other:?}"),
        };
    }

    #[test]
    fn pre_with_styled_spans_preserves_whitespace() {
        // <span> is a TRANSPARENT_TAG and goes through block-level handling.
        // Whitespace inside spans nested in <pre> must NOT be trimmed.
        let blocks = parse("<pre>  <span class=\"kw\">function</span> foo()</pre>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Preformatted { text, spans, .. } => {
                Assert::that(text).is("  function foo()");
                // Verify span ordering: whitespace before "function" is preserved
                assert!(spans.len() >= 2, "expected multiple spans, got {spans:?}");
                assert_eq!(spans[0].text, "  ", "leading whitespace span: {spans:?}");
                assert_eq!(spans[1].text, "function", "styled span: {spans:?}");
            }
            other => panic!("expected Preformatted, got {other:?}"),
        };
    }

    #[test]
    fn pre_with_code_child_preserves_indentation() {
        // <code> is an INLINE_STYLE_TAG (handled via the inline path).
        let blocks = parse("<pre>  <code>indented code</code>\n  <code>more</code></pre>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Preformatted { text, .. } => {
                assert!(
                    text.starts_with("  "),
                    "leading indentation must be preserved: {text:?}"
                );
                assert!(
                    text.contains("\n  more"),
                    "newline + indentation must be preserved: {text:?}"
                );
            }
            other => panic!("expected Preformatted, got {other:?}"),
        };
    }

    #[test]
    fn pre_with_multiple_styled_spans_preserves_whitespace() {
        // Multiple styled inline elements with significant whitespace between them.
        let blocks = parse("<pre>  <em>keyword</em> <strong>name</strong>(arg)</pre>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Preformatted { text, .. } => {
                Assert::that(text).is("  keyword name(arg)");
            }
            other => panic!("expected Preformatted, got {other:?}"),
        };
    }

    #[test]
    fn whitespace_between_inline_elements_normalised() {
        // Typical EPUB: "word <em>emphasis</em> word" with surrounding whitespace nodes
        let blocks = parse("<p>plain <em>italic</em> text</p>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, .. } => {
                // Must not have double spaces around the italic word
                assert!(!text.contains("  "), "double space found: {text:?}");
                Assert::that(text).is("plain italic text");
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    // --- parse_css_color unit tests ---

    #[test]
    fn css_color_hex6() {
        Assert::that(parse_css_color("#ff8800")).is_some([0xff, 0x88, 0x00]);
    }

    #[test]
    fn css_color_hex3() {
        Assert::that(parse_css_color("#f80")).is_some([0xff, 0x88, 0x00]);
    }

    #[test]
    fn css_color_rgb_fn() {
        Assert::that(parse_css_color("rgb(255, 136, 0)")).is_some([255, 136, 0]);
    }

    #[test]
    fn css_color_unknown_returns_none() {
        Assert::that(parse_css_color("red")).is(None);
    }

    // --- parse_css_length_as_em unit tests ---

    #[test]
    fn css_length_em() {
        Assert::that(parse_css_length_as_em("1.5em")).is_some(1.5);
    }

    #[test]
    fn css_length_px() {
        Assert::that(parse_css_length_as_em("32px")).is_some(2.0);
    }

    #[test]
    fn css_length_percent() {
        Assert::that(parse_css_length_as_em("200%")).is_some(2.0);
    }

    // --- parse_inline_style unit tests ---

    #[test]
    fn inline_style_text_align_justify() {
        for css in ["text-align: justify", "text-align: justify ! IMPORTANT"] {
            let inline = parse_inline_style(css);
            assert_eq!(inline.block.text_align, Some(TextAlign::Justify));
        }
    }

    #[test]
    fn inline_style_text_align_center() {
        let s = parse_inline_style("text-align: center");
        Assert::that(s.block.text_align).is_some(TextAlign::Center);
    }

    #[test]
    fn inline_style_text_align_right() {
        let s = parse_inline_style("text-align:right");
        Assert::that(s.block.text_align).is_some(TextAlign::Right);
    }

    #[test]
    fn inline_style_font_size_em() {
        let s = parse_inline_style("font-size: 2em");
        Assert::that(s.font_size_em).is_some(2.0);
    }

    #[test]
    fn inline_style_color_hex() {
        let s = parse_inline_style("color: #336699");
        Assert::that(s.color).is_some([0x33, 0x66, 0x99]);
    }

    #[test]
    fn inline_style_multiple_properties() {
        let s = parse_inline_style("text-align:center; font-size:1.2em; color:#ff0000");
        Assert::that(s.block.text_align).is_some(TextAlign::Center);
        Assert::that(s.font_size_em).is_some(1.2);
        Assert::that(s.color).is_some([255, 0, 0]);
    }

    #[test]
    fn inline_style_unknown_property_ignored() {
        let s = parse_inline_style("display:block; text-align:center");
        Assert::that(s.block.text_align).is_some(TextAlign::Center);
        Assert::that(s.font_size_em).is(None);
    }

    // --- Integration-level block style tests ---

    #[test]
    fn paragraph_style_text_align_center() {
        let blocks = parse(r#"<p style="text-align:center">Centered</p>"#);
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { style, .. } => {
                Assert::that(style.text_align.clone()).is_some(TextAlign::Center);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn heading_style_font_size() {
        let blocks = parse(r#"<h1 style="font-size:2em">Title</h1>"#);
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Heading { style, .. } => {
                Assert::that(style.font_size_em).is_some(2.0);
            }
            other => panic!("expected Heading, got {other:?}"),
        };
    }

    #[test]
    fn paragraph_without_style_has_default_block_style() {
        let blocks = parse("<p>No style</p>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { style, .. } => {
                Assert::that(style.clone()).is(BlockStyle::default());
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    // --- Span-level style= attribute tests ---

    #[test]
    fn span_style_font_weight_bold() {
        let blocks = parse(r#"<p>normal <span style="font-weight:bold">bold</span> normal</p>"#);
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, spans, .. } => {
                Assert::that(text).is("normal bold normal");
                Assert::that(spans).has_length(3);
                assert!(!spans[0].style.bold);
                assert!(
                    spans[1].style.bold,
                    "span with font-weight:bold must be bold"
                );
                assert!(!spans[2].style.bold);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn span_style_font_style_italic() {
        let blocks = parse(r#"<p><span style="font-style:italic">ital</span></p>"#);
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { spans, .. } => {
                assert!(spans[0].style.italic);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn span_style_text_decoration_underline() {
        let blocks = parse(r#"<p><span style="text-decoration:underline">u</span></p>"#);
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { spans, .. } => {
                assert!(spans[0].style.underline);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn span_style_text_decoration_line_through() {
        let blocks = parse(r#"<p><span style="text-decoration:line-through">s</span></p>"#);
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { spans, .. } => {
                assert!(spans[0].style.strikethrough);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn span_style_color() {
        let blocks = parse(r#"<p><span style="color:#ff0000">red</span></p>"#);
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { spans, .. } => {
                Assert::that(spans[0].color).is_some([255, 0, 0]);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn span_style_font_size() {
        let blocks = parse(r#"<p><span style="font-size:1.5em">big</span></p>"#);
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { spans, .. } => {
                Assert::that(spans[0].font_size_em).is_some(1.5);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn span_style_combined() {
        let blocks = parse(
            r#"<p><span style="font-weight:bold;font-style:italic;color:#00ff00">styled</span></p>"#,
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { spans, .. } => {
                assert!(spans[0].style.bold);
                assert!(spans[0].style.italic);
                Assert::that(spans[0].color).is_some([0, 255, 0]);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn em_style_override() {
        // <em> gives italic from the tag; style= adds underline
        let blocks = parse(r#"<p><em style="text-decoration:underline">both</em></p>"#);
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { spans, .. } => {
                assert!(spans[0].style.italic, "italic from <em> tag");
                assert!(spans[0].style.underline, "underline from style=");
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn unstyled_span_still_transparent() {
        // Plain <span> without style= should produce a single span, no extra boundary
        let blocks = parse("<p><span>text</span></p>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, spans, .. } => {
                Assert::that(text).is("text");
                Assert::that(spans).has_length(1);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn span_style_in_pre_preserves_whitespace() {
        let blocks = parse(r#"<pre>  <span style="color:#ff0000">red code</span>  more</pre>"#);
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Preformatted { text, spans, .. } => {
                Assert::that(text).is("  red code  more");
                // The styled span should carry the color
                let red_span = spans.iter().find(|s| s.text == "red code").unwrap();
                Assert::that(red_span.color).is_some([255, 0, 0]);
            }
            other => panic!("expected Preformatted, got {other:?}"),
        };
    }

    #[test]
    fn parse_inline_style_font_weight_numeric() {
        let s = parse_inline_style("font-weight: 700");
        assert!(s.inline.bold, "font-weight:700 should be bold");
        let s = parse_inline_style("font-weight: 400");
        assert!(!s.inline.bold, "font-weight:400 should not be bold");
    }

    #[test]
    fn parse_inline_style_font_family_monospace() {
        let s = parse_inline_style("font-family: 'Courier New', monospace");
        assert!(s.inline.monospaced);
    }

    // --- Stylesheet integration tests ---

    use crate::content::parse_css;

    fn parse_with_css(html: &str, css: &str) -> Vec<ContentBlock> {
        let sheet = parse_css(css);
        parse_xhtml(html.as_bytes(), "OEBPS/Text/ch1.xhtml", &sheet, &mut |_| {
            None
        })
    }

    #[test]
    fn stylesheet_class_applies_text_align() {
        let blocks = parse_with_css(
            r#"<p class="verse">text</p>"#,
            ".verse { text-align: center; }",
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { style, .. } => {
                Assert::that(style.text_align.clone()).is_some(TextAlign::Center);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn stylesheet_tag_applies_style() {
        let blocks = parse_with_css("<p>text</p>", "p { text-align: center; }");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { style, .. } => {
                Assert::that(style.text_align.clone()).is_some(TextAlign::Center);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn stylesheet_tag_and_class_applies_style() {
        let blocks = parse_with_css(
            r#"<p class="indent">text</p>"#,
            "p.indent { margin-top: 0.5em; }",
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { style, .. } => {
                Assert::that(style.margin_top_em).is_some(0.5);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn inline_style_overrides_stylesheet() {
        let blocks = parse_with_css(
            r#"<p class="verse" style="text-align:left">text</p>"#,
            ".verse { text-align: center; }",
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { style, .. } => {
                assert_eq!(
                    style.text_align,
                    Some(TextAlign::Left),
                    "inline style= must override stylesheet"
                );
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn stylesheet_preserves_justification() {
        let blocks = parse_with_css("<p>text</p>", "p { text-align: justify; }");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { style, .. } => {
                Assert::that(style.text_align.clone()).is_some(TextAlign::Justify);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn stylesheet_span_class_applies_inline_style() {
        let blocks = parse_with_css(
            r#"<p><span class="bold">text</span></p>"#,
            ".bold { font-weight: bold; }",
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { spans, .. } => {
                assert!(
                    spans[0].style.bold,
                    "stylesheet .bold should make span bold"
                );
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn stylesheet_heading_applies_style() {
        let blocks = parse_with_css(
            r#"<h1 class="chapter-heading">Title</h1>"#,
            ".chapter-heading { text-align: center; }",
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Heading { style, .. } => {
                Assert::that(style.text_align.clone()).is_some(TextAlign::Center);
            }
            other => panic!("expected Heading, got {other:?}"),
        };
    }

    #[test]
    fn empty_stylesheet_identical_to_no_stylesheet() {
        let with_empty = parse_with_css("<p>text</p>", "");
        let without = parse("<p>text</p>");
        Assert::that(&with_empty).has_length(without.len());
        match (&with_empty[0], &without[0]) {
            (
                ContentBlock::Paragraph {
                    text: t1,
                    style: s1,
                    ..
                },
                ContentBlock::Paragraph {
                    text: t2,
                    style: s2,
                    ..
                },
            ) => {
                Assert::that(t1).is(t2);
                Assert::that(s1).is(s2);
            }
            _ => panic!("expected matching Paragraphs"),
        }
    }

    #[test]
    fn stylesheet_span_color() {
        let blocks = parse_with_css(
            r#"<p><span class="red">text</span></p>"#,
            ".red { color: #ff0000; }",
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { spans, .. } => {
                Assert::that(spans[0].color).is_some([255, 0, 0]);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn stylesheet_inline_tag_with_class() {
        let blocks = parse_with_css(
            r#"<p><em class="special">text</em></p>"#,
            ".special { text-decoration: underline; }",
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { spans, .. } => {
                assert!(spans[0].style.italic, "italic from <em> tag");
                assert!(spans[0].style.underline, "underline from stylesheet class");
            }
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn parses_inline_svg() {
        let blocks = parse("<svg><circle cx=\"50\" cy=\"50\" r=\"40\" fill=\"red\"/></svg>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Svg {
                content,
                alt,
                style,
                ..
            } => {
                assert!(!content.is_empty());
                assert!(content.contains("<circle"));
                assert!(content.contains("cx=\"50\""));
                assert!(content.contains("fill=\"red\""));
                Assert::that(alt).is("");
                Assert::that(style.clone()).is(BlockStyle::default());
            }
            other => panic!("expected Svg, got {other:?}"),
        };
    }

    #[test]
    fn parses_inline_svg_with_text_content() {
        let blocks = parse("<svg><text x=\"10\" y=\"20\">Hello SVG</text></svg>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Svg { content, .. } => {
                assert!(content.contains("<text"));
                assert!(content.contains("Hello SVG"));
                assert!(content.contains("x=\"10\""));
                assert!(content.contains("y=\"20\""));
            }
            other => panic!("expected Svg, got {other:?}"),
        };
    }

    #[test]
    fn parses_svg_image_placeholder() {
        let blocks = parse("<img src=\"diagram.svg\" alt=\"Diagram\">");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, .. } => {
                // Image placeholder gets converted to fallback paragraph when resolution fails
                Assert::that(text).is("[Diagram]");
            }
            other => panic!("expected fallback Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn parses_raster_image_placeholder() {
        let blocks = parse("<img src=\"photo.jpg\" alt=\"Photo\">");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, .. } => {
                // Image placeholder gets converted to fallback paragraph when resolution fails
                Assert::that(text).is("[Photo]");
            }
            other => panic!("expected fallback Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn parses_mixed_svg_and_images() {
        let blocks = parse(
            "<svg><circle r=\"10\"/></svg><img src=\"icon.svg\" alt=\"Icon\"><img src=\"photo.jpg\" alt=\"Photo\">",
        );
        Assert::that(&blocks).has_length(3);

        // First should be inline SVG
        match &blocks[0] {
            ContentBlock::Svg { content, .. } => {
                assert!(!content.is_empty());
                assert!(content.contains("<circle"));
            }
            other => panic!("expected inline Svg, got {other:?}"),
        };

        // Second should be fallback paragraph for SVG image
        match &blocks[1] {
            ContentBlock::Paragraph { text, .. } => {
                Assert::that(text).is("[Icon]");
            }
            other => panic!("expected fallback Paragraph for SVG image, got {other:?}"),
        };

        // Third should be fallback paragraph for raster image
        match &blocks[2] {
            ContentBlock::Paragraph { text, .. } => {
                Assert::that(text).is("[Photo]");
            }
            other => panic!("expected fallback Paragraph for raster image, got {other:?}"),
        };
    }

    #[test]
    fn svg_with_css_class_styling() {
        let blocks = parse_with_css(
            r#"<svg class="centered"><rect x="0" y="0" width="50" height="50"/></svg>"#,
            ".centered { text-align: center; }",
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Svg { content, style, .. } => {
                assert!(content.contains("<rect"));
                Assert::that(style.text_align.clone()).is_some(TextAlign::Center);
            }
            other => panic!("expected Svg with styling, got {other:?}"),
        };
    }

    #[test]
    fn svg_with_inline_style() {
        let blocks = parse("<svg style=\"text-align: right\"><circle r=\"20\"/></svg>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Svg { content, style, .. } => {
                assert!(content.contains("<circle"));
                Assert::that(style.text_align.clone()).is_some(TextAlign::Right);
            }
            other => panic!("expected Svg with inline style, got {other:?}"),
        };
    }

    #[test]
    fn svg_viewbox_aspect_ratio_square() {
        let blocks = parse(r#"<svg viewBox="0 0 100 100"><circle r="40"/></svg>"#);
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Svg { aspect_ratio, .. } => {
                assert!(
                    aspect_ratio.is_some_and(|ar| (ar - 1.0).abs() < 0.001),
                    "expected aspect_ratio ≈ 1.0, got {aspect_ratio:?}"
                );
            }
            other => panic!("expected Svg, got {other:?}"),
        };
    }

    #[test]
    fn svg_viewbox_aspect_ratio_wide() {
        // viewBox="0 0 200 100" → w=200, h=100, ratio=2.0
        let blocks = parse(r#"<svg viewBox="0 0 200 100"><rect width="200" height="100"/></svg>"#);
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Svg { aspect_ratio, .. } => {
                assert!(
                    aspect_ratio.is_some_and(|ar| (ar - 2.0).abs() < 0.001),
                    "expected aspect_ratio ≈ 2.0, got {aspect_ratio:?}"
                );
            }
            other => panic!("expected Svg, got {other:?}"),
        };
    }

    #[test]
    fn svg_without_viewbox_has_no_aspect_ratio() {
        let blocks = parse(r#"<svg width="100" height="100"><circle r="40"/></svg>"#);
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Svg { aspect_ratio, .. } => {
                assert!(
                    aspect_ratio.is_none(),
                    "expected no aspect_ratio, got {aspect_ratio:?}"
                );
            }
            other => panic!("expected Svg, got {other:?}"),
        };
    }

    #[test]
    fn svg_with_relative_image_path() {
        let blocks = parse(
            r#"<svg width="200" height="200" viewBox="0 0 200 200">
  <image width="200" height="200" xlink:href="../media/Cover.png"/>
</svg>"#,
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Svg { content, .. } => {
                assert!(content.contains("../media/Cover.png"));
                assert!(content.contains("<image"));
                assert!(content.contains("xlink:href"));
            }
            _ => panic!("Expected Svg block"),
        }
    }

    #[test]
    fn svg_image_resolution_with_relative_paths() {
        let svg_content = r#"<svg width="200" height="200">
  <image width="200" height="200" xlink:href="../media/Cover.png"/>
</svg>"#;

        let chapter_href = "OEBPS/Text/chapter1.xhtml";

        // Mock resolver that simulates finding the image at the resolved path
        let resolved_content = resolve_svg_images(svg_content, chapter_href, &mut |path| {
            if path == "OEBPS/media/Cover.png" {
                Some((vec![1, 2, 3, 4], "image/png".to_string()))
            } else {
                None
            }
        });

        // Should have converted the relative path to a data URI
        assert!(resolved_content.contains("data:image/png;base64,"));
        assert!(!resolved_content.contains("../media/Cover.png"));
    }

    #[test]
    fn svg_image_resolution_plain_relative_path() {
        // A plain relative href (no leading ./ or ../) must still be resolved
        // against the chapter's directory, not passed through unchanged.
        let svg_content = r#"<svg width="200" height="200">
  <image width="200" height="200" xlink:href="media/Cover.png"/>
</svg>"#;

        let chapter_href = "OEBPS/Text/chapter1.xhtml";

        let resolved_content = resolve_svg_images(svg_content, chapter_href, &mut |path| {
            if path == "OEBPS/Text/media/Cover.png" {
                Some((vec![1, 2, 3, 4], "image/png".to_string()))
            } else {
                None
            }
        });

        assert!(resolved_content.contains("data:image/png;base64,"));
    }

    #[test]
    fn svg_image_resolution_fallback_on_missing() {
        let svg_content = r#"<svg width="200" height="200">
  <image width="200" height="200" xlink:href="../media/Missing.png"/>
</svg>"#;

        let chapter_href = "OEBPS/Text/chapter1.xhtml";

        // Mock resolver that returns None for all paths
        let resolved_content = resolve_svg_images(svg_content, chapter_href, &mut |_| None);

        // Should preserve original href when resolution fails
        assert!(resolved_content.contains("../media/Missing.png"));
        assert!(!resolved_content.contains("data:"));
    }

    #[test]
    fn svg_relative_path_resolution_realistic_scenario() {
        // Test the actual scenario: chapter in OEBPS/Text/ referencing image in OEBPS/media/
        let svg_content = r#"<svg width="200" height="200">
  <image width="200" height="200" xlink:href="../media/Cover.png"/>
</svg>"#;

        let chapter_href = "OEBPS/Text/chapter1.xhtml";

        // Mock resolver that simulates the EPUB structure
        let resolved_content =
            resolve_svg_images(svg_content, chapter_href, &mut |path| match path {
                "OEBPS/media/Cover.png" => Some((vec![1, 2, 3, 4], "image/png".to_string())),
                _ => None,
            });

        // Verify the relative path was resolved correctly
        assert!(resolved_content.contains("data:image/png;base64,"));
        assert!(!resolved_content.contains("../media/Cover.png"));

        // Verify the SVG structure is preserved
        assert!(resolved_content.contains("<svg"));
        assert!(resolved_content.contains("<image"));
        assert!(resolved_content.contains("width=\"200\""));
        assert!(resolved_content.contains("height=\"200\""));
    }

    #[test]
    fn svg_relative_path_resolution_deeply_nested() {
        // Test deeper nesting: chapter in OEBPS/Text/Subsection/ referencing image in OEBPS/media/
        let svg_content = r#"<svg width="200" height="200">
  <image width="200" height="200" xlink:href="../../media/Cover.png"/>
</svg>"#;

        let chapter_href = "OEBPS/Text/Subsection/chapter1.xhtml";

        let resolved_content =
            resolve_svg_images(svg_content, chapter_href, &mut |path| match path {
                "OEBPS/media/Cover.png" => Some((vec![1, 2, 3, 4], "image/png".to_string())),
                _ => None,
            });

        // Should resolve correctly
        assert!(resolved_content.contains("data:image/png;base64,"));
        assert!(!resolved_content.contains("../../media/Cover.png"));
    }

    #[test]
    fn svg_image_same_dir_as_chapter() {
        // A plain relative href (no ./ or ../) in an SVG <image> must be resolved
        // against the chapter's directory, the same as any other relative reference.
        let svg_content = r#"<svg width="200" height="200">
  <image width="200" height="200" xlink:href="cover.jpg"/>
</svg>"#;
        let chapter_href = "OEBPS/content.xhtml";
        let resolved_content = resolve_svg_images(svg_content, chapter_href, &mut |path| {
            if path == "OEBPS/cover.jpg" {
                Some((vec![1, 2, 3, 4], "image/jpeg".to_string()))
            } else {
                None
            }
        });
        assert!(
            resolved_content.contains("data:image/jpeg;base64,"),
            "plain relative SVG image href was not resolved against chapter directory"
        );
    }

    #[test]
    fn svg_with_embedded_image_tag() {
        let blocks = parse(
            r#"<svg width="200" height="200" viewBox="0 0 200 200">
  <image width="200" height="200" xlink:href="image.svg"/>
</svg>"#,
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Svg { content, .. } => {
                assert!(content.contains("<svg"));
                assert!(content.contains("width=\"200\""));
                assert!(content.contains("height=\"200\""));
                assert!(content.contains("<image"));
                assert!(content.contains("xlink:href=\"image.svg\""));
                assert!(content.contains("</svg>"));
            }
            other => panic!("expected Svg, got {other:?}"),
        };
    }

    #[test]
    fn empty_svg_is_ignored() {
        let blocks = parse("<svg></svg>");
        Assert::that(&blocks).has_length(0); // Empty SVG should be filtered out
    }

    #[test]
    fn heading_with_id_emits_anchor_before_heading() {
        let blocks = parse(r#"<h2 id="section-1">Section One</h2>"#);
        // Anchor precedes the Heading
        Assert::that(&blocks).has_length(2);
        match &blocks[0] {
            ContentBlock::Anchor { id } => Assert::that(id).is("section-1"),
            other => panic!("expected Anchor, got {other:?}"),
        };
        match &blocks[1] {
            ContentBlock::Heading { level: 2, text, .. } => Assert::that(text).is("Section One"),
            other => panic!("expected Heading h2, got {other:?}"),
        };
    }

    #[test]
    fn heading_without_id_emits_no_anchor() {
        let blocks = parse("<h2>Section One</h2>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Heading { level: 2, .. } => {}
            other => panic!("expected Heading h2, got {other:?}"),
        };
    }

    #[test]
    fn section_with_id_emits_anchor_before_children() {
        let blocks =
            parse(r#"<section id="ch1"><h2>Chapter Title</h2><p>Body text.</p></section>"#);
        // Anchor, then Heading, then Paragraph
        assert_eq!(blocks.len(), 3, "blocks: {blocks:?}");
        match &blocks[0] {
            ContentBlock::Anchor { id } => Assert::that(id).is("ch1"),
            other => panic!("expected Anchor, got {other:?}"),
        };
        match &blocks[1] {
            ContentBlock::Heading { level: 2, .. } => {}
            other => panic!("expected Heading h2, got {other:?}"),
        };
        match &blocks[2] {
            ContentBlock::Paragraph { text, .. } => Assert::that(text).is("Body text."),
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn figure_with_caption() {
        let blocks = parse(
            r#"<figure><img src="photo.jpg" alt="A cat"/><figcaption>A sleeping cat.</figcaption></figure>"#,
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Figure {
                blocks,
                caption,
                caption_text,
            } => {
                assert_eq!(
                    blocks.len(),
                    1,
                    "expected one inner block (image placeholder)"
                );
                Assert::that(caption_text).is("A sleeping cat.");
                assert!(!caption.is_empty(), "caption spans should be non-empty");
                Assert::that(caption[0].text.clone()).is("A sleeping cat.");
            }
            other => panic!("expected Figure, got {other:?}"),
        };
    }

    #[test]
    fn figure_without_caption() {
        let blocks = parse(r#"<figure><img src="photo.jpg" alt="An image"/></figure>"#);
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Figure {
                blocks,
                caption,
                caption_text,
            } => {
                Assert::that(blocks).has_length(1);
                assert!(caption.is_empty());
                assert!(caption_text.is_empty());
            }
            other => panic!("expected Figure, got {other:?}"),
        };
    }

    #[test]
    fn figure_caption_with_styled_span() {
        let blocks = parse(
            r#"<figure><img src="x.jpg"/><figcaption>See <em>figure one</em>.</figcaption></figure>"#,
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Figure {
                caption,
                caption_text,
                ..
            } => {
                Assert::that(caption_text).is("See figure one.");
                let got: Vec<(&str, bool)> = caption
                    .iter()
                    .map(|s| (s.text.as_str(), s.style.italic))
                    .collect();
                Assert::that(got).is_eq_to(vec![
                    ("See ", false),
                    ("figure one", true),
                    (".", false),
                ]);
            }
            other => panic!("expected Figure, got {other:?}"),
        };
    }

    #[test]
    fn figcaption_outside_figure_becomes_paragraph() {
        // Malformed HTML: figcaption not inside a figure — fallback to paragraph
        let blocks = parse("<figcaption>Orphan caption.</figcaption>");
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Paragraph { text, .. } => Assert::that(text).is("Orphan caption."),
            other => panic!("expected Paragraph, got {other:?}"),
        };
    }

    #[test]
    fn image_inside_figure_is_resolved() {
        // Images inside <figure> must be resolved, not left as empty placeholders.
        let png_data = vec![0x89, 0x50, 0x4E, 0x47];
        let data_clone = png_data.clone();
        let blocks = parse_xhtml(
            b"<figure><img src=\"../Images/photo.png\" alt=\"A photo\"/><figcaption>Caption</figcaption></figure>",
            "OEBPS/Text/ch1.xhtml",
            &StyleSheet::empty(),
            &mut move |path| {
                if path == "OEBPS/Images/photo.png" {
                    Some((data_clone.clone(), "image/png".to_string()))
                } else {
                    None
                }
            },
        );
        Assert::that(&blocks).has_length(1);
        match &blocks[0] {
            ContentBlock::Figure {
                blocks,
                caption_text,
                ..
            } => {
                Assert::that(caption_text).is("Caption");
                Assert::that(blocks).has_length(1);
                match &blocks[0] {
                    ContentBlock::Image { alt, data, .. } => {
                        Assert::that(alt).is("A photo");
                        Assert::that(data).is(&png_data);
                    }
                    other => panic!("expected Image inside Figure, got {other:?}"),
                };
            }
            other => panic!("expected Figure, got {other:?}"),
        };
    }

    #[test]
    fn standalone_anchor_at_body_level_becomes_paragraph() {
        // A bare <a href="..."> directly in <body> (not wrapped in <p>) must not be dropped.
        let blocks = parse(
            r#"<figure><img src="x.png" alt="img"/></figure><a href="desc.xhtml">Follow for extended description</a>"#,
        );
        // Should produce: Figure + Paragraph with link text
        assert_eq!(
            blocks.len(),
            2,
            "expected Figure + Paragraph, got {blocks:?}"
        );
        match &blocks[1] {
            ContentBlock::Paragraph { text, spans, .. } => {
                Assert::that(text).is("Follow for extended description");
                Assert::that(spans).has_length(1);
                Assert::that(spans[0].link.as_deref()).is_some("desc.xhtml");
            }
            other => panic!("expected Paragraph for anchor, got {other:?}"),
        };
    }

    /// Parse one EPUB chapter body whose images are SVGs `size` pixels square.
    fn parse_epub_body(body: &str, size: u32) -> (Vec<ContentBlock>, Vec<Vec<u32>>) {
        let xhtml = format!("<html><head></head><body>{body}</body></html>");
        let svg =
            format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}"/>"#);
        parse_xhtml_with_paths(
            xhtml.as_bytes(),
            "OEBPS/Text/chapter.xhtml",
            &StyleSheet::empty(),
            &mut |_| Some((svg.clone().into_bytes(), "image/svg+xml".into())),
        )
    }

    fn paragraph_text(block: &ContentBlock) -> &str {
        match block {
            ContentBlock::Paragraph { text, .. } => text,
            other => panic!("expected a paragraph, got {other:?}"),
        }
    }

    #[test]
    fn epub_images_stay_inline_within_paragraph_text() {
        let (blocks, paths) = parse_epub_body(
            r#"<p>A <img src="../Images/icon.svg" alt="icon"/> B</p>"#,
            16,
        );
        assert_eq!(blocks.len(), 1, "{blocks:?}");
        assert_eq!(paragraph_text(&blocks[0]), "A \u{fffc} B");
        let ContentBlock::Paragraph { spans, .. } = &blocks[0] else {
            unreachable!()
        };
        let image = spans
            .iter()
            .find_map(|span| span.image.as_ref())
            .expect("inline image");
        assert_eq!(image.alt, "icon");
        assert_eq!((image.natural_width, image.natural_height), (16, 16));
        assert!(image.data.is_some());
        assert_eq!(paths, vec![vec![1, 0]]);
    }

    #[test]
    fn epub_image_alone_in_a_paragraph_remains_a_block_image() {
        let (blocks, paths) = parse_epub_body(
            r#"<p>Text</p><p><img src="figure.svg" alt="figure"/></p>"#,
            16,
        );
        assert!(
            matches!(&blocks[1], ContentBlock::Svg { alt, .. } if alt == "figure"),
            "{blocks:?}"
        );
        assert_eq!(paths[1], vec![1, 1]);
    }

    /// The text of `blocks` in reading order: paragraphs as their text, images
    /// as their alt text in brackets, block quotes as their children.
    fn reading_order(blocks: &[ContentBlock]) -> Vec<String> {
        blocks
            .iter()
            .flat_map(|block| match block {
                ContentBlock::BlockQuote { children } => reading_order(children),
                ContentBlock::Paragraph { text, .. } => vec![text.clone()],
                ContentBlock::Svg { alt, .. } => vec![format!("[{alt}]")],
                other => vec![format!("{other:?}")],
            })
            .collect()
    }

    #[rstest::rstest]
    #[case::body("<p>one</p><img src='i.svg' alt='image'/><p>two</p>")]
    #[case::div("<div><p>one</p><img src='i.svg' alt='image'/><p>two</p></div>")]
    #[case::blockquote(
        "<blockquote><p>one</p><img src='i.svg' alt='image'/><p>two</p></blockquote>"
    )]
    fn epub_image_between_blocks_keeps_its_reading_order(#[case] body: &str) {
        let (blocks, _) = parse_epub_body(body, 16);
        assert_eq!(reading_order(&blocks), ["one", "[image]", "two"]);
    }

    #[rstest::rstest]
    #[case::body("Before<p>para</p>After", &["Before", "para", "After"])]
    #[case::div("<div>Before<p>para</p>After</div>", &["Before", "para", "After"])]
    #[case::section("<section>Before<p>para</p>After</section>", &["Before", "para", "After"])]
    #[case::blockquote(
        "<blockquote>Before<p>para</p>After</blockquote>",
        &["Before", "para", "After"]
    )]
    #[case::inline_markup_stays_in_the_text(
        "<div>Before <em>styled</em> text<p>para</p></div>",
        &["Before styled text", "para"]
    )]
    #[case::inline_image_stays_in_the_text(
        "<div>Before <img src='i.svg' alt='image'/><p>para</p></div>",
        &["Before \u{fffc}", "para"]
    )]
    #[case::between_nested_containers(
        "<div>Before<div><p>inner</p></div>After</div>",
        &["Before", "inner", "After"]
    )]
    fn text_loose_in_a_container_keeps_its_reading_order(
        #[case] body: &str,
        #[case] expected: &[&str],
    ) {
        let (blocks, _) = parse_epub_body(body, 16);
        assert_eq!(reading_order(&blocks), expected);
    }

    #[test]
    fn markdown_text_loose_in_html_keeps_its_reading_order() {
        let blocks =
            parse_html_with_image_resolver(b"<div>Before<p>para</p>After</div>", &mut |_| None);
        assert_eq!(reading_order(&blocks), ["Before", "para", "After"]);
    }

    #[test]
    fn epub_large_inline_image_is_split_out_as_a_block_image() {
        let (blocks, paths) = parse_epub_body(
            r#"<p>Before <a href="big.html"><img src="big.svg" alt="big"/></a> after</p>"#,
            LARGE_INLINE_IMAGE_HEIGHT + 1,
        );
        assert_eq!(blocks.len(), 3, "{blocks:?}");
        assert_eq!(paragraph_text(&blocks[0]), "Before");
        assert!(
            matches!(&blocks[1], ContentBlock::LinkedImage { href, image } if href == "big.html"
                && matches!(image.as_ref(), ContentBlock::Svg { alt, content, .. } if alt == "big" && content.contains("<svg"))),
            "{:?}",
            blocks[1]
        );
        assert_eq!(paragraph_text(&blocks[2]), "after");
        assert_eq!(paths, vec![vec![1, 0]; 3]);
    }

    #[test]
    fn epub_image_at_the_size_limit_stays_inline() {
        let (blocks, _) = parse_epub_body(
            r#"<p>Before <img src="big.svg" alt="big"/> after</p>"#,
            LARGE_INLINE_IMAGE_HEIGHT,
        );
        assert_eq!(paragraph_text(&blocks[0]), "Before \u{fffc} after");
    }

    #[test]
    fn markdown_large_inline_images_stay_inline() {
        let svg = r#"<svg width="500" height="500"/>"#;
        let blocks = parse_html_with_image_resolver(
            b"<p>Before <img src='big.svg' alt='big'> after</p>",
            &mut |_| Some((svg.as_bytes().to_vec(), "image/svg+xml".into())),
        );
        assert_eq!(paragraph_text(&blocks[0]), "Before \u{fffc} after");
    }
}
