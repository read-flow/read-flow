//! Reusable scrolling and paginated Markdown reading surface.
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;

use cosmic::Element;
use cosmic::iced::Length;
use cosmic::iced::font;
use cosmic::theme;
use cosmic::widget;
use cosmic_epub::measure::BlockMeasurer;
use cosmic_epub::page_view::DualPageMode;
use cosmic_epub::page_view::PageView;
use cosmic_epub::page_view::PageViewMessage;
use cosmic_epub::page_view::page_text_size;
use cosmic_epub::pagination::PageAnchor;
use cosmic_epub::pagination::PaginationLayout;
use cosmic_epub::pagination::paginate_blocks;
use cosmic_epub::render::BlockHighlight;
use cosmic_epub::render::RenderContext;
use epub::ContentBlock;

#[derive(Clone, Debug)]
pub enum ReaderMessage {
    Page(PageViewMessage),
    Scrolled(f32),
}

pub struct Reader {
    blocks: Vec<ContentBlock>,
    handles: HashMap<usize, widget::image::Handle>,
    pub anchor: PageAnchor,
    pub font_size: f32,
    pub spread: DualPageMode,
    pub scrolling: bool,
    pub copy_code_label: fn() -> String,
    viewport: Cell<(f32, f32)>,
    page_area: Cell<(f32, f32)>,
    measurer: RefCell<BlockMeasurer>,
    scroll_width: Cell<f32>,
    scroll_height: Cell<f32>,
}

impl Reader {
    pub fn new(blocks: Vec<ContentBlock>) -> Self {
        let mut handles = HashMap::new();
        cosmic_epub::collect_image_handles(&blocks, &mut handles);
        Self {
            blocks,
            handles,
            anchor: PageAnchor::default(),
            font_size: 16.0,
            spread: DualPageMode::Auto,
            scrolling: true,
            copy_code_label: || "Copy code".into(),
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
    pub fn headings(&self) -> impl Iterator<Item = (usize, u8, &str)> {
        self.blocks
            .iter()
            .enumerate()
            .filter_map(|(index, block)| match block {
                ContentBlock::Heading { level, text, .. } => Some((index, *level, text.as_str())),
                _ => None,
            })
    }
    /// Find a GitHub-style heading fragment, including duplicate suffixes.
    pub fn heading_for_fragment(&self, fragment: &str) -> Option<usize> {
        if let Some(index) = self.blocks.iter().position(|block| {
            matches!(block, ContentBlock::Anchor { id } | ContentBlock::Footnote { id, .. } if id == fragment)
        }) {
            return Some(index);
        }
        let mut seen = HashMap::<String, usize>::new();
        self.headings().find_map(|(index, _, title)| {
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
            let unique = if *count == 0 {
                slug
            } else {
                format!("{slug}-{count}")
            };
            *count += 1;
            (unique == fragment).then_some(index)
        })
    }
    pub fn select_block(&mut self, block: usize) -> f32 {
        self.anchor = PageAnchor {
            block: block.min(self.blocks.len().saturating_sub(1)),
            ..PageAnchor::default()
        };
        let context = self.context(self.scroll_height.get().max(1.0));
        let width = (self.scroll_width.get().min(800.0) - 48.0).max(1.0);
        let mut measurer = self.measurer.borrow_mut();
        24.0 + self
            .blocks
            .iter()
            .take(self.anchor.block)
            .map(|block| {
                cosmic_epub::measure::block_height(&mut measurer, &context, block, width) + 8.0
            })
            .sum::<f32>()
    }
    pub fn block_at_offset(&self, y: f32) -> usize {
        let context = self.context(self.scroll_height.get().max(1.0));
        let width = (self.scroll_width.get().min(800.0) - 48.0).max(1.0);
        let mut measurer = self.measurer.borrow_mut();
        let mut offset = 24.0;
        for (index, block) in self.blocks.iter().enumerate() {
            let end = offset
                + cosmic_epub::measure::block_height(&mut measurer, &context, block, width)
                + 8.0;
            if y < end {
                return index;
            }
            offset = end;
        }
        self.blocks.len().saturating_sub(1)
    }
    fn context(&self, height: f32) -> RenderContext<'_> {
        RenderContext {
            justify_paragraphs: false,
            font_size: self.font_size,
            copy_code_label: self.copy_code_label,
            family: font::Family::SansSerif,
            max_image_height: height,
            image_handles: &self.handles,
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
            let next = if forward {
                index
                    .saturating_add(step)
                    .min(layout.pages.len().saturating_sub(1))
            } else {
                index.saturating_sub(step)
            };
            if let Some(page) = layout.pages.get(next) {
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

    #[tokio::test]
    async fn markdown_layout_goldens() {
        cosmic_golden::init();
        let source = include_str!("../../markdown-reader/fixtures/concepts.md");
        let blocks = crate::parse(source, &mut |_| None).unwrap();
        let mut reader = Reader::new(blocks);
        cosmic_golden::assert_snapshot!("markdown_scroll", reader.view(), 900, 700);
        reader.scrolling = false;
        reader.spread = DualPageMode::Off;
        cosmic_golden::assert_snapshot!("markdown_page", reader.view(), 900, 700);
    }
}
