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

#[then("a Mermaid code block is rendered as a diagram")]
async fn mermaid_code_block_is_rendered(_world: &mut BddWorld) {
    let blocks = cosmic_markdown::parse("```mermaid\ngraph LR\nA --> B\n```", &mut |_| None)
        .expect("parse Markdown");
    assert!(
        matches!(&blocks[0], epub::ContentBlock::Svg { content, .. } if content.contains("<svg"))
    );
}
