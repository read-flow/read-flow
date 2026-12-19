//! Reusable scrolling and paginated Markdown reading surface.
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;

use cosmic::Element;
use cosmic::iced::Length;
use cosmic::iced::font;
use cosmic::theme;
use cosmic::widget;
use cosmic_reader_layout::ContentBlock;
use cosmic_reader_layout::measure::BlockMeasurer;
use cosmic_reader_layout::page_view::DualPageMode;
use cosmic_reader_layout::page_view::PageView;
use cosmic_reader_layout::page_view::PageViewMessage;
use cosmic_reader_layout::page_view::page_text_size;
use cosmic_reader_layout::pagination::BlockCut;
use cosmic_reader_layout::pagination::PageAnchor;
use cosmic_reader_layout::pagination::PageTurn;
use cosmic_reader_layout::pagination::PaginationLayout;
use cosmic_reader_layout::pagination::container_child_offset;
use cosmic_reader_layout::pagination::page_turn;
use cosmic_reader_layout::pagination::paginate_blocks;
use cosmic_reader_layout::pagination::render_block_part;
use cosmic_reader_layout::pagination::try_split_block;
use cosmic_reader_layout::render::BlockHighlight;
use cosmic_reader_layout::render::RenderContext;

#[derive(Clone, Debug)]
pub enum ReaderMessage {
    Page(PageViewMessage),
    Scrolled(f32),
}

pub struct Reader {
    blocks: Vec<ContentBlock>,
    heading_titles: Vec<String>,
    handles: HashMap<usize, widget::image::Handle>,
    inline_image_handles: cosmic_reader_layout::InlineImageHandles,
    pub anchor: PageAnchor,
    pub font_size: f32,
    pub spread: DualPageMode,
    pub scrolling: bool,
    pub copy_code_label: fn() -> String,
    pub open_image_label: fn() -> String,
    pub open_link_label: fn() -> String,
    viewport: Cell<(f32, f32)>,
    page_area: Cell<(f32, f32)>,
    measurer: RefCell<BlockMeasurer>,
    scroll_width: Cell<f32>,
    scroll_height: Cell<f32>,
}

/// @feature: reading.markdown_inline_images
fn heading_titles(blocks: &[ContentBlock]) -> Vec<String> {
    fn collect(blocks: &[ContentBlock], titles: &mut Vec<String>) {
        for block in blocks {
            if let ContentBlock::Heading { text, spans, .. } = block {
                if spans.iter().any(|span| span.image.is_some()) {
                    titles.push(
                        spans
                            .iter()
                            .map(|span| {
                                span.image
                                    .as_ref()
                                    .map_or(span.text.as_str(), |image| image.alt.as_str())
                            })
                            .collect(),
                    );
                } else {
                    titles.push(text.clone());
                }
            }
            if let Some(children) = cosmic_reader_layout::render::container_children(block) {
                collect(children, titles);
            }
        }
    }
    let mut titles = Vec::new();
    collect(blocks, &mut titles);
    titles
}

impl Reader {
    pub fn new(blocks: Vec<ContentBlock>) -> Self {
        let mut handles = HashMap::new();
        cosmic_reader_layout::collect_image_handles(&blocks, &mut handles);
        let inline_image_handles = cosmic_reader_layout::collect_inline_image_handles(&blocks);
        let heading_titles = heading_titles(&blocks);
        Self {
            blocks,
            heading_titles,
            handles,
            inline_image_handles,
            anchor: PageAnchor::default(),
            font_size: 16.0,
            spread: DualPageMode::Auto,
            scrolling: true,
            copy_code_label: || "Copy code".into(),
            open_image_label: || "Open image".into(),
            open_link_label: || "Open link".into(),
            viewport: Cell::default(),
            page_area: Cell::default(),
            measurer: RefCell::default(),
            scroll_width: Cell::default(),
            scroll_height: Cell::default(),
        }
    }
    pub fn blocks(&self) -> &[ContentBlock] {
        &self.blocks
    }
    /// Replace document content while retaining the current viewport and settings.
    pub fn replace_blocks(&mut self, blocks: Vec<ContentBlock>) {
        let mut handles = HashMap::new();
        cosmic_reader_layout::collect_image_handles(&blocks, &mut handles);
        self.inline_image_handles = cosmic_reader_layout::collect_inline_image_handles(&blocks);
        self.heading_titles = heading_titles(&blocks);
        self.blocks = blocks;
        self.handles = handles;
    }
    pub fn headings(&self) -> impl Iterator<Item = (usize, u8, &str)> {
        self.heading_anchors()
            .map(|(anchor, level, title)| (anchor.block, level, title))
    }
    pub fn heading_anchors(&self) -> impl Iterator<Item = (PageAnchor, u8, &str)> {
        fn collect<'a>(block: &'a ContentBlock, output: &mut Vec<(BlockCut, u8, &'a str)>) {
            if let ContentBlock::Heading { level, text, .. } = block {
                output.push((BlockCut::default(), *level, text));
            }
            if let Some(children) = cosmic_reader_layout::render::container_children(block) {
                for (index, child) in children.iter().enumerate() {
                    let mut nested = Vec::new();
                    collect(child, &mut nested);
                    output.extend(nested.into_iter().map(|(cut, level, title)| {
                        (
                            BlockCut {
                                child: index,
                                char_offset: container_child_offset(child, cut),
                            },
                            level,
                            title,
                        )
                    }));
                }
            }
        }
        let mut headings = Vec::new();
        for (index, block) in self.blocks.iter().enumerate() {
            let mut nested = Vec::new();
            collect(block, &mut nested);
            headings.extend(
                nested
                    .into_iter()
                    .map(|(cut, level, title)| (PageAnchor { block: index, cut }, level, title)),
            );
        }
        headings
            .into_iter()
            .zip(&self.heading_titles)
            .map(|((anchor, level, _), title)| (anchor, level, title.as_str()))
    }
    /// Find a GitHub-style heading fragment, including duplicate suffixes.
    pub fn heading_for_fragment(&self, fragment: &str) -> Option<usize> {
        self.anchor_for_fragment(fragment)
            .map(|anchor| anchor.block)
    }
    pub fn anchor_for_fragment(&self, fragment: &str) -> Option<PageAnchor> {
        fn find_anchor(block: &ContentBlock, fragment: &str) -> Option<BlockCut> {
            if matches!(block, ContentBlock::Anchor { id } | ContentBlock::Footnote { id, .. } if id == fragment)
            {
                return Some(BlockCut::default());
            }
            cosmic_reader_layout::render::container_children(block)?
                .iter()
                .enumerate()
                .find_map(|(index, child)| {
                    find_anchor(child, fragment).map(|cut| BlockCut {
                        child: index,
                        char_offset: container_child_offset(child, cut),
                    })
                })
        }
        if let Some(anchor) = self.blocks.iter().enumerate().find_map(|(index, block)| {
            find_anchor(block, fragment).map(|cut| PageAnchor { block: index, cut })
        }) {
            return Some(anchor);
        }
        let mut seen = HashMap::<String, usize>::new();
        let mut used = HashSet::new();
        self.heading_anchors().find_map(|(anchor, _, title)| {
            let slug: String = title
                .to_lowercase()
                .chars()
                .filter_map(|c| {
                    if c.is_alphanumeric() || c == '_' || c == '-' {
                        Some(c)
                    } else if c == ' ' {
                        Some('-')
                    } else {
                        None
                    }
                })
                .collect();
            let count = seen.entry(slug.clone()).or_default();
            let mut unique = if *count == 0 {
                slug.clone()
            } else {
                format!("{slug}-{count}")
            };
            while used.contains(&unique) {
                *count += 1;
                unique = format!("{slug}-{count}");
            }
            *count += 1;
            used.insert(unique.clone());
            (unique == fragment).then_some(anchor)
        })
    }
    pub fn select_block(&mut self, block: usize) -> f32 {
        self.select_anchor(PageAnchor {
            block: block.min(self.blocks.len().saturating_sub(1)),
            ..PageAnchor::default()
        })
    }
    pub fn select_anchor(&mut self, anchor: PageAnchor) -> f32 {
        self.anchor = anchor;
        self.scroll_offset_for_anchor(anchor)
    }
    pub fn block_at_offset(&self, y: f32) -> usize {
        self.anchor_at_offset(y).block
    }
    pub fn anchor_at_offset(&self, y: f32) -> PageAnchor {
        let context = self.context(self.scroll_height.get().max(1.0));
        let width = (self.scroll_width.get().min(800.0) - 48.0).max(1.0);
        let mut measurer = self.measurer.borrow_mut();
        let mut offset = 24.0;
        for (index, block) in self.blocks.iter().enumerate() {
            let end = offset
                + cosmic_reader_layout::measure::block_height(
                    &mut measurer,
                    &context,
                    block,
                    width,
                )
                + 8.0;
            if y < end {
                let cut = try_split_block(
                    &context,
                    &mut measurer,
                    block,
                    width,
                    (y - offset).max(0.0),
                    BlockCut::default(),
                )
                .unwrap_or_default();
                return PageAnchor { block: index, cut };
            }
            offset = end;
        }
        PageAnchor {
            block: self.blocks.len().saturating_sub(1),
            cut: BlockCut::default(),
        }
    }
    pub fn scroll_offset_for_anchor(&self, anchor: PageAnchor) -> f32 {
        let context = self.context(self.scroll_height.get().max(1.0));
        let width = (self.scroll_width.get().min(800.0) - 48.0).max(1.0);
        let mut measurer = self.measurer.borrow_mut();
        let before: f32 = self
            .blocks
            .iter()
            .take(anchor.block)
            .map(|block| {
                cosmic_reader_layout::measure::block_height(&mut measurer, &context, block, width)
                    + 8.0
            })
            .sum();
        let within = self
            .blocks
            .get(anchor.block)
            .filter(|_| anchor.cut != BlockCut::default())
            .map_or(0.0, |block| {
                measurer.height(
                    render_block_part(
                        &context,
                        block,
                        BlockCut::default(),
                        Some(anchor.cut),
                        BlockHighlight::None,
                    ),
                    width,
                )
            });
        24.0 + before + within
    }
    fn context(&self, height: f32) -> RenderContext<'_> {
        RenderContext {
            justify_paragraphs: false,
            font_size: self.font_size,
            copy_code_label: self.copy_code_label,
            open_image_label: self.open_image_label,
            open_link_label: self.open_link_label,
            family: font::Family::SansSerif,
            max_image_height: height,
            image_handles: &self.handles,
            inline_image_handles: &self.inline_image_handles,
        }
    }
    fn layout(&self) -> Option<PaginationLayout> {
        let area = self.page_area.get();
        if area.0 <= 0.0 || area.1 <= 0.0 {
            return None;
        }
        let gap = theme::active().cosmic().spacing.space_xxs as f32;
        let (w, h) = page_text_size(area, self.spread.is_dual(self.viewport.get().0), gap, 16.0);
        Some(paginate_blocks(
            &self.blocks,
            h,
            w,
            gap,
            &self.context(h),
            &mut self.measurer.borrow_mut(),
        ))
    }
    pub fn turn_page(&mut self, forward: bool) {
        if let Some(layout) = self.layout() {
            let index = layout.page_at(self.anchor);
            let step = self.spread.step(self.viewport.get().0);
            if let PageTurn::Page(next) = page_turn(index, layout.pages.len(), step, 0, 1, forward)
                && let Some(page) = layout.pages.get(next)
            {
                self.anchor = page.anchor();
            }
        }
    }
    pub fn view(&self) -> Element<'_, ReaderMessage> {
        if self.scrolling {
            return widget::responsive(move |size| {
                self.scroll_width.set(size.width);
                self.scroll_height.set(size.height);
                let context = self.context(size.height.max(1.0));
                let mut column = widget::Column::new().spacing(8).width(Length::Fill);
                for block in &self.blocks {
                    column = column.push(
                        context
                            .render_block(block, BlockHighlight::None)
                            .map(|message| ReaderMessage::Page(PageViewMessage::Block(message))),
                    );
                }
                widget::scrollable(widget::container(column).padding(24).max_width(800))
                    .id(widget::Id::new("markdown-content"))
                    .on_scroll(|viewport| ReaderMessage::Scrolled(viewport.absolute_offset().y))
                    .height(Length::Fill)
                    .into()
            })
            .into();
        }
        PageView {
            blocks: &self.blocks,
            context: self.context(0.0),
            layout: None,
            current_page: 0,
            pending_anchor: Some(self.anchor),
            page_margin: 16.0,
            spread: self.spread,
            viewport_size: &self.viewport,
            page_area: &self.page_area,
            measurer: &self.measurer,
        }
        .view(|_| BlockHighlight::None)
        .map(ReaderMessage::Page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_fragments_distinguish_repeated_headings() {
        let blocks = crate::parse("# Hello, World!\n\n## Hello, World!", &mut |_| None).unwrap();
        let reader = Reader::new(blocks);
        assert_eq!(reader.heading_for_fragment("hello-world"), Some(0));
        assert_eq!(reader.heading_for_fragment("hello-world-1"), Some(1));
        assert_eq!(reader.heading_for_fragment("missing"), None);
    }

    #[test]
    fn duplicate_heading_slugs_do_not_collide_with_existing_suffixes() {
        let blocks = crate::parse("# foo\n\n# foo-1\n\n# foo", &mut |_| None).unwrap();
        let reader = Reader::new(blocks);
        assert_eq!(reader.heading_for_fragment("foo-1"), Some(1));
        assert_eq!(reader.heading_for_fragment("foo-2"), Some(2));
    }

    #[test]
    fn heading_image_uses_alt_text_for_contents_and_fragment() {
        let blocks = crate::parse("# Before ![diagram](a.png) after", &mut |_| None).unwrap();
        let mut reader = Reader::new(blocks);
        assert_eq!(reader.headings().next().unwrap().2, "Before diagram after");
        assert_eq!(reader.heading_for_fragment("before-diagram-after"), Some(0));
        let replacement = crate::parse("# Another ![icon](a.png)", &mut |_| None).unwrap();
        reader.replace_blocks(replacement);
        assert_eq!(reader.headings().next().unwrap().2, "Another icon");
        assert_eq!(reader.heading_for_fragment("another-icon"), Some(0));
    }

    #[test]
    fn headings_inside_blockquotes_have_distinct_navigation_targets() {
        let blocks = crate::parse(
            "> intro\n>\n> ## First\n>\n> body\n>\n> ## Second",
            &mut |_| None,
        )
        .unwrap();
        let reader = Reader::new(blocks);
        let first = reader.anchor_for_fragment("first").unwrap();
        let second = reader.anchor_for_fragment("second").unwrap();
        assert_eq!(first.block, second.block);
        assert!(first.cut < second.cut);
        assert_eq!(reader.headings().count(), 2);
        let blocks = crate::parse("> <p id=\"nested\">inside</p>", &mut |_| None).unwrap();
        let reader = Reader::new(blocks);
        assert!(reader.anchor_for_fragment("nested").is_some());
    }

    #[test]
    fn replacing_blocks_preserves_viewport_measurements() {
        let mut reader = Reader::new(crate::parse("before", &mut |_| None).unwrap());
        reader.viewport.set((900.0, 700.0));
        reader.page_area.set((800.0, 600.0));
        reader.scroll_width.set(750.0);
        reader.scroll_height.set(650.0);
        reader.replace_blocks(crate::parse("after", &mut |_| None).unwrap());
        assert_eq!(reader.viewport.get(), (900.0, 700.0));
        assert_eq!(reader.page_area.get(), (800.0, 600.0));
        assert_eq!(reader.scroll_width.get(), 750.0);
        assert_eq!(reader.scroll_height.get(), 650.0);
    }

    #[test]
    fn deeply_nested_headings_have_distinct_targets() {
        let blocks = crate::parse(
            &format!(
                "> > > ## First\n> > >\n> > > {}\n> > >\n> > > ## Second",
                "text ".repeat(900)
            ),
            &mut |_| None,
        )
        .unwrap();
        let reader = Reader::new(blocks);
        reader.scroll_width.set(600.0);
        reader.scroll_height.set(400.0);
        reader.page_area.set((600.0, 400.0));
        reader.viewport.set((600.0, 400.0));
        let first = reader.anchor_for_fragment("first").unwrap();
        let second = reader.anchor_for_fragment("second").unwrap();
        assert!(first < second);
        assert!(reader.scroll_offset_for_anchor(first) < reader.scroll_offset_for_anchor(second));
        let layout = reader.layout().unwrap();
        assert!(layout.page_at(first) < layout.page_at(second));
    }

    #[test]
    fn older_nested_container_positions_resolve_to_the_same_child() {
        let blocks = crate::parse("> > first\n> >\n> > second", &mut |_| None).unwrap();
        let old = BlockCut {
            child: 0,
            char_offset: 1,
        };
        let normalized = cosmic_reader_layout::pagination::normalize_cut(&blocks[0], old);
        let children = cosmic_reader_layout::render::container_children(&blocks[0]).unwrap();
        assert_eq!(
            cosmic_reader_layout::pagination::container_child_cut(
                &children[0],
                normalized.char_offset
            ),
            BlockCut {
                child: 1,
                char_offset: 0
            }
        );
    }

    #[test]
    fn next_page_does_not_repeat_the_last_page_of_a_spread() {
        let source = (0..20)
            .map(|i| format!("Paragraph {i}: {}\n\n", "words ".repeat(25)))
            .collect::<String>();
        let blocks = crate::parse(&source, &mut |_| None).unwrap();
        let mut reader = Reader::new(blocks);
        reader.page_area.set((600.0, 150.0));
        reader.viewport.set((800.0, 150.0));
        reader.spread = DualPageMode::On;
        let layout = reader.layout().unwrap();
        let count = layout.pages.len();
        assert!(count >= 2);
        let last_spread = if count.is_multiple_of(2) {
            count - 2
        } else {
            count - 1
        };
        reader.anchor = layout.pages[last_spread].anchor();
        let before = reader.anchor;
        reader.turn_page(true);
        assert_eq!(reader.anchor, before);
    }

    #[test]
    fn scroll_and_page_anchors_keep_the_position_within_a_long_paragraph() {
        let blocks = crate::parse(&"A long paragraph. ".repeat(800), &mut |_| None).unwrap();
        let reader = Reader::new(blocks);
        reader.scroll_width.set(600.0);
        reader.scroll_height.set(500.0);
        let anchor = reader.anchor_at_offset(500.0);
        assert_eq!(anchor.block, 0);
        assert!(anchor.cut.char_offset > 0);
        let restored = reader.scroll_offset_for_anchor(anchor);
        assert!(
            (restored - 500.0).abs() < 60.0,
            "restored offset: {restored}"
        );
    }

    #[tokio::test]
    async fn mermaid_diagram_golden() {
        cosmic_golden::init();
        let blocks = crate::parse(
            "```mermaid\nflowchart LR\nA[Start] --> B[End]\n```",
            &mut |_| None,
        )
        .unwrap();
        let reader = Reader::new(blocks);
        cosmic_golden::assert_snapshot!("markdown_mermaid", reader.view(), 700, 300);
    }

    #[tokio::test]
    async fn mermaid_diagram_dark_golden() {
        cosmic_golden::init();
        let palette = crate::diagram::DiagramPalette::from_cosmic(cosmic::Theme::dark().cosmic());
        let blocks = crate::parse_with_palette(
            "```mermaid\nflowchart LR\nA[Start] --> B[End]\n```",
            palette,
            &mut |_| None,
        )
        .unwrap();
        let reader = Reader::new(blocks);
        cosmic_golden::assert_snapshot!("markdown_mermaid_dark", reader.view(), 700, 300);
    }

    #[tokio::test]
    async fn plantuml_diagram_dark_golden() {
        cosmic_golden::init();
        let palette = crate::diagram::DiagramPalette::from_cosmic(cosmic::Theme::dark().cosmic());
        let blocks = crate::parse_with_palette(
            "```plantuml\nAlice -> Bob: hello\nBob --> Alice: hi\n```",
            palette,
            &mut |_| None,
        )
        .unwrap();
        let reader = Reader::new(blocks);
        cosmic_golden::assert_snapshot!("markdown_plantuml_dark", reader.view(), 700, 300);
    }

    #[tokio::test]
    async fn inline_image_layout_goldens() {
        cosmic_golden::init();
        let source = "Before ![check](inline-image.svg) after **bold** and [a link](https://example.com).\n\n[![linked](inline-image.svg)](https://example.com) follows its link.";
        let blocks = crate::parse(source, &mut |_| {
            Some((
                include_bytes!("../../markdown-reader/fixtures/inline-image.svg").to_vec(),
                "image/svg+xml".into(),
            ))
        })
        .unwrap();
        let mut reader = Reader::new(blocks);
        cosmic_golden::assert_snapshot!("markdown_inline_images_scroll", reader.view(), 420, 220);
        reader.scrolling = false;
        reader.spread = DualPageMode::Off;
        cosmic_golden::assert_snapshot!("markdown_inline_images_page", reader.view(), 420, 220);
    }

    #[tokio::test]
    async fn inline_images_in_headings_lists_and_tables_golden() {
        cosmic_golden::init();
        let source = "# Heading ![icon](ok.svg) text\n\n- Before ![icon](ok.svg) after\n- Missing ![unavailable](missing.svg) image\n\n| Column | Value |\n| --- | --- |\n| Before ![icon](ok.svg) after | Text |";
        let blocks = crate::parse(source, &mut |path| {
            (path == "ok.svg").then(|| {
                (
                    include_bytes!("../../markdown-reader/fixtures/inline-image.svg").to_vec(),
                    "image/svg+xml".into(),
                )
            })
        })
        .unwrap();
        let reader = Reader::new(blocks);
        cosmic_golden::assert_snapshot!(
            "markdown_inline_images_containers",
            reader.view(),
            640,
            400
        );
    }

    // Ignored until the reader pins task-list checkbox glyphs. The glyphs come
    // from platform fallback fonts, so this snapshot differs between macOS and
    // Linux. The Markdown reader is not released as a download yet.
    #[tokio::test]
    #[ignore = "task-list glyphs use platform fallback fonts; re-enable when they are pinned"]
    async fn markdown_scroll_golden() {
        cosmic_golden::init();
        let source = include_str!("../../markdown-reader/fixtures/concepts.md");
        let blocks = crate::parse(source, &mut |_| None).unwrap();
        let reader = Reader::new(blocks);
        cosmic_golden::assert_snapshot!("markdown_scroll", reader.view(), 900, 700);
    }

    // Same cause as `markdown_scroll_golden`: the fixture has task-list items.
    #[tokio::test]
    #[ignore = "task-list glyphs use platform fallback fonts; re-enable when they are pinned"]
    async fn markdown_page_golden() {
        cosmic_golden::init();
        let source = include_str!("../../markdown-reader/fixtures/concepts.md");
        let blocks = crate::parse(source, &mut |_| None).unwrap();
        let mut reader = Reader::new(blocks);
        reader.scrolling = false;
        reader.spread = DualPageMode::Off;
        cosmic_golden::assert_snapshot!("markdown_page", reader.view(), 900, 700);
    }
}
