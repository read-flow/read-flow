use cucumber::then;

use crate::bdd::world::BddWorld;

#[then("a Markdown document can be parsed for the standalone reader")]
async fn markdown_document_can_be_parsed(_world: &mut BddWorld) {
    let source = include_str!("../../../../markdown-reader/fixtures/concepts.md");
    let blocks = cosmic_markdown::parse(source, &mut |_| None).expect("parse Markdown");
    assert!(
        blocks
            .iter()
            .any(|block| matches!(block, epub::ContentBlock::Heading { .. }))
    );
    assert!(
        blocks
            .iter()
            .any(|block| matches!(block, epub::ContentBlock::Table { .. }))
    );
}
