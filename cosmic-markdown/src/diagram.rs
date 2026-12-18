//! Mermaid diagram colors taken from the COSMIC theme.
//!
//! @feature: reading.markdown_mermaid

use cosmic::cosmic_theme::palette::Srgba;

/// Colors a Mermaid diagram is drawn with. Diagrams are baked into the parsed
/// blocks, so the host parses again whenever the palette changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiagramPalette {
    /// Diagram background; matches the page the diagram sits on.
    pub background: Srgba,
    /// Node, cluster and note fill.
    pub surface: Srgba,
    /// Text and lines.
    pub foreground: Srgba,
    /// Borders, highlights and pie slices.
    pub accent: Srgba,
}

impl Default for DiagramPalette {
    /// The light palette Mermaid ships with.
    fn default() -> Self {
        Self {
            background: rgb(0xFFFFFF),
            surface: rgb(0xF8FAFC),
            foreground: rgb(0x333333),
            accent: rgb(0x7B88A8),
        }
    }
}

impl DiagramPalette {
    /// The palette of a COSMIC theme: page background, container surface,
    /// foreground text and accent.
    pub fn from_cosmic(theme: &cosmic::cosmic_theme::Theme) -> Self {
        Self {
            background: theme.bg_color(),
            surface: theme.primary_container_color(),
            foreground: theme.on_bg_color(),
            accent: theme.accent_color(),
        }
    }

    /// PlantUML presentation that draws every element in this palette. Notes,
    /// activations and frames use the surface, so text stays readable.
    pub(crate) fn plantuml_presentation(&self) -> plantuml_rs::Presentation {
        let surface = hex(self.surface);
        plantuml_rs::Presentation {
            text_color: hex(self.foreground),
            node_fill: surface.clone(),
            line_color: hex(self.foreground),
            background_color: hex(self.background),
            note_fill: surface.clone(),
            activation_fill: surface.clone(),
            frame_fill: surface,
            font_family: format!(
                "'{}', sans-serif",
                cosmic::cosmic_theme::DEFAULT_FONT_FAMILY
            ),
            ..plantuml_rs::Presentation::default()
        }
    }

    /// Mermaid theme that draws every element in this palette.
    pub(crate) fn mermaid_theme(&self) -> mermaid_rs_renderer::Theme {
        let background = hex(self.background);
        let surface = hex(self.surface);
        let foreground = hex(self.foreground);
        let accent = hex(self.accent);

        let mut theme = mermaid_rs_renderer::Theme::modern();
        // Use only the COSMIC interface font. The default list names families
        // that only some systems have (DejaVu Sans, Liberation Sans). A generic
        // fallback such as sans-serif resolves to a different system font on
        // each machine and changes the measured text width, which moves boxes.
        theme.font_family = format!("'{}'", cosmic::cosmic_theme::DEFAULT_FONT_FAMILY);
        theme.background = background.clone();
        theme.edge_label_background = background.clone();
        theme.primary_color = surface.clone();
        theme.secondary_color = surface.clone();
        theme.tertiary_color = surface.clone();
        theme.cluster_background = surface.clone();
        theme.sequence_actor_fill = surface.clone();
        theme.sequence_note_fill = surface.clone();
        theme.sequence_activation_fill = surface;

        theme.text_color = foreground.clone();
        theme.primary_text_color = foreground.clone();
        theme.line_color = foreground.clone();
        theme.sequence_actor_line = foreground.clone();
        theme.pie_title_text_color = foreground.clone();
        theme.pie_legend_text_color = foreground.clone();
        theme.pie_section_text_color = background.clone();
        theme.pie_stroke_color = background;

        theme.primary_border_color = accent.clone();
        theme.cluster_border = accent.clone();
        theme.sequence_actor_border = accent.clone();
        theme.sequence_note_border = accent.clone();
        theme.sequence_activation_border = accent.clone();
        theme.pie_outer_stroke_color = accent;

        theme.pie_colors = std::array::from_fn(|index| {
            hex(mix(self.accent, self.foreground, index as f32 / 11.0 * 0.6))
        });
        theme
    }
}

fn rgb(value: u32) -> Srgba {
    let channel = |shift: u32| ((value >> shift) & 0xff) as f32 / 255.0;
    Srgba::new(channel(16), channel(8), channel(0), 1.0)
}

fn mix(from: Srgba, to: Srgba, amount: f32) -> Srgba {
    let lerp = |a: f32, b: f32| a + (b - a) * amount;
    Srgba::new(
        lerp(from.red, to.red),
        lerp(from.green, to.green),
        lerp(from.blue, to.blue),
        1.0,
    )
}

fn hex(color: Srgba) -> String {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        channel(color.red),
        channel(color.green),
        channel(color.blue)
    )
}
