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
use cosmic_epub::page_view::DualPageMode;
use cosmic_epub::page_view::PageViewMessage;
use cosmic_epub::render::BookImage;
use cosmic_epub::render::RenderMessage;
use cosmic_markdown::reader::Reader;
use cosmic_markdown::reader::ReaderMessage;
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
        Result<Vec<epub::ContentBlock>, String>,
    ),
    Reader(ReaderMessage),
    ToggleLayout,
    TextSize(f32),
    SelectHeading(usize),
    ToggleContents,
    Spread(usize),
    CloseImage,
    ToggleAbout,
    LaunchUrl(String),
}
struct App {
    core: Core,
    reader: Option<Reader>,
    path: Option<PathBuf>,
    error: Option<String>,
    show_contents: bool,
    image: Option<BookImage>,
    scroll_y: f32,
    about: About,
    load_generation: u64,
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

fn read_position(config: &Config, path: &Path) -> Option<SavedPosition> {
    config.get(&position_key(path)).ok()
}

fn write_position(
    config: &Config,
    path: &Path,
    position: SavedPosition,
) -> Result<(), cosmic::cosmic_config::Error> {
    config.set(&position_key(path), position)
}

fn load(path: &Path) -> Result<Vec<epub::ContentBlock>, String> {
    let source = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let base = url::Url::from_file_path(path.canonicalize().map_err(|e| e.to_string())?)
        .map_err(|_| "invalid document path".to_string())?;
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    cosmic_markdown::parse(&source, &mut |location| {
        let url = base.join(location).ok()?;
        let (bytes, media_type) = if matches!(url.scheme(), "https" | "http") {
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
                mime.unwrap_or_else(|| epub::content::guess_media_type(url.path())),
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
            (bytes, epub::content::guess_media_type(url.path()))
        } else {
            return None;
        };
        Some((bytes, media_type))
    })
    .map_err(|e| e.to_string())
}

impl App {
    fn save_position(&self) {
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
        Task::perform(
            async move {
                let path = path.canonicalize().unwrap_or(path);
                let load_path = path.clone();
                let result = tokio::task::spawn_blocking(move || load(&load_path))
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
    fn subscription(&self) -> Subscription<Message> {
        let paginated = self.reader.as_ref().is_some_and(|reader| !reader.scrolling);
        if !paginated {
            return event::listen_with(|event, status, _| {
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
            image: None,
            scroll_y: 0.0,
            load_generation: 0,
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
        vec![
            widget::button::standard(fl!("open"))
                .on_press(Message::Open)
                .into(),
            widget::button::standard(fl!("contents"))
                .on_press(Message::ToggleContents)
                .into(),
            widget::button::standard(fl!("about"))
                .on_press(Message::ToggleAbout)
                .into(),
        ]
    }
    fn context_drawer(&self) -> Option<context_drawer::ContextDrawer<'_, Message>> {
        self.core.window.show_context.then(|| {
            context_drawer::about(
                &self.about,
                |url| Message::LaunchUrl(url.to_owned()),
                Message::ToggleAbout,
            )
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
        self.reader.as_ref().map_or_else(Vec::new, |r| {
            vec![
                widget::button::standard("−")
                    .tooltip(fl!("decrease-size"))
                    .on_press(Message::TextSize((r.font_size - 1.0).max(10.0)))
                    .into(),
                widget::button::standard("+")
                    .tooltip(fl!("increase-size"))
                    .on_press(Message::TextSize((r.font_size + 1.0).min(32.0)))
                    .into(),
                widget::button::standard(if r.scrolling {
                    fl!("pages")
                } else {
                    fl!("scroll")
                })
                .on_press(Message::ToggleLayout)
                .into(),
                widget::dropdown(
                    vec![fl!("automatic"), fl!("single"), fl!("dual")],
                    Some(match r.spread {
                        DualPageMode::Auto => 0,
                        DualPageMode::Off => 1,
                        DualPageMode::On => 2,
                    }),
                    Message::Spread,
                )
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
        if let Some(reader) = &self.reader {
            let mut row = widget::Row::new().height(Length::Fill);
            if self.show_contents {
                let mut contents = widget::Column::new().width(240).spacing(4);
                for (index, level, title) in reader.headings() {
                    contents = contents.push(
                        widget::container(
                            widget::button::text(title)
                                .tooltip(title)
                                .on_press(Message::SelectHeading(index)),
                        )
                        .padding(cosmic::iced::Padding {
                            left: (level.saturating_sub(1) as f32 * 10.0).min(60.0),
                            ..Default::default()
                        }),
                    );
                }
                row = row.push(widget::scrollable(contents).height(Length::Fill));
            }
            col = col.push(row.push(reader.view().map(Message::Reader)));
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
            Message::Loaded(_, path, fragment, Ok(blocks)) => {
                tracing::info!(blocks = blocks.len(), "opened Markdown document");
                self.save_position();
                let mut reader = Reader::new(blocks);
                reader.copy_code_label = || fl!("copy-code");
                self.scroll_y = 0.0;
                if let Ok(config) = Config::new_state(Self::APP_ID, 1) {
                    if let Some((block, child, char_offset, y, scrolling)) =
                        read_position(&config, &path)
                    {
                        reader.anchor.block = block.min(reader.blocks().len().saturating_sub(1));
                        reader.anchor.cut.child = child;
                        reader.anchor.cut.char_offset = char_offset;
                        reader.scrolling = scrolling;
                        self.scroll_y = y;
                    }
                }
                let target = fragment
                    .as_deref()
                    .and_then(|fragment| reader.heading_for_fragment(fragment));
                let scrolling = reader.scrolling;
                self.reader = Some(reader);
                self.path = Some(path);
                self.error = None;
                if let Some(index) = target {
                    return Task::done(Action::App(Message::SelectHeading(index)));
                }
                if scrolling && self.scroll_y > 0.0 {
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
            Message::Loaded(_, _, _, Err(error)) => self.error = Some(error),
            Message::ToggleLayout => {
                if let Some(r) = &mut self.reader {
                    if r.scrolling {
                        r.anchor.block = r.block_at_offset(self.scroll_y);
                    }
                    r.scrolling = !r.scrolling;
                    if r.scrolling {
                        let block = r.anchor.block;
                        self.save_position();
                        return Task::done(Action::App(Message::SelectHeading(block)));
                    }
                }
                self.save_position();
            }
            Message::ToggleContents => self.show_contents = !self.show_contents,
            Message::ToggleAbout => self.set_show_context(!self.core.window.show_context),
            Message::LaunchUrl(url) => {
                if let Err(error) = open::that_detached(url) {
                    self.error = Some(error.to_string());
                }
            }
            Message::Spread(index) => {
                if let Some(r) = &mut self.reader {
                    r.spread = [DualPageMode::Auto, DualPageMode::Off, DualPageMode::On][index];
                }
            }
            Message::CloseImage => self.image = None,
            Message::SelectHeading(index) => {
                if let Some(r) = &mut self.reader {
                    let y = r.select_block(index);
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
                if let Some(r) = &mut self.reader {
                    r.font_size = size;
                }
            }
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
                        if let Some(index) = r.heading_for_fragment(&fragment) {
                            return Task::done(Action::App(Message::SelectHeading(index)));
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
        let blocks = load(&document).unwrap();
        assert!(blocks.iter().any(
            |b| matches!(b, epub::ContentBlock::Svg { content, .. } if content.contains("<svg"))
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
        assert_eq!(read_position(&config, first), Some((3, 2, 7, 42.0, false)));
        assert_eq!(read_position(&config, second), Some((5, 0, 0, 18.0, true)));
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
        let blocks = load(&document).unwrap();
        server.join().unwrap();
        assert!(blocks.iter().any(
            |b| matches!(b, epub::ContentBlock::Svg { content, .. } if content.contains("<svg"))
        ));
    }

    #[test]
    fn concepts_fixture_contains_readable_structures() {
        let source = include_str!("../fixtures/concepts.md");
        let blocks = cosmic_markdown::parse(source, &mut |_| None).unwrap();
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, epub::ContentBlock::Heading { .. }))
        );
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, epub::ContentBlock::Table { .. }))
        );
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, epub::ContentBlock::Preformatted { .. }))
        );
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, epub::ContentBlock::BlockQuote { .. }))
        );
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, epub::ContentBlock::OrderedList { .. }))
        );
        assert!(blocks.iter().any(|b| matches!(b, epub::ContentBlock::UnorderedList { items } if items.iter().any(|item| item.text.contains('☑')))));
        assert!(blocks.iter().any(|b| matches!(b, epub::ContentBlock::BlockQuote { children } if children.iter().any(|child| matches!(child, epub::ContentBlock::UnorderedList { items } if items.iter().any(|item| item.text.contains("Nested item")))))));
        assert!(
            blocks
                .iter()
                .any(|b| matches!(b, epub::ContentBlock::HorizontalRule))
        );
    }

    #[tokio::test]
    async fn reader_with_contents_golden() {
        cosmic_golden::init();
        i18n::init();
        let source = include_str!("../fixtures/concepts.md");
        let blocks = cosmic_markdown::parse(source, &mut |_| None).unwrap();
        let (mut app, _) = App::init(Core::default(), None);
        app.reader = Some(Reader::new(blocks));
        cosmic_golden::assert_snapshot!("markdown_with_contents", app.view(), 1000, 700);
    }
}
mod i18n;
use i18n::fl;
