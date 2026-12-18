//! Inline paragraph geometry, shared by drawing, hit testing and pagination.

use std::collections::HashMap;
use std::sync::Arc;

use cosmic::iced::Rectangle;
use cosmic::iced::advanced::graphics::text::font_system;
use cosmic_text::Buffer;
use cosmic_text::Metrics;
use cosmic_text::Shaping;

use crate::render::BookImage;
use crate::render::RenderMessage;

/// A paragraph component. An image occupies one logical character.
#[derive(Clone, Debug)]
pub enum InlineItem {
    Text(String),
    Prefix(String),
    StyledText(crate::TextSpan),
    Image {
        id: usize,
        width: f32,
        height: f32,
        alt: String,
    },
    Fallback {
        id: usize,
        alt: String,
    },
}

#[derive(Clone, Debug)]
pub struct ImageBounds {
    pub id: usize,
    pub bounds: Rectangle,
}

#[derive(Clone)]
pub struct Decoration {
    bounds: Rectangle,
    color: Option<cosmic::iced::Color>,
    background: bool,
}

/// A wrapped line's logical scalar range and vertical extent.
#[derive(Clone, Debug)]
pub struct LineBounds {
    pub start: usize,
    pub end: usize,
    pub top: f32,
    pub height: f32,
}

#[derive(Clone)]
pub struct InlineLayout {
    /// Keep a strong reference while the renderer uses the weak raw buffer.
    pub buffer: Arc<Buffer>,
    pub images: Vec<ImageBounds>,
    targets: Vec<AccessibleTarget>,
    pub links: Vec<(Rectangle, String)>,
    pub fallbacks: HashMap<usize, Arc<Buffer>>,
    pub decorations: Vec<Decoration>,
    pub lines: Vec<LineBounds>,
    pub height: f32,
}

/// A custom widget whose image painting and hit testing use the same shaped geometry.
pub struct InlineWidget {
    pub items: Vec<InlineItem>,
    pub images: HashMap<usize, (BookImage, Option<String>)>,
    pub fallback_links: HashMap<usize, String>,
    pub open_image_label: String,
    pub open_link_label: String,
    pub font_size: f32,
    pub family: cosmic::iced::font::Family,
    pub alignment: Option<crate::TextAlign>,
    pub max_image_height: f32,
    /// Full-paragraph logical scalar range, bounded by shaped line starts.
    pub source_range: Option<(usize, usize)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Link(String),
    Image(usize),
}

#[derive(Clone)]
struct AccessibleTarget {
    occurrence: usize,
    target: Option<Target>,
    label: String,
    is_text: bool,
    source_start: usize,
    bounds: Vec<Rectangle>,
}

impl AccessibleTarget {
    fn visible_bounds(&self, bounds: Rectangle, top: f32) -> Option<Rectangle> {
        self.bounds
            .iter()
            .filter_map(|r| {
                Rectangle {
                    x: bounds.x + r.x,
                    y: bounds.y + r.y - top,
                    ..*r
                }
                .intersection(&bounds)
            })
            .reduce(|a, b| {
                let x = a.x.min(b.x);
                let y = a.y.min(b.y);
                Rectangle {
                    x,
                    y,
                    width: (a.x + a.width).max(b.x + b.width) - x,
                    height: (a.y + a.height).max(b.y + b.height) - y,
                }
            })
    }

    fn visible_label(&self, range: Option<(usize, usize)>) -> String {
        if !self.is_text {
            return self.label.clone();
        }
        let Some((start, end)) = range else {
            return self.label.clone();
        };
        let start = start.saturating_sub(self.source_start);
        let end = end.saturating_sub(self.source_start);
        self.label
            .chars()
            .skip(start)
            .take(end.saturating_sub(start))
            .collect()
    }
}

struct TargetState {
    occurrence: usize,
    id: cosmic::iced::advanced::widget::Id,
    focused: bool,
}

impl cosmic::iced::advanced::widget::operation::Focusable for TargetState {
    fn is_focused(&self) -> bool {
        self.focused
    }
    fn focus(&mut self) {
        self.focused = true;
    }
    fn unfocus(&mut self) {
        self.focused = false;
    }
}

#[derive(Default)]
struct WidgetState {
    layout: Option<InlineLayout>,
    top: f32,
    pressed: Option<Target>,
    targets: Vec<TargetState>,
}

impl InlineWidget {
    fn activate(
        &self,
        target: Target,
        shell: &mut cosmic::iced::advanced::Shell<'_, RenderMessage>,
    ) {
        match target {
            Target::Link(href) => shell.publish(RenderMessage::FollowLink(href)),
            Target::Image(id) => {
                if let Some((image, _)) = self.images.get(&id) {
                    shell.publish(RenderMessage::OpenImageViewer(image.clone()));
                }
            }
        }
    }

    fn target_at(&self, result: &InlineLayout, x: f32, y: f32) -> Option<Target> {
        if let Some(id) = result.image_at(x, y) {
            if let Some(href) = self.fallback_links.get(&id) {
                return Some(Target::Link(href.clone()));
            }
            return self.images.get(&id).map(|(_, link)| {
                link.as_ref()
                    .map_or(Target::Image(id), |href| Target::Link(href.clone()))
            });
        }
        result
            .link_at(x, y)
            .map(|href| Target::Link(href.to_owned()))
    }
}

impl cosmic::iced::advanced::Widget<RenderMessage, cosmic::Theme, cosmic::Renderer>
    for InlineWidget
{
    fn size(&self) -> cosmic::iced::Size<cosmic::iced::Length> {
        cosmic::iced::Size::new(cosmic::iced::Length::Fill, cosmic::iced::Length::Shrink)
    }

    fn tag(&self) -> cosmic::iced::advanced::widget::tree::Tag {
        cosmic::iced::advanced::widget::tree::Tag::of::<WidgetState>()
    }

    fn state(&self) -> cosmic::iced::advanced::widget::tree::State {
        cosmic::iced::advanced::widget::tree::State::new(WidgetState::default())
    }

    fn layout(
        &mut self,
        tree: &mut cosmic::iced::advanced::widget::Tree,
        _renderer: &cosmic::Renderer,
        limits: &cosmic::iced::advanced::layout::Limits,
    ) -> cosmic::iced::advanced::layout::Node {
        let width = limits.max().width;
        let result = layout_with_font(
            &self.items,
            width,
            self.max_image_height,
            self.font_size,
            self.family,
            self.alignment.as_ref(),
        );
        let mut result = result;
        for target in &mut result.targets {
            if let Some(InlineItem::Image { id, .. } | InlineItem::Fallback { id, .. }) =
                self.items.get(target.occurrence)
            {
                target.target = self
                    .fallback_links
                    .get(id)
                    .cloned()
                    .or_else(|| self.images.get(id).and_then(|(_, link)| link.clone()))
                    .map(Target::Link)
                    .or_else(|| self.images.contains_key(id).then_some(Target::Image(*id)));
                if target.label.trim().is_empty() {
                    target.label = match target.target {
                        Some(Target::Link(_)) => self.open_link_label.clone(),
                        Some(Target::Image(_)) => self.open_image_label.clone(),
                        None => String::new(),
                    };
                }
            }
        }
        let (top, height) = result.vertical_range(self.source_range);
        let state = tree.state.downcast_mut::<WidgetState>();
        state.top = top;
        let visible = Rectangle {
            x: 0.0,
            y: top,
            width,
            height,
        };
        let mut old = std::mem::take(&mut state.targets);
        state.targets = result
            .targets
            .iter()
            .filter(|target| {
                (target.target.is_some() || !target.label.is_empty())
                    && target
                        .bounds
                        .iter()
                        .any(|b| b.intersection(&visible).is_some())
            })
            .map(|target| {
                old.iter()
                    .position(|s| s.occurrence == target.occurrence)
                    .map(|i| old.remove(i))
                    .unwrap_or_else(|| TargetState {
                        occurrence: target.occurrence,
                        id: cosmic::iced::advanced::widget::Id::unique(),
                        focused: false,
                    })
            })
            .collect();
        state.layout = Some(result);
        cosmic::iced::advanced::layout::Node::new(cosmic::iced::Size::new(width, height))
    }

    fn operate(
        &mut self,
        tree: &mut cosmic::iced::advanced::widget::Tree,
        layout: cosmic::iced::advanced::Layout<'_>,
        _renderer: &cosmic::Renderer,
        operation: &mut dyn cosmic::iced::advanced::widget::Operation,
    ) {
        let state = tree.state.downcast_mut::<WidgetState>();
        let Some(result) = state.layout.as_ref() else {
            return;
        };
        for focus in &mut state.targets {
            if let Some(target) = result
                .targets
                .iter()
                .find(|t| t.occurrence == focus.occurrence && t.target.is_some())
            {
                if let Some(bounds) = target.visible_bounds(layout.bounds(), state.top) {
                    operation.focusable(Some(&focus.id.clone()), bounds, focus);
                }
            }
        }
    }

    fn draw(
        &self,
        tree: &cosmic::iced::advanced::widget::Tree,
        renderer: &mut cosmic::Renderer,
        _theme: &cosmic::Theme,
        style: &cosmic::iced::advanced::renderer::Style,
        layout: cosmic::iced::advanced::Layout<'_>,
        _cursor: cosmic::iced::mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use cosmic::iced::advanced::Renderer as _;
        use cosmic::iced::advanced::graphics::text::Renderer as _;
        use cosmic::iced::advanced::image::Renderer as _;
        use cosmic::iced::advanced::svg::Renderer as _;
        let state = tree.state.downcast_ref::<WidgetState>();
        let Some(result) = state.layout.as_ref() else {
            return;
        };
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let draw_decoration = |renderer: &mut cosmic::Renderer, decoration: &Decoration| {
            let rect = Rectangle {
                x: bounds.x + decoration.bounds.x,
                y: bounds.y + decoration.bounds.y - state.top,
                ..decoration.bounds
            };
            if let Some(rect) = rect.intersection(&clip) {
                renderer.fill_quad(
                    cosmic::iced::advanced::renderer::Quad {
                        bounds: rect,
                        ..Default::default()
                    },
                    decoration.color.unwrap_or(style.text_color),
                );
            }
        };
        for decoration in result.decorations.iter().filter(|d| d.background) {
            draw_decoration(renderer, decoration);
        }
        let text_position = cosmic::iced::Point::new(bounds.x, bounds.y - state.top);
        renderer.fill_raw(cosmic::iced::advanced::graphics::text::Raw {
            buffer: Arc::downgrade(&result.buffer),
            position: text_position,
            color: style.text_color,
            clip_bounds: clip,
        });
        for decoration in result.decorations.iter().filter(|d| !d.background) {
            draw_decoration(renderer, decoration);
        }
        for focus in state.targets.iter().filter(|s| s.focused) {
            if let Some(target) = result
                .targets
                .iter()
                .find(|t| t.occurrence == focus.occurrence)
            {
                for rect in &target.bounds {
                    let rect = Rectangle {
                        x: bounds.x + rect.x,
                        y: bounds.y + rect.y - state.top,
                        ..*rect
                    };
                    if let Some(rect) = rect.intersection(&clip) {
                        renderer.fill_quad(
                            cosmic::iced::advanced::renderer::Quad {
                                bounds: rect,
                                border: cosmic::iced::Border {
                                    color: style.text_color,
                                    width: 2.0,
                                    ..Default::default()
                                },
                                ..Default::default()
                            },
                            cosmic::iced::Color::TRANSPARENT,
                        );
                    }
                }
            }
        }
        for image in &result.images {
            let rect = Rectangle {
                x: bounds.x + image.bounds.x,
                y: bounds.y + image.bounds.y - state.top,
                ..image.bounds
            };
            if let Some(alt) = result.fallbacks.get(&image.id) {
                if let Some(alt_clip) = rect.intersection(&clip) {
                    renderer.fill_raw(cosmic::iced::advanced::graphics::text::Raw {
                        buffer: Arc::downgrade(alt),
                        position: rect.position(),
                        color: style.text_color,
                        clip_bounds: alt_clip,
                    });
                }
                continue;
            }
            let Some((source, _)) = self.images.get(&image.id) else {
                continue;
            };
            match source {
                BookImage::Raster { handle, .. } => renderer.draw_image(
                    cosmic::iced::advanced::image::Image::new(handle.clone()),
                    rect,
                    clip,
                ),
                BookImage::Svg(handle) => renderer.draw_svg(
                    cosmic::iced::advanced::svg::Svg::new(handle.clone()),
                    rect,
                    clip,
                ),
            }
        }
    }

    fn update(
        &mut self,
        tree: &mut cosmic::iced::advanced::widget::Tree,
        event: &cosmic::iced::Event,
        layout: cosmic::iced::advanced::Layout<'_>,
        cursor: cosmic::iced::mouse::Cursor,
        _renderer: &cosmic::Renderer,
        _clipboard: &mut dyn cosmic::iced::advanced::Clipboard,
        shell: &mut cosmic::iced::advanced::Shell<'_, RenderMessage>,
        viewport: &Rectangle,
    ) {
        if let cosmic::iced::Event::Keyboard(cosmic::iced::keyboard::Event::KeyPressed {
            key,
            ..
        }) = event
        {
            if matches!(
                key,
                cosmic::iced::keyboard::Key::Named(cosmic::iced::keyboard::key::Named::Enter)
            ) || matches!(key, cosmic::iced::keyboard::Key::Character(c) if c.as_str() == " ")
            {
                let state = tree.state.downcast_ref::<WidgetState>();
                if let Some(target) = state
                    .targets
                    .iter()
                    .find(|s| s.focused)
                    .and_then(|s| {
                        state
                            .layout
                            .as_ref()?
                            .targets
                            .iter()
                            .find(|t| t.occurrence == s.occurrence)
                    })
                    .and_then(|t| t.target.clone())
                {
                    self.activate(target, shell);
                    shell.capture_event();
                }
            }
            return;
        }
        if let cosmic::iced::Event::A11y(id, request) = event {
            let state = tree.state.downcast_ref::<WidgetState>();
            if request.action == iced_accessibility::accesskit::Action::Click {
                if let Some(target) = state
                    .targets
                    .iter()
                    .find(|s| &s.id == id)
                    .and_then(|s| {
                        state
                            .layout
                            .as_ref()?
                            .targets
                            .iter()
                            .find(|t| t.occurrence == s.occurrence)
                    })
                    .and_then(|t| t.target.clone())
                {
                    self.activate(target, shell);
                    shell.capture_event();
                }
            }
            return;
        }
        let pressed = matches!(
            event,
            cosmic::iced::Event::Mouse(cosmic::iced::mouse::Event::ButtonPressed(
                cosmic::iced::mouse::Button::Left
            ))
        );
        let released = matches!(
            event,
            cosmic::iced::Event::Mouse(cosmic::iced::mouse::Event::ButtonReleased(
                cosmic::iced::mouse::Button::Left
            ))
        );
        if !pressed && !released {
            return;
        }
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<WidgetState>();
        let target = cursor
            .position()
            .filter(|point| viewport.contains(*point) && bounds.contains(*point))
            .and_then(|point| {
                state.layout.as_ref().and_then(|result| {
                    self.target_at(result, point.x - bounds.x, point.y - bounds.y + state.top)
                })
            });
        if pressed {
            state.pressed = target;
            if state.pressed.is_some() {
                shell.capture_event();
            }
        } else if let Some(old) = state.pressed.take() {
            if Some(&old) == target.as_ref() {
                self.activate(old, shell);
            }
            shell.capture_event();
        }
    }

    fn a11y_nodes(
        &self,
        layout: cosmic::iced::advanced::Layout<'_>,
        tree: &cosmic::iced::advanced::widget::Tree,
        _cursor: cosmic::iced::mouse::Cursor,
    ) -> iced_accessibility::A11yTree {
        use iced_accessibility::accesskit::Action;
        use iced_accessibility::accesskit::Node;
        use iced_accessibility::accesskit::Rect;
        use iced_accessibility::accesskit::Role;
        let state = tree.state.downcast_ref::<WidgetState>();
        let Some(result) = &state.layout else {
            return iced_accessibility::A11yTree::default();
        };
        let bounds = layout.bounds();
        iced_accessibility::A11yTree::join(state.targets.iter().filter_map(|focus| {
            let target = result
                .targets
                .iter()
                .find(|t| t.occurrence == focus.occurrence)?;
            let rect = target.visible_bounds(bounds, state.top)?;
            let mut node = Node::new(match target.target {
                Some(Target::Link(_)) => Role::Link,
                Some(Target::Image(_)) => Role::Button,
                None if target.is_text => Role::Label,
                None => Role::Image,
            });
            node.set_label(target.visible_label(self.source_range));
            node.set_bounds(Rect::new(
                rect.x as f64,
                rect.y as f64,
                (rect.x + rect.width) as f64,
                (rect.y + rect.height) as f64,
            ));
            if target.target.is_some() {
                node.add_action(Action::Focus);
                node.add_action(Action::Click);
            }
            Some(iced_accessibility::A11yTree::leaf(node, focus.id.clone()))
        }))
    }

    fn mouse_interaction(
        &self,
        tree: &cosmic::iced::advanced::widget::Tree,
        layout: cosmic::iced::advanced::Layout<'_>,
        cursor: cosmic::iced::mouse::Cursor,
        viewport: &Rectangle,
        _renderer: &cosmic::Renderer,
    ) -> cosmic::iced::mouse::Interaction {
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<WidgetState>();
        let target = cursor
            .position()
            .filter(|point| viewport.contains(*point) && bounds.contains(*point))
            .and_then(|point| {
                state.layout.as_ref().and_then(|result| {
                    self.target_at(result, point.x - bounds.x, point.y - bounds.y + state.top)
                })
            });
        if target.is_some() {
            cosmic::iced::mouse::Interaction::Pointer
        } else {
            cosmic::iced::mouse::Interaction::default()
        }
    }
}

impl InlineLayout {
    /// Vertical portion of the original shaped paragraph for page-boundary cuts.
    pub fn vertical_range(&self, range: Option<(usize, usize)>) -> (f32, f32) {
        let Some((start, end)) = range else {
            return (0.0, self.height);
        };
        let Some(first) = self
            .lines
            .iter()
            .find(|line| line.end > start || line.start == start)
        else {
            return (self.height, 0.0);
        };
        let bottom = self
            .lines
            .iter()
            .take_while(|line| line.start < end)
            .last()
            .map_or(first.top, |line| line.top + line.height);
        (first.top, (bottom - first.top).max(0.0))
    }
    /// Return the image under a position relative to the paragraph.
    pub fn image_at(&self, x: f32, y: f32) -> Option<usize> {
        self.images
            .iter()
            .find(|image| image.bounds.contains(cosmic::iced::Point::new(x, y)))
            .map(|image| image.id)
    }

    pub fn link_at(&self, x: f32, y: f32) -> Option<&str> {
        self.links
            .iter()
            .find(|(bounds, _)| bounds.contains(cosmic::iced::Point::new(x, y)))
            .map(|(_, href)| href.as_str())
    }
}

/// Size without upscaling, preserving the natural aspect ratio.
pub fn fit_image(width: f32, height: f32, max_width: f32, max_height: f32) -> (f32, f32) {
    if width <= 0.0 || height <= 0.0 || max_width <= 0.0 || max_height <= 0.0 {
        return (0.0, 0.0);
    }
    let scale = (max_width / width).min(max_height / height).min(1.0);
    (
        (width * scale).min(max_width),
        (height * scale).min(max_height),
    )
}

/// Shape inline content in the renderer's font system.
pub fn layout(
    items: &[InlineItem],
    width: f32,
    max_image_height: f32,
    font_size: f32,
) -> InlineLayout {
    layout_with_font(
        items,
        width,
        max_image_height,
        font_size,
        cosmic::iced::font::Family::SansSerif,
        None,
    )
}

pub fn layout_with_font(
    items: &[InlineItem],
    width: f32,
    max_image_height: f32,
    font_size: f32,
    family: cosmic::iced::font::Family,
    alignment: Option<&crate::TextAlign>,
) -> InlineLayout {
    let mut system = font_system().write().expect("font system lock");
    let metrics = Metrics::new(font_size, font_size * 1.4);
    let base = cosmic::iced::advanced::graphics::text::to_attributes(cosmic::iced::Font {
        family,
        ..cosmic::iced::Font::default()
    });
    let mut probe = Buffer::new(system.raw(), metrics);
    probe.set_size(Some(width), None);
    probe.set_rich_text([("\u{fffc}", base.clone())], &base, Shaping::Advanced, None);
    probe.shape_until_scroll(system.raw(), false);
    let advance = probe
        .layout_runs()
        .next()
        .and_then(|run| run.glyphs.first())
        .map_or(0.0, |glyph| glyph.w);
    let prefix_width = if let Some(InlineItem::Prefix(prefix)) = items.first() {
        let mut prefix_buffer = Buffer::new(system.raw(), metrics);
        prefix_buffer.set_size(None, None);
        prefix_buffer.set_rich_text(
            [(prefix.as_str(), base.clone())],
            &base,
            Shaping::Advanced,
            None,
        );
        prefix_buffer.shape_until_scroll(system.raw(), false);
        cosmic::iced::advanced::graphics::text::measure(&prefix_buffer)
            .0
            .width
    } else {
        0.0
    };
    let mut sizes = HashMap::new();
    let mut fallbacks = HashMap::new();
    let mut link_metadata = HashMap::new();
    let mut styled_metadata = HashMap::new();
    let spans: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(index, item)| match item {
            InlineItem::Text(text) | InlineItem::Prefix(text) => {
                (text.as_str(), base.clone().metadata(index + 1))
            }
            InlineItem::StyledText(span) => {
                styled_metadata.insert(index + 1, span);
                let mut attrs = base.clone().metadata(index + 1);
                if span.style.bold {
                    attrs = attrs.weight(cosmic_text::Weight::BOLD);
                }
                if span.style.italic {
                    attrs = attrs.style(cosmic_text::Style::Italic);
                }
                if span.style.monospaced {
                    attrs = attrs.family(cosmic_text::Family::Monospace);
                }
                if span.style.underline {
                    attrs = attrs.underline(cosmic_text::UnderlineStyle::Single);
                }
                if span.style.strikethrough {
                    attrs = attrs.strikethrough();
                }
                if let Some([r, g, b]) = span.color {
                    attrs = attrs.color(cosmic_text::Color::rgb(r, g, b));
                } else if span.link.is_some() {
                    let color: cosmic::iced::Color =
                        cosmic::theme::active().cosmic().accent_color().into();
                    let [r, g, b, a] = color.into_rgba8();
                    attrs = attrs.color(cosmic_text::Color::rgba(r, g, b, a));
                } else if span.style.monospaced {
                    let color: cosmic::iced::Color =
                        cosmic::theme::active().cosmic().secondary(false).on.into();
                    let [r, g, b, a] = color.into_rgba8();
                    attrs = attrs.color(cosmic_text::Color::rgba(r, g, b, a));
                }
                if let Some(scale) = span.font_size_em {
                    attrs = attrs.metrics(Metrics::new(
                        font_size * scale,
                        metrics.line_height.max(font_size * scale * 1.4),
                    ));
                }
                if let Some(link) = &span.link {
                    link_metadata.insert(index + 1, link);
                }
                (span.text.as_str(), attrs)
            }
            InlineItem::Image {
                id,
                width: image_width,
                height: image_height,
                ..
            } => {
                let max_width = if index == 1 {
                    (width - prefix_width).max(0.0)
                } else {
                    width
                };
                let (w, h) = fit_image(*image_width, *image_height, max_width, max_image_height);
                sizes.insert(index + 1, (*id, w, h));
                (
                    "\u{fffc}",
                    base.clone()
                        .metadata(index + 1)
                        .letter_spacing((w - advance) / font_size)
                        .metrics(Metrics::new(font_size, metrics.line_height.max(h)))
                        .color(cosmic_text::Color::rgba(0, 0, 0, 0)),
                )
            }
            InlineItem::Fallback { id, alt } => {
                let mut alt_buffer = Buffer::new(system.raw(), metrics);
                let max_width = (if index == 1 {
                    width - prefix_width
                } else {
                    width
                })
                .min(200.0)
                .max(0.0);
                alt_buffer.set_size(Some(max_width), None);
                alt_buffer.set_rich_text(
                    [(alt.as_str(), base.clone())],
                    &base,
                    Shaping::Advanced,
                    None,
                );
                alt_buffer.shape_until_scroll(system.raw(), false);
                let (size, _) = cosmic::iced::advanced::graphics::text::measure(&alt_buffer);
                let w = size.width.min(max_width);
                let h = size.height.min(max_image_height.max(0.0));
                sizes.insert(index + 1, (*id, w, h));
                fallbacks.insert(*id, Arc::new(alt_buffer));
                (
                    "\u{fffc}",
                    base.clone()
                        .metadata(index + 1)
                        .letter_spacing((w - advance) / font_size)
                        .metrics(Metrics::new(font_size, metrics.line_height.max(h)))
                        .color(cosmic_text::Color::rgba(0, 0, 0, 0)),
                )
            }
        })
        .collect();
    let mut buffer = Buffer::new(system.raw(), metrics);
    buffer.set_size(Some(width), None);
    let align = Some(match alignment.unwrap_or(&crate::TextAlign::Left) {
        crate::TextAlign::Left => cosmic_text::Align::Left,
        crate::TextAlign::Center => cosmic_text::Align::Center,
        crate::TextAlign::Right => cosmic_text::Align::Right,
        crate::TextAlign::Justify => cosmic_text::Align::Justified,
    });
    buffer.set_rich_text(spans, &base, Shaping::Advanced, align);
    buffer.shape_until_scroll(system.raw(), false);
    let text: String = items
        .iter()
        .map(|item| match item {
            InlineItem::Text(text) | InlineItem::Prefix(text) => text.as_str(),
            InlineItem::StyledText(span) => span.text.as_str(),
            InlineItem::Image { .. } | InlineItem::Fallback { .. } => "\u{fffc}",
        })
        .collect();
    let text_start = text.as_ptr() as usize;
    let line_starts: Vec<usize> = cosmic_text::BidiParagraphs::new(&text)
        .map(|line| line.as_ptr() as usize - text_start)
        .collect();
    let mut images = Vec::new();
    let mut links = Vec::new();
    let mut target_bounds: HashMap<usize, Vec<Rectangle>> = HashMap::new();
    let mut decorations = Vec::new();
    let mut lines = Vec::new();
    let mut height: f32 = 0.0;
    for run in buffer.layout_runs() {
        height = height.max(run.line_top + run.line_height);
        let line_start = line_starts.get(run.line_i).copied().unwrap_or(text.len());
        let first = run
            .glyphs
            .iter()
            .map(|glyph| glyph.start)
            .min()
            .unwrap_or(0);
        let last = run
            .glyphs
            .iter()
            .map(|glyph| glyph.end)
            .max()
            .unwrap_or(first);
        let start = text[..(line_start + first).min(text.len())].chars().count();
        let end = text[..(line_start + last).min(text.len())].chars().count();
        lines.push(LineBounds {
            start,
            end,
            top: run.line_top,
            height: run.line_height,
        });
        for glyph in run.glyphs {
            if glyph.metadata > 0 {
                let rect = if let Some((_, w, h)) = sizes.get(&glyph.metadata) {
                    Rectangle {
                        x: glyph.x,
                        y: run.line_top + (run.line_height - h) / 2.0,
                        width: *w,
                        height: *h,
                    }
                } else {
                    Rectangle {
                        x: glyph.x,
                        y: run.line_top,
                        width: glyph.w,
                        height: run.line_height,
                    }
                };
                target_bounds
                    .entry(glyph.metadata - 1)
                    .or_default()
                    .push(rect);
            }
            if let Some((id, w, h)) = sizes.get(&glyph.metadata) {
                images.push(ImageBounds {
                    id: *id,
                    bounds: Rectangle {
                        x: glyph.x,
                        y: run.line_top + (run.line_height - h) / 2.0,
                        width: *w,
                        height: *h,
                    },
                });
            }
            if let Some(href) = link_metadata.get(&glyph.metadata) {
                links.push((
                    Rectangle {
                        x: glyph.x,
                        y: run.line_top,
                        width: glyph.w,
                        height: run.line_height,
                    },
                    (*href).clone(),
                ));
            }
            if let Some(span) = styled_metadata.get(&glyph.metadata) {
                let color = glyph.color_opt.map(|c| {
                    cosmic::iced::Color::from_rgba8(c.r(), c.g(), c.b(), c.a() as f32 / 255.0)
                });
                let thickness = (glyph.font_size / 16.0).max(1.0);
                if span.style.monospaced {
                    let bg: cosmic::iced::Color = cosmic::theme::active()
                        .cosmic()
                        .secondary(false)
                        .base
                        .into();
                    decorations.push(Decoration {
                        bounds: Rectangle {
                            x: glyph.x,
                            y: run.line_top,
                            width: glyph.w,
                            height: run.line_height,
                        },
                        color: Some(bg),
                        background: true,
                    });
                }
                if span.style.underline {
                    decorations.push(Decoration {
                        bounds: Rectangle {
                            x: glyph.x,
                            y: run.line_y + thickness,
                            width: glyph.w,
                            height: thickness,
                        },
                        color,
                        background: false,
                    });
                }
                if span.style.strikethrough {
                    decorations.push(Decoration {
                        bounds: Rectangle {
                            x: glyph.x,
                            y: run.line_y - glyph.font_size * 0.3,
                            width: glyph.w,
                            height: thickness,
                        },
                        color,
                        background: false,
                    });
                }
            }
        }
    }
    let mut source_start = 0;
    let targets = items
        .iter()
        .enumerate()
        .filter_map(|(occurrence, item)| {
            let (target, label, is_text, length) = match item {
                InlineItem::Text(text) | InlineItem::Prefix(text) => {
                    (None, text.clone(), true, text.chars().count())
                }
                InlineItem::StyledText(span) => (
                    span.link.as_ref().map(|link| Target::Link(link.clone())),
                    span.text.clone(),
                    true,
                    span.text.chars().count(),
                ),
                InlineItem::Image { id, alt, .. } => {
                    (Some(Target::Image(*id)), alt.clone(), false, 1)
                }
                InlineItem::Fallback { alt, .. } => (None, alt.clone(), false, 1),
            };
            let start = source_start;
            source_start += length;
            let bounds = target_bounds.remove(&occurrence)?;
            Some(AccessibleTarget {
                occurrence,
                target,
                label,
                is_text,
                source_start: start,
                bounds,
            })
        })
        .collect();
    InlineLayout {
        targets,
        buffer: Arc::new(buffer),
        images,
        links,
        fallbacks,
        decorations,
        lines,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_size_preserves_ratio_without_upscaling() {
        assert_eq!(fit_image(100.0, 50.0, 200.0, 200.0), (100.0, 50.0));
        assert_eq!(fit_image(400.0, 200.0, 100.0, 100.0), (100.0, 50.0));
        assert_eq!(fit_image(100.0, 400.0, 100.0, 100.0), (25.0, 100.0));
    }

    #[test]
    fn tall_image_is_contained_in_line_and_hit_tested() {
        let result = layout(
            &[
                InlineItem::Text("a ".into()),
                InlineItem::Image {
                    id: 17,
                    width: 40.0,
                    height: 300.0,
                    alt: String::new(),
                },
                InlineItem::Text(" b".into()),
            ],
            100.0,
            80.0,
            16.0,
        );
        let bounds = result.images[0].bounds;
        assert!(bounds.y >= 0.0 && bounds.y + bounds.height <= result.height);
        assert!(bounds.height <= 80.0);
        assert_eq!(
            result.image_at(
                bounds.x + bounds.width / 2.0,
                bounds.y + bounds.height / 2.0
            ),
            Some(17)
        );
        assert_eq!(result.image_at(0.0, result.height + 1.0), None);
    }

    #[test]
    fn wrapped_rtl_lines_have_logical_scalar_ranges() {
        let items = [
            InlineItem::Text("שלום עולם ".into()),
            InlineItem::Image {
                id: 1,
                width: 40.0,
                height: 30.0,
                alt: String::new(),
            },
            InlineItem::Text(" 🙂 ending".into()),
        ];
        let result = layout(&items, 70.0, 100.0, 16.0);
        assert!(result.lines.len() > 1);
        assert!(result.lines.iter().all(|line| line.start <= line.end));
        assert!(
            result
                .lines
                .windows(2)
                .all(|pair| pair[0].start <= pair[1].start),
            "{:?}",
            result.lines
        );
        assert_eq!(
            result.lines.last().unwrap().end,
            "שלום עולם \u{fffc} 🙂 ending".chars().count()
        );
    }

    #[test]
    fn unicode_paragraph_separators_use_original_byte_positions() {
        let result = layout(
            &[InlineItem::Text("a\u{2029}é🙂".into())],
            300.0,
            100.0,
            16.0,
        );
        assert_eq!(result.lines.len(), 2);
        assert_eq!(result.lines[1].start, 2);
        assert_eq!(result.lines[1].end, 4);
    }

    #[test]
    fn styled_link_retains_font_attributes_and_hit_bounds() {
        let span = crate::TextSpan {
            text: "link".into(),
            style: crate::InlineStyle {
                bold: true,
                italic: true,
                ..Default::default()
            },
            link: Some("https://example.com".into()),
            color: Some([10, 20, 30]),
            font_size_em: Some(1.5),
            image: None,
            origins: Vec::new(),
        };
        let result = layout(&[InlineItem::StyledText(span)], 300.0, 100.0, 16.0);
        let glyph = &result.buffer.layout_runs().next().unwrap().glyphs[0];
        assert_eq!(glyph.font_weight, cosmic_text::Weight::BOLD);
        assert_eq!(glyph.font_size, 24.0);
        let bounds = result.links[0].0;
        assert_eq!(
            result.link_at(
                bounds.x + bounds.width / 2.0,
                bounds.y + bounds.height / 2.0
            ),
            Some("https://example.com")
        );
    }

    #[test]
    fn fallback_is_a_single_logical_scalar_with_bounded_display() {
        let result = layout(
            &[
                InlineItem::Text("A".into()),
                InlineItem::Fallback {
                    id: 2,
                    alt: "long alternate text ".repeat(20),
                },
                InlineItem::Text("Z".into()),
            ],
            90.0,
            40.0,
            16.0,
        );
        assert_eq!(result.lines.last().unwrap().end, 3);
        let fallback = result.images.iter().find(|image| image.id == 2).unwrap();
        assert!(fallback.bounds.width <= 90.0 && fallback.bounds.height <= 40.0);
        assert!(result.fallbacks.contains_key(&2));
    }

    #[test]
    fn page_range_retains_full_bidi_layout() {
        let text = "שלום עולם abc def ghi jkl";
        let full = layout(&[InlineItem::Text(text.into())], 70.0, 100.0, 16.0);
        let start = full.lines[1].start;
        let full_run = full.buffer.layout_runs().nth(1).unwrap();
        assert!(full_run.rtl);
        let (top, height) = full.vertical_range(Some((start, text.chars().count())));
        assert_eq!(top, full_run.line_top);
        assert!(height > 0.0);
    }

    #[test]
    fn image_position_respects_right_alignment() {
        let items = [InlineItem::Image {
            id: 1,
            width: 30.0,
            height: 20.0,
            alt: String::new(),
        }];
        let left = layout_with_font(
            &items,
            100.0,
            100.0,
            16.0,
            cosmic::iced::font::Family::SansSerif,
            Some(&crate::TextAlign::Left),
        );
        let right = layout_with_font(
            &items,
            100.0,
            100.0,
            16.0,
            cosmic::iced::font::Family::SansSerif,
            Some(&crate::TextAlign::Right),
        );
        assert!(right.images[0].bounds.x > left.images[0].bounds.x + 50.0);
    }

    #[test]
    fn widget_activates_link_only_on_matching_release() {
        use cosmic::iced::Event;
        use cosmic::iced::Point;
        use cosmic::iced::Size;
        use cosmic::iced::advanced::Widget;
        use cosmic::iced::advanced::layout::Layout;
        use cosmic::iced::advanced::layout::Node;
        use cosmic::iced::advanced::widget::Tree;
        use cosmic::iced::mouse;

        let mut widget = InlineWidget {
            items: vec![InlineItem::Fallback {
                id: 1,
                alt: "image".into(),
            }],
            images: HashMap::new(),
            open_image_label: "Open image".into(),
            open_link_label: "Open link".into(),
            fallback_links: [(1, "https://example.com".into())].into_iter().collect(),
            font_size: 16.0,
            family: cosmic::iced::font::Family::SansSerif,
            alignment: None,
            max_image_height: 100.0,
            source_range: None,
        };
        let result = layout(&widget.items, 100.0, 100.0, 16.0);
        let hit = result.images[0].bounds;
        let inside = mouse::Cursor::Available(Point::new(
            hit.x + hit.width / 2.0,
            hit.y + hit.height / 2.0,
        ));
        let outside = mouse::Cursor::Available(Point::new(99.0, 99.0));
        let node = Node::new(Size::new(100.0, 100.0));
        let viewport = Rectangle {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        };
        let as_widget: &dyn Widget<RenderMessage, cosmic::Theme, cosmic::Renderer> = &widget;
        let mut tree = Tree::new(as_widget);
        tree.state.downcast_mut::<WidgetState>().layout = Some(result);
        let renderer = crate::measure::headless_renderer();
        let mut clipboard = cosmic::iced::advanced::clipboard::Null;
        let mut messages = Vec::new();
        let mut shell = cosmic::iced::advanced::Shell::new(&mut messages);
        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
        widget.update(
            &mut tree,
            &press,
            Layout::new(&node),
            inside,
            &renderer,
            &mut clipboard,
            &mut shell,
            &viewport,
        );
        widget.update(
            &mut tree,
            &release,
            Layout::new(&node),
            outside,
            &renderer,
            &mut clipboard,
            &mut shell,
            &viewport,
        );
        assert!(shell.is_empty());
        widget.update(
            &mut tree,
            &press,
            Layout::new(&node),
            inside,
            &renderer,
            &mut clipboard,
            &mut shell,
            &viewport,
        );
        widget.update(
            &mut tree,
            &release,
            Layout::new(&node),
            inside,
            &renderer,
            &mut clipboard,
            &mut shell,
            &viewport,
        );
        drop(shell);
        assert!(
            matches!(&messages[..], [RenderMessage::FollowLink(href)] if href == "https://example.com")
        );
    }
    #[test]
    fn accessible_link_has_label_focus_and_keyboard_activation() {
        use cosmic::iced::Event;
        use cosmic::iced::Size;
        use cosmic::iced::advanced::Widget;
        use cosmic::iced::advanced::layout::Layout;
        use cosmic::iced::advanced::layout::Limits;
        use cosmic::iced::advanced::widget::Tree;
        use cosmic::iced::advanced::widget::operation;
        use cosmic::iced::keyboard;
        use cosmic::iced::mouse;

        let mut widget = InlineWidget {
            items: vec![InlineItem::Fallback {
                id: 1,
                alt: "A diagram".into(),
            }],
            images: HashMap::new(),
            open_image_label: "Open image".into(),
            open_link_label: "Open link".into(),
            fallback_links: [(1, "chapter.html".into())].into_iter().collect(),
            font_size: 16.0,
            family: cosmic::iced::font::Family::SansSerif,
            alignment: None,
            max_image_height: 100.0,
            source_range: None,
        };
        let as_widget: &dyn Widget<RenderMessage, cosmic::Theme, cosmic::Renderer> = &widget;
        let mut tree = Tree::new(as_widget);
        let renderer = crate::measure::headless_renderer();
        let node = widget.layout(
            &mut tree,
            &renderer,
            &Limits::new(Size::ZERO, Size::new(100.0, 100.0)),
        );
        let layout = Layout::new(&node);
        let accessibility = widget.a11y_nodes(layout, &tree, mouse::Cursor::Unavailable);
        assert_eq!(accessibility.root().len(), 1);
        assert_eq!(accessibility.root()[0].node().label(), Some("A diagram"));
        assert_eq!(
            accessibility.root()[0].node().role(),
            iced_accessibility::accesskit::Role::Link
        );
        let id = tree.state.downcast_ref::<WidgetState>().targets[0]
            .id
            .clone();
        widget.operate(
            &mut tree,
            layout,
            &renderer,
            &mut operation::focusable::focus(id.clone()),
        );
        assert!(tree.state.downcast_ref::<WidgetState>().targets[0].focused);
        let key = keyboard::Key::Named(keyboard::key::Named::Enter);
        let event = Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: keyboard::key::Physical::Unidentified(
                keyboard::key::NativeCode::Unidentified,
            ),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::default(),
            text: None,
            repeat: false,
        });
        let mut messages = Vec::new();
        let mut shell = cosmic::iced::advanced::Shell::new(&mut messages);
        let mut clipboard = cosmic::iced::advanced::clipboard::Null;
        widget.update(
            &mut tree,
            &event,
            layout,
            mouse::Cursor::Unavailable,
            &renderer,
            &mut clipboard,
            &mut shell,
            &node.bounds(),
        );
        assert!(shell.is_event_captured());
        let event = Event::A11y(
            id.clone(),
            iced_accessibility::accesskit::ActionRequest {
                action: iced_accessibility::accesskit::Action::Click,
                target_tree: iced_accessibility::accesskit::TreeId::ROOT,
                target_node: iced_accessibility::A11yId::from(id).into(),
                data: None,
            },
        );
        widget.update(
            &mut tree,
            &event,
            layout,
            mouse::Cursor::Unavailable,
            &renderer,
            &mut clipboard,
            &mut shell,
            &node.bounds(),
        );
        drop(shell);
        assert!(
            matches!(&messages[..], [RenderMessage::FollowLink(a), RenderMessage::FollowLink(b)] if a == "chapter.html" && b == "chapter.html")
        );
    }

    #[test]
    fn image_alt_and_text_link_label_are_preserved_per_occurrence() {
        let span = crate::TextSpan {
            text: "Read more".into(),
            link: Some("chapter.html".into()),
            style: Default::default(),
            color: None,
            font_size_em: None,
            image: None,
            origins: Vec::new(),
        };
        let result = layout(
            &[
                InlineItem::Image {
                    id: 1,
                    width: 20.0,
                    height: 20.0,
                    alt: "A diagram".into(),
                },
                InlineItem::StyledText(span),
                InlineItem::Image {
                    id: 1,
                    width: 20.0,
                    height: 20.0,
                    alt: "Another diagram".into(),
                },
            ],
            300.0,
            100.0,
            16.0,
        );
        assert_eq!(
            result
                .targets
                .iter()
                .map(|t| (t.occurrence, t.label.as_str()))
                .collect::<Vec<_>>(),
            vec![(0, "A diagram"), (1, "Read more"), (2, "Another diagram")]
        );
    }

    #[test]
    fn page_fragment_only_exposes_targets_in_its_visible_lines() {
        use cosmic::iced::Size;
        use cosmic::iced::advanced::Widget;
        use cosmic::iced::advanced::layout::Layout;
        use cosmic::iced::advanced::layout::Limits;
        use cosmic::iced::advanced::widget::Tree;
        use cosmic::iced::mouse;
        let items = vec![
            InlineItem::Fallback {
                id: 1,
                alt: "first".into(),
            },
            InlineItem::Text("\n".into()),
            InlineItem::Fallback {
                id: 2,
                alt: "second".into(),
            },
        ];
        let full = layout(&items, 100.0, 100.0, 16.0);
        assert!(full.lines.len() >= 2);
        let range = Some((full.lines[0].start, full.lines[0].end));
        let mut widget = InlineWidget {
            items,
            images: HashMap::new(),
            open_image_label: "Open image".into(),
            open_link_label: "Open link".into(),
            fallback_links: [(1, "one".into()), (2, "two".into())].into_iter().collect(),
            font_size: 16.0,
            family: cosmic::iced::font::Family::SansSerif,
            alignment: None,
            max_image_height: 100.0,
            source_range: range,
        };
        let as_widget: &dyn Widget<RenderMessage, cosmic::Theme, cosmic::Renderer> = &widget;
        let mut tree = Tree::new(as_widget);
        let renderer = crate::measure::headless_renderer();
        let node = widget.layout(
            &mut tree,
            &renderer,
            &Limits::new(Size::ZERO, Size::new(100.0, 100.0)),
        );
        let nodes = widget.a11y_nodes(Layout::new(&node), &tree, mouse::Cursor::Unavailable);
        assert_eq!(nodes.root().len(), 1);
        assert_eq!(nodes.root()[0].node().label(), Some("first"));
    }
    #[test]
    fn empty_alt_actionable_image_uses_supplied_name() {
        use cosmic::iced::Size;
        use cosmic::iced::advanced::Widget;
        use cosmic::iced::advanced::layout::Layout;
        use cosmic::iced::advanced::layout::Limits;
        use cosmic::iced::advanced::widget::Tree;
        use cosmic::iced::mouse;
        let source = BookImage::Raster {
            handle: cosmic::widget::image::Handle::from_bytes(vec![1]),
            natural_width: 20,
            natural_height: 20,
        };
        let mut widget = InlineWidget {
            items: vec![InlineItem::Image {
                id: 1,
                width: 20.0,
                height: 20.0,
                alt: String::new(),
            }],
            images: [(1, (source, None))].into_iter().collect(),
            fallback_links: HashMap::new(),
            open_image_label: "Afbeelding openen".into(),
            open_link_label: "Link openen".into(),
            font_size: 16.0,
            family: cosmic::iced::font::Family::SansSerif,
            alignment: None,
            max_image_height: 100.0,
            source_range: None,
        };
        let as_widget: &dyn Widget<RenderMessage, cosmic::Theme, cosmic::Renderer> = &widget;
        let mut tree = Tree::new(as_widget);
        let renderer = crate::measure::headless_renderer();
        let node = widget.layout(
            &mut tree,
            &renderer,
            &Limits::new(Size::ZERO, Size::new(100.0, 100.0)),
        );
        let nodes = widget.a11y_nodes(Layout::new(&node), &tree, mouse::Cursor::Unavailable);
        assert_eq!(nodes.root()[0].node().label(), Some("Afbeelding openen"));
    }
    #[test]
    fn focus_next_visits_distinct_targets_in_source_order() {
        use cosmic::iced::Size;
        use cosmic::iced::advanced::Widget;
        use cosmic::iced::advanced::layout::Layout;
        use cosmic::iced::advanced::layout::Limits;
        use cosmic::iced::advanced::widget::Operation;
        use cosmic::iced::advanced::widget::Tree;
        use cosmic::iced::advanced::widget::operation;
        let mut widget = InlineWidget {
            items: vec![
                InlineItem::Fallback {
                    id: 1,
                    alt: "first".into(),
                },
                InlineItem::Fallback {
                    id: 2,
                    alt: "second".into(),
                },
            ],
            images: HashMap::new(),
            fallback_links: [(1, "one".into()), (2, "two".into())].into_iter().collect(),
            open_image_label: "Open image".into(),
            open_link_label: "Open link".into(),
            font_size: 16.0,
            family: cosmic::iced::font::Family::SansSerif,
            alignment: None,
            max_image_height: 100.0,
            source_range: None,
        };
        let as_widget: &dyn Widget<RenderMessage, cosmic::Theme, cosmic::Renderer> = &widget;
        let mut tree = Tree::new(as_widget);
        let renderer = crate::measure::headless_renderer();
        let node = widget.layout(
            &mut tree,
            &renderer,
            &Limits::new(Size::ZERO, Size::new(200.0, 100.0)),
        );
        for expected in [0, 1] {
            let mut op = operation::focusable::focus_next::<()>();
            widget.operate(&mut tree, Layout::new(&node), &renderer, &mut op);
            let operation::Outcome::Chain(mut op) = op.finish() else {
                panic!("expected focus operation");
            };
            widget.operate(&mut tree, Layout::new(&node), &renderer, op.as_mut());
            let states = &tree.state.downcast_ref::<WidgetState>().targets;
            assert_eq!(
                states.iter().position(|state| state.focused),
                Some(expected)
            );
        }
    }
    #[test]
    fn accessibility_reads_prose_before_and_after_image_in_order() {
        use cosmic::iced::Size;
        use cosmic::iced::advanced::Widget;
        use cosmic::iced::advanced::layout::Layout;
        use cosmic::iced::advanced::layout::Limits;
        use cosmic::iced::advanced::widget::Tree;
        use cosmic::iced::mouse;
        let source = BookImage::Raster {
            handle: cosmic::widget::image::Handle::from_bytes(vec![1]),
            natural_width: 20,
            natural_height: 20,
        };
        let mut widget = InlineWidget {
            items: vec![
                InlineItem::Text("Before ".into()),
                InlineItem::Image {
                    id: 1,
                    width: 20.0,
                    height: 20.0,
                    alt: "Diagram".into(),
                },
                InlineItem::Text(" after".into()),
            ],
            images: [(1, (source, None))].into_iter().collect(),
            fallback_links: HashMap::new(),
            open_image_label: "Open image".into(),
            open_link_label: "Open link".into(),
            font_size: 16.0,
            family: cosmic::iced::font::Family::SansSerif,
            alignment: None,
            max_image_height: 100.0,
            source_range: None,
        };
        let as_widget: &dyn Widget<RenderMessage, cosmic::Theme, cosmic::Renderer> = &widget;
        let mut tree = Tree::new(as_widget);
        let renderer = crate::measure::headless_renderer();
        let node = widget.layout(
            &mut tree,
            &renderer,
            &Limits::new(Size::ZERO, Size::new(300.0, 100.0)),
        );
        let nodes = widget.a11y_nodes(Layout::new(&node), &tree, mouse::Cursor::Unavailable);
        assert_eq!(
            nodes
                .root()
                .iter()
                .map(|n| n.node().label().unwrap_or_default())
                .collect::<Vec<_>>(),
            vec!["Before ", "Diagram", " after"]
        );
    }

    #[test]
    fn focus_operation_bounds_are_clipped_to_link_fragment() {
        use cosmic::iced::Size;
        use cosmic::iced::advanced::Widget;
        use cosmic::iced::advanced::layout::Layout;
        use cosmic::iced::advanced::layout::Limits;
        use cosmic::iced::advanced::widget::Operation;
        use cosmic::iced::advanced::widget::Tree;
        use cosmic::iced::advanced::widget::operation::Focusable;
        #[derive(Default)]
        struct Capture(Vec<Rectangle>);
        impl Operation for Capture {
            fn traverse(&mut self, f: &mut dyn FnMut(&mut dyn Operation)) {
                f(self);
            }
            fn focusable(
                &mut self,
                _: Option<&cosmic::iced::advanced::widget::Id>,
                bounds: Rectangle,
                _: &mut dyn Focusable,
            ) {
                self.0.push(bounds);
            }
        }
        let span = crate::TextSpan {
            text: "one two three four five six seven".into(),
            link: Some("chapter".into()),
            style: Default::default(),
            color: None,
            font_size_em: None,
            image: None,
            origins: Vec::new(),
        };
        let items = vec![InlineItem::StyledText(span)];
        let full = layout(&items, 60.0, 100.0, 16.0);
        assert!(full.lines.len() > 1);
        let last = full.lines.last().unwrap();
        let mut widget = InlineWidget {
            items,
            images: HashMap::new(),
            fallback_links: HashMap::new(),
            open_image_label: "Open image".into(),
            open_link_label: "Open link".into(),
            font_size: 16.0,
            family: cosmic::iced::font::Family::SansSerif,
            alignment: None,
            max_image_height: 100.0,
            source_range: Some((last.start, last.end)),
        };
        let as_widget: &dyn Widget<RenderMessage, cosmic::Theme, cosmic::Renderer> = &widget;
        let mut tree = Tree::new(as_widget);
        let renderer = crate::measure::headless_renderer();
        let node = widget.layout(
            &mut tree,
            &renderer,
            &Limits::new(Size::ZERO, Size::new(60.0, 100.0)),
        );
        let mut capture = Capture::default();
        widget.operate(&mut tree, Layout::new(&node), &renderer, &mut capture);
        assert_eq!(capture.0.len(), 1);
        let rect = capture.0[0];
        assert!(rect.y >= 0.0 && rect.y + rect.height <= node.bounds().height);
        let nodes = widget.a11y_nodes(
            Layout::new(&node),
            &tree,
            cosmic::iced::mouse::Cursor::Unavailable,
        );
        let expected_label: String = "one two three four five six seven"
            .chars()
            .skip(last.start)
            .take(last.end - last.start)
            .collect();
        assert_eq!(
            nodes.root()[0].node().label(),
            Some(expected_label.as_str())
        );
        let expected = nodes.root()[0].node().bounds().unwrap();
        assert_eq!(rect.y as f64, expected.y0);
        assert_eq!((rect.y + rect.height) as f64, expected.y1);
    }
}
