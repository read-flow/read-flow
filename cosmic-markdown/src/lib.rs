//! Markdown content rendered with the shared COSMIC reading widgets.

pub mod reader;

use epub::ContentBlock;

/// Parse CommonMark and GitHub-flavored Markdown into the EPUB renderer's blocks.
/// The host resolves image paths and supplies their bytes and media type.
pub fn parse(
    source: &str,
    resolve_image: &mut impl FnMut(&str) -> Option<(Vec<u8>, String)>,
) -> Result<Vec<ContentBlock>, markdown::message::Message> {
    let mut options = markdown::Options::gfm();
    options.compile.allow_dangerous_html = true;
    let html = markdown::to_html_with_options(source, &options)?;
    let mut blocks = epub::content::parse_html_with_image_resolver(html.as_bytes(), resolve_image);
    render_mermaid(&mut blocks);
    Ok(blocks)
}

/// @feature: reading.markdown_mermaid
fn render_mermaid(blocks: &mut [ContentBlock]) {
    for block in blocks {
        match block {
            ContentBlock::Preformatted {
                text,
                language: Some(language),
                ..
            } if language.eq_ignore_ascii_case("mermaid") => {
                if let Ok(content) = mermaid_rs_renderer::render(text) {
                    *block = ContentBlock::Svg {
                        alt: "Mermaid diagram".into(),
                        aspect_ratio: epub::content::parse_viewbox_aspect_ratio(&content),
                        content,
                        style: epub::BlockStyle::default(),
                    };
                }
            }
            ContentBlock::BlockQuote { children } => render_mermaid(children),
            ContentBlock::Figure { blocks, .. } | ContentBlock::Footnote { blocks, .. } => {
                render_mermaid(blocks)
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use epub::ContentBlock;

    #[test]
    fn mermaid_fences_render_as_svg_and_other_code_stays_code() {
        let blocks = super::parse(
            "```mermaid\nflowchart LR\n  A[Start] --> B[End]\n```\n\n```rust\nlet x = 1;\n```",
            &mut |_| None,
        )
        .unwrap();
        assert!(
            matches!(&blocks[0], ContentBlock::Svg { content, aspect_ratio: Some(ratio), .. } if content.contains("<svg") && content.contains("Start") && *ratio > 0.0)
        );
        assert!(
            matches!(&blocks[1], ContentBlock::Preformatted { text, .. } if text.contains("let x"))
        );
    }

    #[test]
    fn invalid_mermaid_remains_visible_as_source() {
        let blocks = super::parse("```mermaid\nnot a diagram\n```", &mut |_| None).unwrap();
        assert!(
            matches!(&blocks[0], ContentBlock::Preformatted { text, .. } if text.contains("not a diagram"))
        );
    }

    #[test]
    fn mermaid_inside_a_blockquote_is_rendered() {
        let blocks =
            super::parse("> ```mermaid\n> graph TD\n> A --> B\n> ```", &mut |_| None).unwrap();
        assert!(
            matches!(&blocks[0], ContentBlock::BlockQuote { children } if children.iter().any(|b| matches!(b, ContentBlock::Svg { .. })))
        );
    }

    #[test]
    fn sequence_diagram_is_rendered() {
        let blocks = super::parse(
            "```mermaid\nsequenceDiagram\nAlice->>Bob: Hello\n```",
            &mut |_| None,
        )
        .unwrap();
        assert!(
            matches!(&blocks[0], ContentBlock::Svg { content, .. } if content.contains("Alice") && content.contains("Bob"))
        );
    }

    #[test]
    fn mermaid_inside_a_list_is_rendered() {
        let blocks = super::parse(
            "- A diagram:\n\n  ```mermaid\n  flowchart LR\n  A --> B\n  ```",
            &mut |_| None,
        )
        .unwrap();
        assert!(blocks.iter().any(|block| matches!(block, ContentBlock::BlockQuote { children } if children.iter().any(|child| matches!(child, ContentBlock::Svg { .. })))));
    }

    #[test]
    fn renders_gfm_and_embedded_html_using_epub_blocks() {
        let blocks = super::parse(
            "# Title\n\n| A | B |\n| - | - |\n| 1 | 2 |\n\n<strong>Bold</strong>",
            &mut |_| None,
        )
        .unwrap();
        assert!(
            blocks.iter().any(
                |block| matches!(block, ContentBlock::Heading { text, .. } if text == "Title")
            )
        );
        assert!(
            blocks
                .iter()
                .any(|block| matches!(block, ContentBlock::Table { .. }))
        );
        assert!(blocks.iter().any(|block| matches!(block, ContentBlock::Paragraph { spans, .. } if spans.iter().any(|span| span.text == "Bold" && span.style.bold))));
    }

    #[test]
    fn resolves_markdown_images_through_host_callback() {
        let mut requested = Vec::new();
        let _ = super::parse("![diagram](images/a.png)", &mut |path| {
            requested.push(path.to_owned());
            None
        })
        .unwrap();
        assert_eq!(requested, ["images/a.png"]);
    }

    #[test]
    fn image_resolver_receives_original_urls_and_parent_paths() {
        let mut requested = Vec::new();
        super::parse(
            "![remote](https://example.com/image.png)\n\n![local](../image.png)",
            &mut |path| {
                requested.push(path.to_owned());
                None
            },
        )
        .unwrap();
        assert_eq!(requested, ["https://example.com/image.png", "../image.png"]);
    }

    #[test]
    fn task_items_keep_their_checked_state() {
        let blocks = super::parse("- [x] Done\n- [ ] Todo", &mut |_| None).unwrap();
        let ContentBlock::UnorderedList { items } = &blocks[0] else {
            panic!("expected a list");
        };
        assert!(items[0].text.contains('☑'));
        assert!(items[1].text.contains('☐'));
    }

    #[test]
    fn nested_list_content_is_not_lost() {
        let blocks = super::parse("- Parent\n  - Child", &mut |_| None).unwrap();
        assert!(blocks.iter().any(|block| matches!(block, ContentBlock::BlockQuote { children } if children.iter().any(|child| matches!(child, ContentBlock::UnorderedList { items } if items.iter().any(|item| item.text == "Child"))))));
    }

    #[test]
    fn nested_blocks_preserve_order_and_ordered_list_numbers() {
        let blocks = super::parse(
            "3. First\n4. Second\n   ![picture](x.png)\n5. Third",
            &mut |_| Some((vec![1, 2, 3], "image/png".into())),
        )
        .unwrap();
        assert!(
            matches!(&blocks[0], ContentBlock::OrderedList { start: 3, items } if items.len() == 2)
        );
        assert!(
            matches!(&blocks[1], ContentBlock::BlockQuote { children } if children.iter().any(|b| matches!(b, ContentBlock::Image { data, .. } if data == &[1, 2, 3])))
        );
        assert!(
            matches!(&blocks[2], ContentBlock::OrderedList { start: 5, items } if items.len() == 1)
        );
    }

    #[test]
    fn images_with_identical_alt_text_resolve_independently() {
        let mut requested = Vec::new();
        super::parse("![same](first.png)\n\n![same](second.png)", &mut |path| {
            requested.push(path.to_owned());
            None
        })
        .unwrap();
        assert_eq!(requested, ["first.png", "second.png"]);
    }

    #[test]
    fn ordinary_fragment_links_keep_their_label() {
        let blocks = super::parse("Read [section](#details).", &mut |_| None).unwrap();
        assert!(
            matches!(&blocks[0], ContentBlock::Paragraph { text, .. } if text == "Read section.")
        );
    }

    #[test]
    fn inline_images_keep_their_order_and_link() {
        let resolver = &mut |_: &str| Some((vec![1, 2, 3], "image/png".into()));
        let blocks = super::parse("before ![image](a.png) after", resolver).unwrap();
        assert!(matches!(&blocks[0], ContentBlock::Paragraph { text, .. } if text == "before"));
        assert!(matches!(&blocks[1], ContentBlock::Image { data, .. } if data == &[1, 2, 3]));
        assert!(matches!(&blocks[2], ContentBlock::Paragraph { text, .. } if text == "after"));
        let blocks = super::parse("[![image](a.png)](https://example.com)", resolver).unwrap();
        assert!(
            matches!(&blocks[0], ContentBlock::LinkedImage { href, image } if href == "https://example.com" && matches!(image.as_ref(), ContentBlock::Image { data, .. } if data == &[1, 2, 3]))
        );
    }
}
