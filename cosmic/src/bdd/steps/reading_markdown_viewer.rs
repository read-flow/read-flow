use cucumber::then;

use crate::bdd::world::BddWorld;

#[then("a Markdown document can be parsed for the standalone reader")]
async fn markdown_document_can_be_parsed(_world: &mut BddWorld) {
    let source = include_str!("../../../../markdown-reader/fixtures/concepts.md");
    let blocks = cosmic_markdown::parse(source, &mut |_| None).expect("parse Markdown");
    assert!(
        blocks
            .iter()
            .any(|block| matches!(block, cosmic_reader_layout::ContentBlock::Heading { .. }))
    );
    assert!(
        blocks
            .iter()
            .any(|block| matches!(block, cosmic_reader_layout::ContentBlock::Table { .. }))
    );
}

#[then("a Mermaid code block is rendered as a diagram")]
async fn mermaid_code_block_is_rendered(_world: &mut BddWorld) {
    let blocks = cosmic_markdown::parse("```mermaid\ngraph LR\nA --> B\n```", &mut |_| None)
        .expect("parse Markdown");
    assert!(
        matches!(&blocks[0], cosmic_reader_layout::ContentBlock::Svg { content, .. } if content.contains("<svg"))
    );
}

#[then("a PlantUML code block is rendered as a diagram")]
async fn plantuml_code_block_is_rendered(_world: &mut BddWorld) {
    let blocks = cosmic_markdown::parse("```plantuml\nAlice -> Bob: hello\n```", &mut |_| None)
        .expect("parse Markdown");
    assert!(
        matches!(&blocks[0], cosmic_reader_layout::ContentBlock::Svg { content, .. } if content.contains("<svg"))
    );
}

#[then("an unsupported PlantUML code block stays as code")]
async fn unsupported_plantuml_stays_code(_world: &mut BddWorld) {
    let blocks = cosmic_markdown::parse("```plantuml\n@startgantt\n@endgantt\n```", &mut |_| None)
        .expect("parse Markdown");
    assert!(matches!(
        &blocks[0],
        cosmic_reader_layout::ContentBlock::Preformatted { language: Some(language), .. } if language == "plantuml"
    ));
}

#[then("a Markdown paragraph retains its inline image between its text")]
async fn inline_image_in_markdown_paragraph(_world: &mut BddWorld) {
    let blocks = cosmic_markdown::parse("Before ![diagram](a.png) after", &mut |_| None)
        .expect("parse Markdown");
    let cosmic_reader_layout::ContentBlock::Paragraph { text, spans, .. } = &blocks[0] else {
        panic!("expected a paragraph");
    };
    assert_eq!(text, "Before \u{fffc} after");
    assert!(spans.iter().any(|span| span.image.is_some()));
}
