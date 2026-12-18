//! PlantUML source rendered to SVG with the native `plantuml-rs` compiler.
//!
//! @feature: reading.markdown_plantuml

use crate::diagram::DiagramPalette;

/// Whether a fenced code block's language names PlantUML.
pub(crate) fn is_language(language: &str) -> bool {
    language.eq_ignore_ascii_case("plantuml") || language.eq_ignore_ascii_case("puml")
}

/// Render PlantUML source to one SVG document per diagram in the source.
///
/// Source without a `@start…` line is treated as the body of a single
/// `@startuml` diagram, as PlantUML does for fenced blocks in documentation.
pub(crate) fn render(source: &str, palette: &DiagramPalette) -> Result<Vec<String>, String> {
    let source = with_diagram_markers(source);
    let options = plantuml_rs::Options {
        presentation: palette.plantuml_presentation(),
        ..plantuml_rs::Options::default()
    };
    plantuml_rs::render_svg(&source, &options)
        .map_err(|diagnostic| diagnostic.to_string())?
        .into_iter()
        .map(|artifact| {
            String::from_utf8(artifact.bytes)
                .map(pin_interface_font)
                .map_err(|error| error.to_string())
        })
        .collect()
}

/// plantuml-rs sets every text run to `Liberation Sans`, which only some
/// systems have. Elsewhere the text falls back to whatever face is installed,
/// often a serif one. Replace the family with the COSMIC interface font.
///
/// Known limitation: this rewrites the SVG text. The proper fix is a font
/// family setting in `plantuml_rs::Presentation`.
fn pin_interface_font(svg: String) -> String {
    svg.replace(
        "font-family=\"Liberation Sans\"",
        &format!(
            "font-family=\"'{}', sans-serif\"",
            cosmic::cosmic_theme::DEFAULT_FONT_FAMILY
        ),
    )
}

fn with_diagram_markers(source: &str) -> String {
    if source.trim_start().starts_with("@start") {
        source.to_owned()
    } else {
        format!("@startuml\n{source}\n@enduml")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_source_is_wrapped_in_a_uml_block() {
        assert_eq!(with_diagram_markers("A -> B"), "@startuml\nA -> B\n@enduml");
    }

    #[test]
    fn explicit_diagram_markers_are_kept() {
        let source = "@startmindmap\n* root\n@endmindmap";
        assert_eq!(with_diagram_markers(source), source);
    }

    #[test]
    fn plantuml_and_puml_are_recognised_case_insensitively() {
        assert!(is_language("plantuml"));
        assert!(is_language("PUML"));
        assert!(!is_language("mermaid"));
    }

    #[test]
    fn sequence_source_renders_svg() {
        let svgs = render("Alice -> Bob: hello", &DiagramPalette::default()).unwrap();
        assert_eq!(svgs.len(), 1);
        assert!(svgs[0].contains("<svg"));
    }

    #[test]
    fn text_uses_the_interface_font() {
        let svgs = render("Alice -> Bob: hello", &DiagramPalette::default()).unwrap();
        assert!(!svgs[0].contains("Liberation Sans"));
        assert!(svgs[0].contains("font-family=\"'Open Sans', sans-serif\""));
    }

    #[test]
    fn unsupported_source_is_an_error() {
        assert!(
            render(
                "@startgantt\n[Task] lasts 3 days\n@endgantt",
                &DiagramPalette::default()
            )
            .is_err()
        );
    }
}
