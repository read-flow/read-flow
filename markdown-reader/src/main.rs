use std::collections::HashMap;
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use cosmic::Action;
use cosmic::Application;
use cosmic::ApplicationExt;
use cosmic::Element;
use cosmic::Task;
use cosmic::app::Core;
use cosmic::app::context_drawer;
use cosmic::cosmic_config::Config;
use cosmic::cosmic_config::ConfigGet;
use cosmic::cosmic_config::ConfigSet;
use cosmic::iced::ContentFit;
use cosmic::iced::Event;
use cosmic::iced::Length;
use cosmic::iced::Subscription;
use cosmic::iced::event;
use cosmic::iced::keyboard::Event as KeyEvent;
use cosmic::iced::keyboard::Key;
use cosmic::iced::keyboard::key::Named;
use cosmic::widget;
use cosmic::widget::about::About;
use cosmic::widget::menu;
use cosmic_markdown::diagram::DiagramPalette;
use cosmic_markdown::reader::Reader;
use cosmic_markdown::reader::ReaderMessage;
use cosmic_reader_layout::page_view::DualPageMode;
use cosmic_reader_layout::page_view::PageViewMessage;
use cosmic_reader_layout::pagination::PageAnchor;
use cosmic_reader_layout::render::BookImage;
use cosmic_reader_layout::render::RenderMessage;
use cosmic_reader_widgets::NavTree;
use cosmic_reader_widgets::nav_items_from_depths;
use sha2::Digest;
use sha2::Sha256;

#[derive(Clone, Debug)]
enum Message {
    Open,
    Selected(Option<PathBuf>),
    Loaded(
        u64,
        PathBuf,
        Option<String>,
        Result<
            (
                Vec<cosmic_reader_layout::ContentBlock>,
                bool,
                String,
                Option<MigrationData>,
            ),
            String,
        >,
    ),
    ImagesLoaded(u64, Result<Vec<cosmic_reader_layout::ContentBlock>, String>),
    SystemThemeChanged,
    Reader(ReaderMessage),
    ScrollInput,
    SetPaginated(bool),
    RestoreScroll {
        generation: u64,
        epoch: u64,
        anchor: PageAnchor,
    },
    TextSize(f32),
    SelectHeading(PageAnchor),
    SelectContents(usize),
    ToggleContents,
    ToggleContentsBranch(usize),
    Spread(DualPageMode),
    CloseImage,
    ToggleContext(ContextPage),
    LaunchUrl(String),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum ContextPage {
    #[default]
    About,
    ViewSettings,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MenuAction {
    Open,
    Contents,
    ViewSettings,
    About,
}

impl menu::action::MenuAction for MenuAction {
    type Message = Message;

    fn message(&self) -> Message {
        match self {
            Self::Open => Message::Open,
            Self::Contents => Message::ToggleContents,
            Self::ViewSettings => Message::ToggleContext(ContextPage::ViewSettings),
            Self::About => Message::ToggleContext(ContextPage::About),
        }
    }
}

struct App {
    core: Core,
    reader: Option<Reader>,
    path: Option<PathBuf>,
    error: Option<String>,
    show_contents: bool,
    show_condensed_contents: bool,
    collapsed_contents: HashSet<usize>,
    selected_contents: Option<usize>,
    key_binds: HashMap<menu::KeyBind, MenuAction>,
    image: Option<BookImage>,
    scroll_y: f32,
    about: About,
    context_page: ContextPage,
    load_generation: u64,
    scroll_epoch: u64,
    position_can_save: bool,
    /// Palette the current blocks' Mermaid diagrams were drawn in.
    diagrams: DiagramPalette,
}

/// Mermaid diagrams are drawn in the active COSMIC theme's colors.
fn current_diagrams() -> DiagramPalette {
    DiagramPalette::from_cosmic(cosmic::theme::active().cosmic())
}

fn collapsed_branches(depths: impl Iterator<Item = usize>) -> HashSet<usize> {
    let mut depths = depths.enumerate().peekable();
    let mut collapsed = HashSet::new();
    while let Some((index, depth)) = depths.next() {
        if depths.peek().is_some_and(|(_, next)| *next > depth) {
            collapsed.insert(index);
        }
    }
    collapsed
}

fn position_key(path: &Path) -> String {
    use std::fmt::Write;
    Sha256::digest(path.as_os_str().as_encoded_bytes())
        .iter()
        .fold(String::from("document_"), |mut output, byte| {
            write!(output, "{byte:02x}").expect("write to string");
            output
        })
}

type SavedPosition = (usize, usize, usize, f32, bool);

fn current_position_key(path: &Path) -> String {
    format!("{}_v2", position_key(path))
}

fn read_position(config: &Config, path: &Path) -> Option<(SavedPosition, bool)> {
    config
        .get(&current_position_key(path))
        .ok()
        .map(|position| (position, false))
        .or_else(|| {
            config
                .get(&position_key(path))
                .ok()
                .map(|position| (position, true))
        })
}

fn write_position(
    config: &Config,
    path: &Path,
    position: SavedPosition,
) -> Result<(), cosmic::cosmic_config::Error> {
    config.set(&current_position_key(path), position)
}

type MigrationData = (
    Vec<cosmic_reader_layout::ContentBlock>,
    cosmic_markdown::migration::ImageOrigins,
    cosmic_markdown::migration::ImageOrigins,
);

/// @feature: reading.markdown_mermaid
/// @feature: reading.markdown_plantuml
/// @feature: reading.markdown_inline_images
fn parse_document(
    path: &Path,
    source: &str,
    fetch_remote: bool,
    diagrams: DiagramPalette,
) -> Result<(Vec<cosmic_reader_layout::ContentBlock>, bool), String> {
    parse_document_inner(path, source, fetch_remote, false, diagrams)
        .map(|(blocks, remote, _)| (blocks, remote))
}

fn parse_document_inner(
    path: &Path,
    source: &str,
    fetch_remote: bool,
    migrate: bool,
    diagrams: DiagramPalette,
) -> Result<
    (
        Vec<cosmic_reader_layout::ContentBlock>,
        bool,
        Option<MigrationData>,
    ),
    String,
> {
    let base = url::Url::from_file_path(path.canonicalize().map_err(|e| e.to_string())?)
        .map_err(|_| "invalid document path".to_string())?;
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let mut has_remote = false;
    let mut resolve = |location: &str| {
        let url = base.join(location).ok()?;
        let (bytes, media_type) = if matches!(url.scheme(), "https" | "http") {
            has_remote = true;
            if !fetch_remote {
                return None;
            }
            let response = client
                .get(url.clone())
                .send()
                .ok()?
                .error_for_status()
                .ok()?;
            let mime = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.split(';').next())
                .map(str::to_owned)
                .filter(|v| v.starts_with("image/"));
            let mut bytes = Vec::new();
            response
                .take(10 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .ok()?;
            if bytes.len() > 10 * 1024 * 1024 {
                return None;
            }
            (
                bytes,
                mime.unwrap_or_else(|| cosmic_reader_layout::content::guess_media_type(url.path())),
            )
        } else if url.scheme() == "file" {
            let file = std::fs::File::open(url.to_file_path().ok()?).ok()?;
            let mut bytes = Vec::new();
            file.take(10 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .ok()?;
            if bytes.len() > 10 * 1024 * 1024 {
                return None;
            }
            (
                bytes,
                cosmic_reader_layout::content::guess_media_type(url.path()),
            )
        } else {
            return None;
        };
        Some((bytes, media_type))
    };
    let (blocks, migration) = if migrate {
        let (legacy, old_images, current, new_images) =
            cosmic_markdown::parse_with_legacy(source, diagrams, &mut resolve)
                .map_err(|e| e.to_string())?;
        (current, Some((legacy, old_images, new_images)))
    } else {
        (
            cosmic_markdown::parse_with_palette(source, diagrams, &mut resolve)
                .map_err(|e| e.to_string())?,
            None,
        )
    };
    Ok((blocks, has_remote, migration))
}

fn load_initial(
    path: &Path,
    diagrams: DiagramPalette,
) -> Result<
    (
        Vec<cosmic_reader_layout::ContentBlock>,
        bool,
        String,
        Option<MigrationData>,
    ),
    String,
> {
    let source = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let migrate = Config::new_state(App::APP_ID, 1)
        .ok()
        .and_then(|config| read_position(&config, path))
        .is_some_and(|(_, legacy)| legacy);
    let (blocks, has_remote, migration) =
        parse_document_inner(path, &source, false, migrate, diagrams)?;
    Ok((blocks, has_remote, source, migration))
}

impl App {
    fn view_settings(&self) -> Element<'_, Message> {
        let Some(reader) = self.reader.as_ref() else {
            return widget::Space::new().into();
        };
        let mut section = widget::settings::section().title(fl!("display"));
        section = section.add(
            widget::settings::item::builder(fl!("paginated"))
                .toggler(!reader.scrolling, Message::SetPaginated),
        );
        if !reader.scrolling {
            section = section.add(widget::settings::item::builder(fl!("page-layout")).control(
                widget::dropdown(
                    vec![fl!("single"), fl!("automatic"), fl!("dual")],
                    Some(match reader.spread {
                        DualPageMode::Off => 0,
                        DualPageMode::Auto => 1,
                        DualPageMode::On => 2,
                    }),
                    |index| {
                        Message::Spread(match index {
                            0 => DualPageMode::Off,
                            2 => DualPageMode::On,
                            _ => DualPageMode::Auto,
                        })
                    },
                ),
            ));
        }
        section = section.add(
            widget::settings::item::builder(format!(
                "{} ({}px)",
                fl!("text-size"),
                reader.font_size.round() as u32
            ))
            .control(
                widget::slider(10.0..=32.0, reader.font_size, Message::TextSize).step(1.0_f32),
            ),
        );
        widget::settings::view_column(vec![section.into()]).into()
    }

    fn save_position(&self) {
        if !self.position_can_save {
            return;
        }
        if let (Some(path), Some(reader), Ok(config)) =
            (&self.path, &self.reader, Config::new_state(Self::APP_ID, 1))
        {
            if let Err(error) = write_position(
                &config,
                path,
                (
                    reader.anchor.block,
                    reader.anchor.cut.child,
                    reader.anchor.cut.char_offset,
                    self.scroll_y,
                    reader.scrolling,
                ),
            ) {
                tracing::warn!("could not save reading position: {error}");
            }
        }
    }
    fn open(&mut self, path: PathBuf, fragment: Option<String>) -> Task<Action<Message>> {
        self.load_generation = self.load_generation.wrapping_add(1);
        let generation = self.load_generation;
        self.diagrams = current_diagrams();
        let diagrams = self.diagrams;
        Task::perform(
            async move {
                let path = path.canonicalize().unwrap_or(path);
                let load_path = path.clone();
                let result =
                    tokio::task::spawn_blocking(move || load_initial(&load_path, diagrams))
                        .await
                        .map_err(|e| e.to_string())
                        .and_then(|r| r);
                (generation, path, fragment, result)
            },
            |(generation, path, fragment, result)| {
                Action::App(Message::Loaded(generation, path, fragment, result))
            },
        )
    }
}
/// @feature: reading.standalone_markdown
impl Application for App {
    type Executor = cosmic::executor::Default;
    type Flags = Option<PathBuf>;
    type Message = Message;
    const APP_ID: &'static str = "io.github.read_flow.CosmicMarkdownReader";
    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }
    fn system_theme_mode_update(
        &mut self,
        _keys: &[&'static str],
        _mode: &cosmic::cosmic_theme::ThemeMode,
    ) -> Task<Action<Message>> {
        // libcosmic switches the active theme after this hook returns, so
        // check the theme in the next update rather than here.
        Task::done(Action::App(Message::SystemThemeChanged))
    }

    fn system_theme_update(
        &mut self,
        _keys: &[&'static str],
        _theme: &cosmic::cosmic_theme::Theme,
    ) -> Task<Action<Message>> {
        // Also fires for accent changes; see `system_theme_mode_update`.
        Task::done(Action::App(Message::SystemThemeChanged))
    }

    fn subscription(&self) -> Subscription<Message> {
        let paginated = self.reader.as_ref().is_some_and(|reader| !reader.scrolling);
        if !paginated {
            return event::listen_with(|event, status, _| {
                if matches!(
                    &event,
                    Event::Mouse(cosmic::iced::mouse::Event::WheelScrolled { .. })
                        | Event::Mouse(cosmic::iced::mouse::Event::ButtonPressed(
                            cosmic::iced::mouse::Button::Left
                        ))
                        | Event::Touch(cosmic::iced::touch::Event::FingerPressed { .. })
                        | Event::Touch(cosmic::iced::touch::Event::FingerMoved { .. })
                        | Event::Keyboard(KeyEvent::KeyPressed {
                            key: Key::Named(
                                Named::ArrowUp
                                    | Named::ArrowDown
                                    | Named::PageUp
                                    | Named::PageDown
                                    | Named::Home
                                    | Named::End
                            ),
                            ..
                        })
                        | Event::A11y(..)
                ) {
                    return Some(Message::ScrollInput);
                }
                if status == event::Status::Captured {
                    return None;
                }
                let Event::Keyboard(KeyEvent::KeyPressed { key, modifiers, .. }) = event else {
                    return None;
                };
                if modifiers.control()
                    && matches!(&key, Key::Character(key) if key.eq_ignore_ascii_case("o"))
                {
                    return Some(Message::Open);
                }
                matches!(key, Key::Named(Named::Escape)).then_some(Message::CloseImage)
            });
        }
        event::listen_with(|event, status, _| {
            if status == event::Status::Captured {
                return None;
            }
            let Event::Keyboard(KeyEvent::KeyPressed { key, modifiers, .. }) = event else {
                return None;
            };
            if modifiers.control()
                && matches!(&key, Key::Character(key) if key.eq_ignore_ascii_case("o"))
            {
                return Some(Message::Open);
            }
            match key {
                Key::Named(Named::ArrowLeft | Named::PageUp) => Some(Message::Reader(
                    ReaderMessage::Page(PageViewMessage::PreviousPage),
                )),
                Key::Named(Named::ArrowRight | Named::PageDown) => Some(Message::Reader(
                    ReaderMessage::Page(PageViewMessage::NextPage),
                )),
                Key::Named(Named::Escape) => Some(Message::CloseImage),
                _ => None,
            }
        })
    }
    fn init(core: Core, path: Self::Flags) -> (Self, Task<Action<Message>>) {
        let mut app = Self {
            core,
            reader: None,
            path: None,
            error: None,
            show_contents: true,
            show_condensed_contents: false,
            collapsed_contents: HashSet::new(),
            selected_contents: None,
            key_binds: HashMap::from([(
                menu::KeyBind {
                    modifiers: vec![menu::key_bind::Modifier::Ctrl],
                    key: Key::Character("o".into()),
                },
                MenuAction::Open,
            )]),
            image: None,
            scroll_y: 0.0,
            load_generation: 0,
            scroll_epoch: 0,
            position_can_save: true,
            diagrams: current_diagrams(),
            context_page: ContextPage::About,
            about: About::default()
                .name(fl!("app-title"))
                .icon(widget::icon::from_svg_bytes(include_bytes!(
                    "../resources/io.github.read_flow.CosmicMarkdownReader.svg"
                )))
                .version(env!("CARGO_PKG_VERSION"))
                .links([(fl!("repository"), env!("CARGO_PKG_REPOSITORY"))])
                .license(env!("CARGO_PKG_LICENSE")),
        };
        let task = path.map_or_else(Task::none, |path| app.open(path, None));
        (app, task)
    }
    fn header_start(&self) -> Vec<Element<'_, Message>> {
        let has_contents = self
            .reader
            .as_ref()
            .is_some_and(|reader| reader.headings().next().is_some());
        let mut view = Vec::new();
        if has_contents {
            view.push(menu::Item::Button(
                fl!("contents"),
                None,
                MenuAction::Contents,
            ));
        }
        if self.reader.is_some() {
            view.push(menu::Item::Button(
                fl!("view-settings"),
                None,
                MenuAction::ViewSettings,
            ));
        }
        view.push(menu::Item::Button(fl!("about"), None, MenuAction::About));
        let menus = menu::bar(vec![
            menu::Tree::with_children(
                Element::from(menu::root(fl!("menu-file"))),
                menu::items(
                    &self.key_binds,
                    vec![menu::Item::Button(fl!("open"), None, MenuAction::Open)],
                ),
            ),
            menu::Tree::with_children(
                Element::from(menu::root(fl!("menu-view"))),
                menu::items(&self.key_binds, view),
            ),
        ]);
        let mut controls = vec![menus.into()];
        if has_contents {
            let shown = if self.core.is_condensed() {
                self.show_condensed_contents
            } else {
                self.show_contents
            };
            let icon = if shown {
                "navbar-open-symbolic"
            } else {
                "navbar-closed-symbolic"
            };
            controls.insert(
                0,
                widget::button::icon(widget::icon::from_name(icon).size(16))
                    .tooltip(fl!("toggle-contents"))
                    .on_press(Message::ToggleContents)
                    .into(),
            );
        }
        controls
    }

    fn nav_bar(&self) -> Option<Element<'_, Action<Message>>> {
        let condensed = self.core.is_condensed();
        let visible = if condensed {
            self.show_condensed_contents
        } else {
            self.show_contents
        };
        let reader = self.reader.as_ref().filter(|reader| {
            visible && self.image.is_none() && reader.headings().next().is_some()
        })?;
        let entries: Vec<_> = reader
            .headings()
            .map(|(_, level, title)| (usize::from(level), title))
            .collect();
        let items = nav_items_from_depths(
            &entries,
            &self.collapsed_contents,
            self.selected_contents,
            Message::SelectContents,
            Message::ToggleContentsBranch,
        );
        let tree = items
            .into_iter()
            .fold(NavTree::new().without_icon_placeholders(), NavTree::push);
        Some(
            widget::container(tree.view_with_spacing(0, 16.0).map(Action::App))
                .width(if condensed {
                    Length::Fill
                } else {
                    Length::Fixed(280.0)
                })
                .height(Length::Fill)
                .into(),
        )
    }
    fn context_drawer(&self) -> Option<context_drawer::ContextDrawer<'_, Message>> {
        self.core
            .window
            .show_context
            .then(|| match self.context_page {
                ContextPage::About => context_drawer::about(
                    &self.about,
                    |url| Message::LaunchUrl(url.to_owned()),
                    Message::ToggleContext(ContextPage::About),
                ),
                ContextPage::ViewSettings => context_drawer::context_drawer(
                    self.view_settings(),
                    Message::ToggleContext(ContextPage::ViewSettings),
                )
                .title(fl!("view-settings")),
            })
    }
    fn header_center(&self) -> Vec<Element<'_, Message>> {
        vec![
            widget::text::heading(
                self.path
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map_or_else(|| fl!("app-title"), |s| s.to_string_lossy().into_owned()),
            )
            .into(),
        ]
    }
    fn header_end(&self) -> Vec<Element<'_, Message>> {
        self.reader.as_ref().map_or_else(Vec::new, |_| {
            vec![
                widget::button::icon(widget::icon::from_name("open-menu-symbolic").size(16))
                    .tooltip(fl!("view-settings"))
                    .on_press(Message::ToggleContext(ContextPage::ViewSettings))
                    .into(),
            ]
        })
    }
    fn view(&self) -> Element<'_, Message> {
        if let Some(image) = &self.image {
            let image: Element<'_, Message> = match image {
                BookImage::Raster { handle, .. } => widget::image(handle.clone())
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .content_fit(ContentFit::ScaleDown)
                    .into(),
                BookImage::Svg(handle) => widget::svg(handle.clone())
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .content_fit(ContentFit::ScaleDown)
                    .into(),
            };
            return widget::Column::new()
                .push(widget::button::standard(fl!("back")).on_press(Message::CloseImage))
                .push(image)
                .into();
        }
        let mut col = widget::Column::new()
            .width(Length::Fill)
            .height(Length::Fill);
        if let Some(error) = &self.error {
            col = col.push(widget::text::body(error));
        }
        if self.core.is_condensed()
            && self.show_condensed_contents
            && self
                .reader
                .as_ref()
                .is_some_and(|reader| reader.headings().next().is_some())
        {
            return widget::Space::new().into();
        }
        if let Some(reader) = &self.reader {
            col = col.push(reader.view().map(Message::Reader));
        } else {
            col = col.push(widget::button::suggested(fl!("open-markdown")).on_press(Message::Open));
        }
        col.into()
    }
    fn update(&mut self, message: Message) -> Task<Action<Message>> {
        match message {
            Message::Open => {
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .add_filter("Markdown", &["md", "markdown"])
                            .pick_file()
                            .await
                            .map(|f| f.path().to_owned())
                    },
                    |p| Action::App(Message::Selected(p)),
                );
            }
            Message::Selected(Some(path)) if self.reader.is_some() => {
                match std::env::current_exe()
                    .and_then(|exe| std::process::Command::new(exe).arg(path).spawn())
                {
                    Ok(mut child) => {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                    }
                    Err(error) => self.error = Some(error.to_string()),
                }
            }
            Message::Selected(Some(path)) => return self.open(path, None),
            Message::Selected(None) => {}
            Message::Loaded(generation, _, _, _) if generation != self.load_generation => {}
            Message::Loaded(
                generation,
                path,
                fragment,
                Ok((blocks, has_remote, source, migration)),
            ) => {
                tracing::info!(blocks = blocks.len(), "opened Markdown document");
                self.save_position();
                let mut reader = Reader::new(blocks);
                reader.copy_code_label = || fl!("copy-code");
                reader.open_image_label = || fl!("open-image");
                reader.open_link_label = || fl!("open-link");
                self.collapsed_contents =
                    collapsed_branches(reader.headings().map(|(_, level, _)| usize::from(level)));
                self.selected_contents = None;
                self.show_condensed_contents = false;
                self.scroll_y = 0.0;
                self.position_can_save = true;
                if let Ok(config) = Config::new_state(Self::APP_ID, 1) {
                    if let Some(((block, child, char_offset, y, scrolling), legacy)) =
                        read_position(&config, &path)
                    {
                        let saved = PageAnchor {
                            block,
                            cut: cosmic_reader_layout::pagination::BlockCut { child, char_offset },
                        };
                        let anchor = if legacy {
                            migration
                                .as_ref()
                                .and_then(|(old, old_images, new_images)| {
                                    cosmic_markdown::migration::map_anchor(
                                        old,
                                        reader.blocks(),
                                        old_images,
                                        new_images,
                                        saved,
                                    )
                                })
                        } else {
                            Some(saved)
                        };
                        if let Some(anchor) = anchor {
                            reader.anchor = anchor;
                            if let Some(block) = reader.blocks().get(reader.anchor.block) {
                                reader.anchor.cut = cosmic_reader_layout::pagination::normalize_cut(
                                    block,
                                    reader.anchor.cut,
                                );
                            }
                        } else {
                            self.position_can_save = false;
                            tracing::warn!(
                                "could not migrate saved Markdown position; retaining the legacy record"
                            );
                        }
                        reader.scrolling = scrolling;
                        self.scroll_y = y;
                        if legacy && scrolling {
                            tracing::warn!(
                                "restoring legacy scroll offset approximately; old layout geometry is unavailable"
                            );
                        }
                    }
                }
                let target = fragment
                    .as_deref()
                    .and_then(|fragment| reader.anchor_for_fragment(fragment));
                let scrolling = reader.scrolling;
                self.reader = Some(reader);
                self.path = Some(path.clone());
                self.error = None;
                let images = if has_remote {
                    let diagrams = self.diagrams;
                    Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                parse_document(&path, &source, true, diagrams)
                                    .map(|(blocks, _)| blocks)
                            })
                            .await
                            .map_err(|error| error.to_string())
                            .and_then(|result| result)
                        },
                        move |result| Action::App(Message::ImagesLoaded(generation, result)),
                    )
                } else {
                    Task::none()
                };
                if let Some(anchor) = target {
                    return Task::batch([
                        images,
                        Task::done(Action::App(Message::SelectHeading(anchor))),
                    ]);
                }
                if scrolling && self.scroll_y > 0.0 {
                    return Task::batch([
                        images,
                        cosmic::iced::widget::scrollable::scroll_to(
                            widget::Id::new("markdown-content"),
                            cosmic::iced::widget::scrollable::AbsoluteOffset {
                                x: 0.0,
                                y: self.scroll_y,
                            }
                            .into(),
                        ),
                    ]);
                }
                return images;
            }
            Message::Loaded(_, _, _, Err(error)) => self.error = Some(error),
            Message::ImagesLoaded(generation, _) if generation != self.load_generation => {}
            Message::ImagesLoaded(_, Ok(blocks)) => {
                if let Some(reader) = &mut self.reader {
                    let anchor = if reader.scrolling {
                        reader.anchor_at_offset(self.scroll_y)
                    } else {
                        reader.anchor
                    };
                    reader.replace_blocks(blocks);
                    reader.anchor = anchor;
                    let scrolling = reader.scrolling;
                    if scrolling {
                        return Task::done(Action::App(Message::RestoreScroll {
                            generation: self.load_generation,
                            epoch: self.scroll_epoch,
                            anchor,
                        }));
                    }
                }
            }
            Message::ImagesLoaded(_, Err(error)) => {
                tracing::warn!("could not load remote images: {error}")
            }
            Message::SystemThemeChanged => {
                // Diagrams are baked into the blocks, so reload under the new
                // scheme. `Loaded` saves the current position and restores it.
                if let Some(path) = self
                    .path
                    .clone()
                    .filter(|_| current_diagrams() != self.diagrams)
                {
                    return self.open(path, None);
                }
            }
            Message::SetPaginated(paginated) => {
                if let Some(r) = &mut self.reader {
                    if r.scrolling == !paginated {
                        return Task::none();
                    }
                    self.scroll_epoch = self.scroll_epoch.wrapping_add(1);
                    if r.scrolling {
                        r.anchor = r.anchor_at_offset(self.scroll_y);
                    }
                    r.scrolling = !paginated;
                    if r.scrolling {
                        let anchor = r.anchor;
                        self.save_position();
                        return Task::done(Action::App(Message::RestoreScroll {
                            generation: self.load_generation,
                            epoch: self.scroll_epoch,
                            anchor,
                        }));
                    }
                }
                self.save_position();
            }
            Message::ToggleContents => {
                if self.core.is_condensed() {
                    self.show_condensed_contents = !self.show_condensed_contents;
                } else {
                    self.show_contents = !self.show_contents;
                }
            }
            Message::ToggleContentsBranch(index) => {
                if !self.collapsed_contents.remove(&index) {
                    self.collapsed_contents.insert(index);
                }
            }
            Message::ToggleContext(page) => {
                self.show_condensed_contents = false;
                if self.context_page == page {
                    self.set_show_context(!self.core.window.show_context);
                } else {
                    self.context_page = page;
                    self.set_show_context(true);
                }
            }
            Message::LaunchUrl(url) => {
                if let Err(error) = open::that_detached(url) {
                    self.error = Some(error.to_string());
                }
            }
            Message::Spread(spread) => {
                if let Some(r) = &mut self.reader {
                    r.spread = spread;
                }
            }
            Message::CloseImage => self.image = None,
            Message::RestoreScroll {
                generation,
                epoch,
                anchor,
            } => {
                if generation != self.load_generation || epoch != self.scroll_epoch {
                    return Task::none();
                }
                if let Some(reader) = &self.reader {
                    if !reader.scrolling {
                        return Task::none();
                    }
                    self.scroll_y = reader.scroll_offset_for_anchor(anchor);
                    self.save_position();
                    return cosmic::iced::widget::scrollable::scroll_to(
                        widget::Id::new("markdown-content"),
                        cosmic::iced::widget::scrollable::AbsoluteOffset {
                            x: 0.0,
                            y: self.scroll_y,
                        }
                        .into(),
                    );
                }
            }
            Message::SelectContents(index) => {
                let anchor = self.reader.as_ref().and_then(|reader| {
                    reader
                        .heading_anchors()
                        .nth(index)
                        .map(|(anchor, _, _)| anchor)
                });
                if let Some(anchor) = anchor {
                    self.selected_contents = Some(index);
                    self.show_condensed_contents = false;
                    return self.update(Message::SelectHeading(anchor));
                }
            }
            Message::SelectHeading(anchor) => {
                self.scroll_epoch = self.scroll_epoch.wrapping_add(1);
                self.selected_contents = self.reader.as_ref().and_then(|reader| {
                    reader
                        .heading_anchors()
                        .position(|(target, _, _)| target == anchor)
                });
                if let Some(r) = &mut self.reader {
                    let y = r.select_anchor(anchor);
                    let scrolling = r.scrolling;
                    self.scroll_y = y;
                    self.save_position();
                    if scrolling {
                        return cosmic::iced::widget::scrollable::scroll_to(
                            widget::Id::new("markdown-content"),
                            cosmic::iced::widget::scrollable::AbsoluteOffset { x: 0.0, y }.into(),
                        );
                    }
                }
            }
            Message::TextSize(size) => {
                self.scroll_epoch = self.scroll_epoch.wrapping_add(1);
                if let Some(r) = &mut self.reader {
                    r.font_size = size.clamp(10.0, 32.0);
                }
            }
            Message::ScrollInput => self.scroll_epoch = self.scroll_epoch.wrapping_add(1),
            Message::Reader(ReaderMessage::Scrolled(y)) => {
                self.scroll_y = y;
                self.save_position();
            }
            Message::Reader(ReaderMessage::Page(PageViewMessage::PreviousPage)) => {
                if let Some(r) = &mut self.reader {
                    r.turn_page(false);
                }
                self.save_position();
            }
            Message::Reader(ReaderMessage::Page(PageViewMessage::NextPage)) => {
                if let Some(r) = &mut self.reader {
                    r.turn_page(true);
                }
                self.save_position();
            }
            Message::Reader(ReaderMessage::Page(PageViewMessage::Block(
                RenderMessage::FollowLink(href),
            ))) => {
                if let Some(fragment) = href.strip_prefix('#') {
                    let fragment =
                        percent_encoding::percent_decode_str(fragment).decode_utf8_lossy();
                    if let Some(r) = &self.reader {
                        if let Some(anchor) = r.anchor_for_fragment(&fragment) {
                            return Task::done(Action::App(Message::SelectHeading(anchor)));
                        }
                    }
                } else if let Ok(url) = url::Url::parse(&href) {
                    if matches!(url.scheme(), "http" | "https" | "mailto") {
                        if let Err(error) = open::that_detached(href) {
                            self.error = Some(error.to_string());
                        }
                    } else if url.scheme() == "file" {
                        let fragment = url.fragment().map(|value| {
                            percent_encoding::percent_decode_str(value)
                                .decode_utf8_lossy()
                                .into_owned()
                        });
                        if let Ok(path) = url.to_file_path() {
                            return self.open(path, fragment);
                        }
                    }
                } else if let Some(path) = &self.path {
                    if let Ok(base) = url::Url::from_file_path(path) {
                        if let Ok(url) = base.join(&href) {
                            let fragment = url.fragment().map(|value| {
                                percent_encoding::percent_decode_str(value)
                                    .decode_utf8_lossy()
                                    .into_owned()
                            });
                            if let Ok(path) = url.to_file_path() {
                                return self.open(path, fragment);
                            }
                        }
                    }
                }
            }
            Message::Reader(ReaderMessage::Page(PageViewMessage::Block(
                RenderMessage::CopyCodeBlock(text),
            ))) => return cosmic::iced::clipboard::write(text),
            Message::Reader(ReaderMessage::Page(PageViewMessage::Block(
                RenderMessage::OpenImageViewer(image),
            ))) => self.image = Some(image),
        }
        Task::none()
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
    i18n::init();
    let mut paths = std::env::args_os().skip(1).map(PathBuf::from);
    let path = paths.next();
    for path in paths {
        let mut child = std::process::Command::new(std::env::current_exe()?)
            .arg(path)
            .spawn()?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    cosmic::app::run::<App>(cosmic::app::Settings::default(), path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    static GOLDEN_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn context_pages_toggle_and_switch_without_closing() {
        let (mut app, _) = App::init(Core::default(), None);
        let _ = app.update(Message::ToggleContext(ContextPage::ViewSettings));
        assert!(app.core.window.show_context);
        assert_eq!(app.context_page, ContextPage::ViewSettings);
        let _ = app.update(Message::ToggleContext(ContextPage::About));
        assert!(app.core.window.show_context);
        assert_eq!(app.context_page, ContextPage::About);
        let _ = app.update(Message::ToggleContext(ContextPage::About));
        assert!(!app.core.window.show_context);
    }

    #[test]
    fn view_settings_update_the_reader() {
        let blocks = cosmic_markdown::parse("# Title", &mut |_| None).unwrap();
        let (mut app, _) = App::init(Core::default(), None);
        app.reader = Some(Reader::new(blocks));
        let _ = app.update(Message::TextSize(20.0));
        let _ = app.update(Message::Spread(DualPageMode::On));
        let _ = app.update(Message::SetPaginated(true));
        let _ = app.update(Message::SetPaginated(true));
        let reader = app.reader.as_ref().unwrap();
        assert_eq!(reader.font_size, 20.0);
        assert_eq!(reader.spread, DualPageMode::On);
        assert!(!reader.scrolling);
        let _ = app.update(Message::SetPaginated(false));
        let _ = app.update(Message::SetPaginated(false));
        assert!(app.reader.as_ref().unwrap().scrolling);
    }

    #[test]
    fn switching_to_scroll_does_not_clear_a_page_cut() {
        let blocks =
            cosmic_markdown::parse(&"A long paragraph. ".repeat(100), &mut |_| None).unwrap();
        let (mut app, _) = App::init(Core::default(), None);
        let mut reader = Reader::new(blocks);
        reader.scrolling = false;
        reader.anchor.cut.char_offset = 100;
        let saved = reader.anchor;
        app.reader = Some(reader);
        let _ = app.update(Message::SetPaginated(false));
        let _ = app.update(Message::RestoreScroll {
            generation: app.load_generation,
            epoch: app.scroll_epoch,
            anchor: saved,
        });
        assert_eq!(app.reader.as_ref().unwrap().anchor, saved);
    }

    #[test]
    fn stale_scroll_restoration_does_not_override_a_new_document_or_navigation() {
        let (mut app, _) = App::init(Core::default(), None);
        app.reader = Some(Reader::new(
            cosmic_markdown::parse("# Title\n\nBody", &mut |_| None).unwrap(),
        ));
        app.load_generation = 3;
        app.scroll_epoch = 8;
        app.scroll_y = 150.0;
        let anchor = PageAnchor::default();
        let _ = app.update(Message::Reader(ReaderMessage::Scrolled(150.0)));
        assert_eq!(app.scroll_epoch, 8);
        let _ = app.update(Message::RestoreScroll {
            generation: 2,
            epoch: 8,
            anchor,
        });
        assert_eq!(app.scroll_y, 150.0);
        let _ = app.update(Message::RestoreScroll {
            generation: 3,
            epoch: 7,
            anchor,
        });
        assert_eq!(app.scroll_y, 150.0);
        let epoch = app.scroll_epoch;
        // A geometry-induced clamp is not user input and must not cancel restoration.
        let _ = app.update(Message::Reader(ReaderMessage::Scrolled(125.0)));
        assert_eq!(app.scroll_epoch, epoch);
        let _ = app.update(Message::ScrollInput);
        let _ = app.update(Message::Reader(ReaderMessage::Scrolled(175.0)));
        let _ = app.update(Message::RestoreScroll {
            generation: 3,
            epoch,
            anchor,
        });
        assert_eq!(app.scroll_y, 175.0);
    }

    #[test]
    fn contents_tree_collapses_only_headings_with_children() {
        assert_eq!(
            collapsed_branches([1, 3, 4, 1, 2, 1].into_iter()),
            HashSet::from([0, 1, 3])
        );
    }

    #[test]
    fn selecting_contents_uses_heading_order_not_block_index() {
        let blocks =
            cosmic_markdown::parse("# First\n\nA paragraph.\n\n## Second", &mut |_| None).unwrap();
        let (mut app, _) = App::init(Core::default(), None);
        let mut reader = Reader::new(blocks);
        reader.scrolling = false;
        app.reader = Some(reader);
        let _ = app.update(Message::SelectContents(1));
        assert_eq!(app.reader.as_ref().unwrap().anchor.block, 2);
        assert_eq!(app.selected_contents, Some(1));
    }

    #[test]
    fn selecting_nested_headings_keeps_their_distinct_targets() {
        let blocks =
            cosmic_markdown::parse("> ## First\n>\n> body\n>\n> ## Second", &mut |_| None).unwrap();
        let (mut app, _) = App::init(Core::default(), None);
        let mut reader = Reader::new(blocks);
        reader.scrolling = false;
        let expected = reader.anchor_for_fragment("second").unwrap();
        app.reader = Some(reader);
        let _ = app.update(Message::SelectContents(1));
        assert_eq!(app.reader.as_ref().unwrap().anchor, expected);
        assert_eq!(app.selected_contents, Some(1));
    }

    #[test]
    fn contents_branches_toggle_without_changing_the_selected_heading() {
        let (mut app, _) = App::init(Core::default(), None);
        app.collapsed_contents.insert(1);
        app.selected_contents = Some(2);
        let _ = app.update(Message::ToggleContentsBranch(1));
        assert!(!app.collapsed_contents.contains(&1));
        assert_eq!(app.selected_contents, Some(2));
        let _ = app.update(Message::ToggleContentsBranch(1));
        assert!(app.collapsed_contents.contains(&1));
    }

    #[test]
    fn sidebar_requires_headings_and_can_be_hidden() {
        let (mut app, _) = App::init(Core::default(), None);
        let blocks = cosmic_markdown::parse("A paragraph.", &mut |_| None).unwrap();
        app.reader = Some(Reader::new(blocks));
        assert!(app.nav_bar().is_none());
        let blocks = cosmic_markdown::parse("# Heading", &mut |_| None).unwrap();
        app.reader = Some(Reader::new(blocks));
        assert!(app.nav_bar().is_some());
        let _ = app.update(Message::ToggleContents);
        assert!(app.nav_bar().is_none());
    }

    #[test]
    fn loads_local_image_relative_to_document() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("docs")).unwrap();
        std::fs::write(
            dir.path().join("image.svg"),
            b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 1 1'></svg>",
        )
        .unwrap();
        let document = dir.path().join("docs/test.md");
        std::fs::write(&document, "![picture](../image.svg)").unwrap();
        let (blocks, _, _, _) = load_initial(&document, DiagramPalette::default()).unwrap();
        assert!(blocks.iter().any(
            |b| matches!(b, cosmic_reader_layout::ContentBlock::Svg { content, .. } if content.contains("<svg"))
        ));
    }

    #[test]
    fn reading_positions_are_saved_per_document() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::with_custom_path(App::APP_ID, 1, dir.path().into()).unwrap();
        let first = Path::new("first.md");
        let second = Path::new("second.md");
        write_position(&config, first, (3, 2, 7, 42.0, false)).unwrap();
        write_position(&config, second, (5, 0, 0, 18.0, true)).unwrap();
        assert_eq!(
            read_position(&config, first),
            Some(((3, 2, 7, 42.0, false), false))
        );
        assert_eq!(
            read_position(&config, second),
            Some(((5, 0, 0, 18.0, true), false))
        );
    }

    #[test]
    #[ignore = "legacy split-block positions require provenance-based migration"]
    fn restores_legacy_position_after_inline_image() {
        // The legacy parser emitted three blocks: "before", the image, and
        // "after". A saved cut two characters into the last block therefore
        // has to move into the merged paragraph after the image.
        let blocks = cosmic_markdown::parse("before ![image](image.png) after", &mut |_| {
            Some((vec![1], "image/png".into()))
        })
        .unwrap();
        let saved = (2_usize, 0_usize, 2_usize, 0.0_f32, false);
        let mut reader = Reader::new(blocks);
        reader.anchor.block = saved.0.min(reader.blocks().len().saturating_sub(1));
        reader.anchor.cut.child = saved.1;
        reader.anchor.cut.char_offset = saved.2;
        reader.anchor.cut = cosmic_reader_layout::pagination::normalize_cut(
            &reader.blocks()[reader.anchor.block],
            reader.anchor.cut,
        );
        assert_eq!(
            reader.anchor,
            PageAnchor {
                block: 0,
                cut: cosmic_reader_layout::pagination::BlockCut {
                    child: 0,
                    char_offset: 11
                },
            }
        );
    }

    #[test]
    fn downloads_remote_image() {
        use std::io::Read as _;
        use std::io::Write as _;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            let _ = socket.read(&mut request);
            let body = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 1 1'></svg>";
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: image/svg+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            socket.write_all(body).unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let document = dir.path().join("test.md");
        std::fs::write(&document, format!("![remote](http://{address}/image?id=1)")).unwrap();
        let source = std::fs::read_to_string(&document).unwrap();
        let (blocks, _) =
            parse_document(&document, &source, true, DiagramPalette::default()).unwrap();
        server.join().unwrap();
        assert!(blocks.iter().any(
            |b| matches!(b, cosmic_reader_layout::ContentBlock::Svg { content, .. } if content.contains("<svg"))
        ));
    }

    #[test]
    fn initial_document_load_does_not_wait_for_remote_images() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let document = dir.path().join("test.md");
        std::fs::write(
            &document,
            format!(
                "Readable text.\n\n![remote](http://{}/image.svg)",
                listener.local_addr().unwrap()
            ),
        )
        .unwrap();
        let (blocks, remote, _, _) = load_initial(&document, DiagramPalette::default()).unwrap();
        assert!(remote);
        assert!(blocks.iter().any(|b| matches!(b, cosmic_reader_layout::ContentBlock::Paragraph { text, .. } if text.contains("Readable text"))));
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn remote_image_completion_keeps_reader_settings_and_ignores_stale_results() {
        let (mut app, _) = App::init(Core::default(), None);
        app.load_generation = 2;
        let blocks = cosmic_markdown::parse("# Title\n\nBody", &mut |_| None).unwrap();
        let mut reader = Reader::new(blocks.clone());
        reader.scrolling = false;
        reader.font_size = 23.0;
        reader.spread = DualPageMode::On;
        reader.anchor.block = 1;
        app.reader = Some(reader);
        let _ = app.update(Message::ImagesLoaded(1, Ok(Vec::new())));
        assert_eq!(app.reader.as_ref().unwrap().blocks().len(), blocks.len());
        let _ = app.update(Message::ImagesLoaded(2, Ok(blocks)));
        let reader = app.reader.as_ref().unwrap();
        assert_eq!(reader.anchor.block, 1);
        assert_eq!(reader.font_size, 23.0);
        assert_eq!(reader.spread, DualPageMode::On);
        assert!(!reader.scrolling);
    }

    #[test]
    fn concepts_fixture_contains_readable_structures() {
        let source = include_str!("../fixtures/concepts.md");
        let blocks = cosmic_markdown::parse(source, &mut |_| None).unwrap();
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, cosmic_reader_layout::ContentBlock::Heading { .. }))
        );
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, cosmic_reader_layout::ContentBlock::Table { .. }))
        );
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, cosmic_reader_layout::ContentBlock::Preformatted { .. }))
        );
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, cosmic_reader_layout::ContentBlock::BlockQuote { .. }))
        );
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, cosmic_reader_layout::ContentBlock::OrderedList { .. }))
        );
        assert!(blocks.iter().any(|b| matches!(b, cosmic_reader_layout::ContentBlock::UnorderedList { items } if items.iter().any(|item| item.text.contains('☑')))));
        assert!(blocks.iter().any(|b| matches!(b, cosmic_reader_layout::ContentBlock::BlockQuote { children } if children.iter().any(|child| matches!(child, cosmic_reader_layout::ContentBlock::UnorderedList { items } if items.iter().any(|item| item.text.contains("Nested item")))))));
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, cosmic_reader_layout::ContentBlock::HorizontalRule))
        );
    }

    #[tokio::test]
    async fn reader_with_contents_golden() {
        let _guard = GOLDEN_LOCK.lock().unwrap();
        cosmic_golden::init();
        i18n::select_languages(&["en".parse().unwrap()]);
        let source = include_str!("../fixtures/concepts.md");
        let blocks = cosmic_markdown::parse(source, &mut |_| None).unwrap();
        let (mut app, _) = App::init(Core::default(), None);
        let reader = Reader::new(blocks);
        app.collapsed_contents =
            collapsed_branches(reader.headings().map(|(_, level, _)| usize::from(level)));
        app.reader = Some(reader);
        let view = || {
            widget::Row::new()
                .push(app.nav_bar().expect("contents sidebar"))
                .push(app.view().map(Action::App))
                .height(Length::Fill)
        };
        cosmic_golden::assert_snapshot!("markdown_with_contents", view().into(), 1000, 700);
        app.collapsed_contents.clear();
        let expanded = widget::Row::new()
            .push(app.nav_bar().expect("contents sidebar"))
            .push(app.view().map(Action::App))
            .height(Length::Fill);
        cosmic_golden::assert_snapshot!("markdown_contents_expanded", expanded.into(), 1000, 700);
        let header = widget::Row::with_children(app.header_start()).spacing(8);
        cosmic_golden::assert_snapshot!("markdown_menus", header.into(), 500, 48);
        let controls = widget::Row::with_children(app.header_end()).spacing(8);
        cosmic_golden::assert_snapshot!("markdown_header_controls", controls.into(), 600, 48);
    }

    #[tokio::test]
    async fn view_settings_goldens_in_all_locales() {
        let _guard = GOLDEN_LOCK.lock().unwrap();
        cosmic_golden::init();
        for language in ["en", "fr", "nl"] {
            i18n::select_languages(&[language.parse().unwrap()]);
            let blocks = cosmic_markdown::parse("# Title", &mut |_| None).unwrap();
            let (mut app, _) = App::init(Core::default(), None);
            app.reader = Some(Reader::new(blocks));
            let _ = app.update(Message::ToggleContext(ContextPage::ViewSettings));
            for scrolling in [true, false] {
                app.reader.as_mut().unwrap().scrolling = scrolling;
                let context = app.context_drawer().expect("view settings drawer");
                let drawer: Element<'_, Message> = widget::ContextDrawer::new_inner(
                    context.title,
                    context.actions,
                    context.header,
                    context.footer,
                    context.content,
                    context.on_close,
                    420.0,
                )
                .into();
                let mode = if scrolling { "scroll" } else { "pages" };
                cosmic_golden::assert_snapshot!(
                    &format!("markdown_settings_{language}_{mode}"),
                    drawer,
                    420,
                    600
                );
                if language == "fr" && !scrolling {
                    let context = app.context_drawer().expect("view settings drawer");
                    let narrow: Element<'_, Message> = widget::ContextDrawer::new_inner(
                        context.title,
                        context.actions,
                        context.header,
                        context.footer,
                        context.content,
                        context.on_close,
                        320.0,
                    )
                    .into();
                    cosmic_golden::assert_snapshot!(
                        "markdown_settings_fr_narrow",
                        narrow,
                        320,
                        600
                    );
                }
            }
        }
        i18n::select_languages(&["en".parse().unwrap()]);
    }
}
mod i18n;
use i18n::fl;
