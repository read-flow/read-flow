//! Steps for `features/reading_epub_viewer.feature`.
//!
//! The `Given a document has been added to the library` step is shared with
//! `documents_list` — it lives in that module.
use cucumber::then;
use cucumber::when;

use crate::bdd::world::BddWorld;

#[when("I open the document for reading")]
async fn open_for_reading(world: &mut BddWorld) {
    world.reading_open = true;
}

#[then("the EPUB content is displayed")]
async fn epub_content_displayed(world: &mut BddWorld) {
    let doc_api_guid = world
        .current_document_api_guid
        .as_deref()
        .expect("document must be seeded before opening for reading");
    let opened = world.driver.epub_opens_successfully(doc_api_guid).await;
    assert!(
        opened,
        "EPUB could not be opened for document {doc_api_guid}"
    );
}

#[then("the standalone reader can open and resume a local EPUB")]
async fn standalone_epub_reopens_at_reading_position(_world: &mut BddWorld) {
    use cosmic_epub::reader::Reader;

    let path = read_flow_fixtures::showcase_epub();
    let mut reader = Reader::open(path, None).expect("open a local EPUB");
    let paragraph = reader
        .toc()
        .iter()
        .position(|entry| entry.label == "Paragraph 20")
        .expect("a contents entry inside a chapter");
    reader.select_nav(paragraph);
    let saved = reader.position().expect("the book has a reading position");
    let reopened = Reader::open(path, Some(saved.clone())).expect("reopen the EPUB");
    let restored = reopened.position().expect("restore the reading position");
    assert_eq!(restored.chapter_href, saved.chapter_href);
    assert_eq!(restored.cfi, saved.cfi);
    assert_eq!(restored.cut, saved.cut);
}

/// Blocks of an EPUB chapter whose paragraph holds an SVG image `size` pixels
/// square between its text.
fn chapter_with_image(size: u32) -> Vec<cosmic_reader_layout::ContentBlock> {
    let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='{size}' height='{size}'/>");
    cosmic_reader_layout::content::parse_xhtml(
        b"<html><body><p>Before <img src='image.svg' alt='image'/> after</p></body></html>",
        "OEBPS/chapter.xhtml",
        &cosmic_reader_layout::StyleSheet::empty(),
        &mut |_| Some((svg.clone().into_bytes(), "image/svg+xml".into())),
    )
}

#[then("an EPUB paragraph retains its inline image between its text")]
async fn inline_image_in_epub_paragraph(_world: &mut BddWorld) {
    let blocks = chapter_with_image(16);
    let [cosmic_reader_layout::ContentBlock::Paragraph { text, spans, .. }] = blocks.as_slice()
    else {
        panic!("expected one paragraph, got {blocks:?}");
    };
    assert_eq!(text, "Before \u{fffc} after");
    assert!(spans.iter().any(|span| span.image.is_some()));
}

#[then("an EPUB paragraph draws its large image as a block between its text")]
async fn large_image_in_epub_paragraph(_world: &mut BddWorld) {
    let blocks = chapter_with_image(cosmic_reader_layout::content::LARGE_INLINE_IMAGE_HEIGHT + 1);
    assert!(
        matches!(
            blocks.as_slice(),
            [
                cosmic_reader_layout::ContentBlock::Paragraph { .. },
                cosmic_reader_layout::ContentBlock::Svg { .. },
                cosmic_reader_layout::ContentBlock::Paragraph { .. },
            ]
        ),
        "{blocks:?}"
    );
}
