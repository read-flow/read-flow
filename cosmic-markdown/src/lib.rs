//! Markdown content rendered with the shared COSMIC reading widgets.

use epub::ContentBlock;
use epub::StyleSheet;

/// Parse CommonMark and GitHub-flavored Markdown into the EPUB renderer's blocks.
/// The host resolves image paths and supplies their bytes and media type.
/// Paths currently follow EPUB archive resolution semantics.
pub fn parse(
    source: &str,
    resolve_image: &mut impl FnMut(&str) -> Option<(Vec<u8>, String)>,
) -> Result<Vec<ContentBlock>, markdown::message::Message> {
    let mut options = markdown::Options::gfm();
    options.compile.allow_dangerous_html = true;
    let html = markdown::to_html_with_options(source, &options)?;
    Ok(epub::content::parse_xhtml(
        html.as_bytes(),
        "",
        &StyleSheet::empty(),
        resolve_image,
    ))
}

#[cfg(test)]
mod tests {
    use epub::ContentBlock;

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
}
