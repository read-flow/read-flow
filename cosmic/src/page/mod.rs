// SPDX-License-Identifier: AGPL-3.0-or-later
// pages
pub(crate) mod activity;
pub(crate) mod dashboard;
pub(crate) mod document_details;
mod document_list;
pub(crate) mod epub_viewer;
pub mod image_viewer;
pub(crate) mod mu_pdf_viewer;
mod online_library;
mod preferences;
mod server_log;
mod traits;

use core::panic;
use std::sync::Arc;

pub use activity::ActivityMessage;
use activity::ActivityOutput;
pub use activity::ActivityPage;
use cosmic::Action;
use cosmic::Apply;
use cosmic::Element;
use cosmic::Task;
use cosmic::iced::core::SmolStr;
use cosmic::iced::keyboard::Key;
use cosmic::iced::keyboard::Modifiers;
use cosmic::task;
use cosmic::widget;
pub use dashboard::DashboardMessage;
use dashboard::DashboardOutput;
use dashboard::DashboardPage;
use indexmap::IndexMap;
pub use online_library::OnlineLibraryMessage;
use online_library::OnlineLibraryOutput;
pub use online_library::OnlineLibraryPage;
pub use preferences::PreferencesMessage;
pub use preferences::PreferencesOutput;
pub use preferences::PreferencesPage;
#[cfg(feature = "screenshot-tool")]
pub use preferences::PreferencesSection;
use read_flow_core::api::ReadingStatus;
use read_flow_core::client::FilesClient;
pub use server_log::ServerLogMessage;
use server_log::ServerLogOutput;
pub use server_log::ServerLogPage;
pub use server_log::ServerStatus;
pub use traits::Page;
use url::Url;

use crate::ApplicationModule;
use crate::aggregator::Document;
use crate::aggregator::DocumentType;
use crate::app::ContextView;
use crate::client::ClientSelector;
use crate::config::Config;
use crate::cosmic_ext::ActionExt;
use crate::document_provider::DocumentProvider;
use crate::fl;
use crate::layout::full_page;
use crate::logging::LogBus;
use crate::page::document_details::DocumentDetails;
use crate::page::document_details::DocumentDetailsMessage;
use crate::page::document_details::DocumentDetailsOutput;
use crate::page::document_list::DocumentList;
pub use crate::page::document_list::DocumentListMessage;
use crate::page::document_list::DocumentListOutput;
use crate::page::epub_viewer::EpubViewer;
use crate::page::epub_viewer::EpubViewerMessage;
use crate::page::epub_viewer::EpubViewerOutput;
use crate::page::image_viewer::ImageViewer;
use crate::page::image_viewer::ImageViewerMessage;
use crate::page::image_viewer::ImageViewerOutput;
pub use crate::page::image_viewer::ViewerImage;
use crate::page::mu_pdf_viewer::MuPdfViewer;
use crate::page::mu_pdf_viewer::MuPdfViewerMessage;
use crate::page::mu_pdf_viewer::MuPdfViewerOutput;
use crate::reading_progress::ReadingProgress;
use crate::reading_progress::merge;

type Fingerprint = String;

pub struct PageInfo {
    pub icon_name: &'static str,
    pub label: String,
    pub parent: Option<PageSelector>,
}

pub struct Pages {
    document_provider: Arc<DocumentProvider>,
    application_module: Arc<ApplicationModule>,
    /// Whether developer-only controls (e.g. raw HTML view) are shown, set via `--debug`.
    debug: bool,

    dashboard: DashboardPage,
    preferences: PreferencesPage,
    online_library: OnlineLibraryPage,
    documents: DocumentList,
    server_log: ServerLogPage,
    activity: ActivityPage,
    document_details: IndexMap<Fingerprint, DocumentDetails>,
    epub_viewers: IndexMap<Fingerprint, EpubViewer>,
    mu_pdf_viewers: IndexMap<Fingerprint, MuPdfViewer>,
    image_viewers: IndexMap<u64, ImageViewer>,
    next_image_viewer_id: u64,
    active: PageSelector,
    page_order: IndexMap<PageSelector, PageInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PageSelector {
    Dashboard,
    Preferences,
    OnlineLibrary,
    Documents,
    ServerLog,
    Activity,
    DocumentDetails(Fingerprint),
    EpubViewer(Fingerprint),
    MuPdfViewer(Fingerprint),
    ImageViewer(u64),
}

#[derive(Debug, Clone)]
pub enum PageOutput {
    PageAdded(PageSelector),
    TogglePage(PageSelector),
    PageRemoved(PageSelector),
    Scan,
    OpenContext,
    StartServer,
    StopServer,
    RestartServer,
    ReloadServerConfig,
    CloseContext,
    SwitchLanguage(Vec<i18n_embed::unic_langid::LanguageIdentifier>),
}

#[derive(Debug, Clone)]
pub enum PageMessage {
    Dashboard(DashboardMessage),
    Preferences(PreferencesMessage),
    OnlineLibrary(OnlineLibraryMessage),
    ServerLog(ServerLogMessage),
    Activity(ActivityMessage),
    AddRemote(Url, String, String),
    EditRemote(Url, Url, String, String),
    DeleteRemote(Url),
    Documents(DocumentListMessage),
    DocumentDetails(Fingerprint, DocumentDetailsMessage),
    OpenDocumentDetails(Document),
    CloseDocumentDetails(Fingerprint),
    OpenInMuPdfViewer(Document),
    OpenInExternalViewer(Document),
    EpubViewer(Fingerprint, EpubViewerMessage),
    OpenDocument(Document),
    CloseEpubViewer(Fingerprint, Option<ReadingProgress>),
    MuPdfViewer(Fingerprint, MuPdfViewerMessage),
    CloseMuPdfViewer(Fingerprint, Option<ReadingProgress>),
    ImageViewer(u64, ImageViewerMessage),
    OpenImageViewer(ViewerImage),
    CloseImageViewer(u64),
    RequestClosePage(PageSelector),
    KeyEvent(PageSelector, Modifiers, Key, Option<SmolStr>),
    ModifiersChanged(PageSelector, Modifiers),
    NavigateToDocumentsWithStatus(ReadingStatus),
    NavigateToDocumentsWithType(DocumentType),
    Refresh,
    Noop,
    Out(PageOutput),
}

impl From<OnlineLibraryMessage> for PageMessage {
    fn from(msg: OnlineLibraryMessage) -> Self {
        Self::OnlineLibrary(msg)
    }
}

impl From<DocumentListMessage> for PageMessage {
    fn from(source: DocumentListMessage) -> Self {
        Self::Documents(source)
    }
}

impl From<PreferencesMessage> for PageMessage {
    fn from(source: PreferencesMessage) -> Self {
        Self::Preferences(source)
    }
}

impl From<ActivityMessage> for PageMessage {
    fn from(source: ActivityMessage) -> Self {
        Self::Activity(source)
    }
}

macro_rules! with_active_page {
    ($self:expr, $selector:expr, |$page:ident, $mapper:ident| $body:expr) => {
        match $selector {
            PageSelector::Dashboard => {
                let $page = Some(&$self.dashboard);
                let $mapper = map_dashboard_message;
                $body
            }
            PageSelector::Preferences => {
                let $page = Some(&$self.preferences);
                let $mapper = map_preferences_message;
                $body
            }
            PageSelector::OnlineLibrary => {
                let $page = Some(&$self.online_library);
                let $mapper = map_online_library_message;
                $body
            }
            PageSelector::Documents => {
                let $page = Some(&$self.documents);
                let $mapper = map_document_list_message;
                $body
            }
            PageSelector::ServerLog => {
                let $page = Some(&$self.server_log);
                let $mapper = map_server_log_message;
                $body
            }
            PageSelector::Activity => {
                let $page = Some(&$self.activity);
                let $mapper = map_activity_message;
                $body
            }
            PageSelector::DocumentDetails(fingerprint) => {
                let $page = $self.document_details.get(fingerprint);
                let fingerprint = fingerprint.clone();
                let $mapper = move |msg| map_document_details_message(fingerprint.clone(), msg);
                $body
            }
            PageSelector::EpubViewer(fingerprint) => {
                let $page = $self.epub_viewers.get(fingerprint);
                let fingerprint = fingerprint.clone();
                let $mapper = move |msg| map_epub_viewer_message(fingerprint.clone(), msg);
                $body
            }
            PageSelector::MuPdfViewer(fingerprint) => {
                let $page = $self.mu_pdf_viewers.get(fingerprint);
                let fingerprint = fingerprint.clone();
                let $mapper = move |msg| map_mu_pdf_viewer_message(fingerprint.clone(), msg);
                $body
            }
            PageSelector::ImageViewer(id) => {
                let $page = $self.image_viewers.get(id);
                let id = *id;
                let $mapper = move |msg| map_image_viewer_message(id, msg);
                $body
            }
        }
    };
}

fn page_not_found<'a, M: 'a>() -> Element<'a, M> {
    widget::text::title1(fl!("page-not-found")).apply(full_page)
}

impl Pages {
    pub fn new(
        application_module: Arc<ApplicationModule>,
        document_provider: Arc<DocumentProvider>,
        config: Config,
        log_bus: LogBus,
        debug: bool,
    ) -> (Self, Task<Action<PageMessage>>) {
        let (preferences, init_preferences) = PreferencesPage::new(
            application_module.clone(),
            config,
            document_provider.clone(),
        );

        let (documents, init_documents) = DocumentList::new(document_provider.clone());
        let (dashboard, init_dashboard) = DashboardPage::new(document_provider.clone());
        let (online_library, init_online_library) =
            OnlineLibraryPage::new(application_module.clone());

        let server_log = ServerLogPage::new(log_bus);
        let (activity, init_activity) = ActivityPage::new(application_module.clone());

        let tasks = vec![
            init_preferences.map(ActionExt::map_into),
            init_documents.map(ActionExt::map_into),
            init_dashboard.map(|action| action.map(map_dashboard_message)),
            init_online_library.map(|action| action.map(map_online_library_message)),
            init_activity.map(|action| action.map(map_activity_message)),
        ];

        (
            Self {
                document_provider,
                application_module,
                debug,
                dashboard,
                preferences,
                online_library,
                documents,
                server_log,
                activity,
                document_details: Default::default(),
                epub_viewers: Default::default(),
                mu_pdf_viewers: Default::default(),
                image_viewers: Default::default(),
                next_image_viewer_id: 0,
                active: PageSelector::Dashboard,
                page_order: Default::default(),
            },
            task::batch(tasks),
        )
    }

    pub fn update_app_config(&mut self, config: &Config) {
        self.preferences.update_config(config.clone());
    }

    pub fn active_page(&self) -> &PageSelector {
        &self.active
    }

    pub fn activate(&mut self, selector: PageSelector) {
        self.active = selector;
    }

    pub fn page_list(&self) -> &IndexMap<PageSelector, PageInfo> {
        &self.page_order
    }

    pub fn register_page(
        &mut self,
        selector: PageSelector,
        icon_name: &'static str,
        label: String,
        parent: Option<PageSelector>,
    ) {
        self.page_order.insert(
            selector,
            PageInfo {
                icon_name,
                label,
                parent,
            },
        );
    }

    fn deactivate_page(&mut self, selector: &PageSelector) {
        if let Some(info) = self.page_order.swap_remove(selector)
            && self.active == *selector
        {
            self.active = info
                .parent
                .filter(|p| self.page_order.contains_key(p))
                .unwrap_or(PageSelector::Dashboard);
        }
    }

    pub fn nav_tree(
        &self,
        selector: &PageSelector,
        is_active: bool,
    ) -> Option<cosmic_reader_widgets::NavItem<PageMessage>> {
        with_active_page!(self, selector, |page, mapper| {
            page.and_then(|p| p.nav_tree(is_active).map(|item| item.map(&mapper)))
        })
    }

    pub fn display_name<'a>(&'a self, page_selector: &'a PageSelector) -> String {
        match &page_selector {
            PageSelector::Dashboard => fl!("dashboard-page-title"),
            PageSelector::Preferences => fl!("preferences-page-title"),
            PageSelector::OnlineLibrary => fl!("online-library-page-title"),
            PageSelector::ServerLog => fl!("server-log-page-title"),
            PageSelector::Activity => fl!("activity-page-title"),
            PageSelector::Documents => "Documents".to_string(),
            PageSelector::DocumentDetails(fingerprint) => self
                .document_details
                .get(fingerprint)
                .map(|p| p.display_name())
                .unwrap_or_default(),
            PageSelector::EpubViewer(fingerprint) => self
                .epub_viewers
                .get(fingerprint)
                .map(|p| p.display_name())
                .unwrap_or_default(),
            PageSelector::MuPdfViewer(fingerprint) => self
                .mu_pdf_viewers
                .get(fingerprint)
                .map(|p| p.display_name())
                .unwrap_or_default(),
            PageSelector::ImageViewer(id) => self
                .image_viewers
                .get(id)
                .map(|p| p.display_name())
                .unwrap_or_default(),
        }
    }

    pub fn dialog<'a>(&'a self, active_page: &'a PageSelector) -> Option<Element<'a, PageMessage>> {
        with_active_page!(self, active_page, |page, mapper| {
            page.and_then(|p| p.dialog().map(|e| e.map(mapper)))
        })
    }

    pub fn view<'a>(&'a self, active_page: &'a PageSelector) -> Element<'a, PageMessage> {
        with_active_page!(self, active_page, |page, mapper| {
            page.map(|p| p.view().map(mapper))
                .unwrap_or_else(page_not_found)
        })
    }

    #[allow(clippy::clone_on_copy)]
    pub fn view_header_start<'a>(
        &'a self,
        active_page: &'a PageSelector,
    ) -> Vec<Element<'a, PageMessage>> {
        with_active_page!(self, active_page, |page, mapper| {
            page.map(move |p| {
                p.view_header_start()
                    .into_iter()
                    .map(|e| e.map(mapper.clone()))
                    .collect()
            })
            .unwrap_or_default()
        })
    }

    #[allow(clippy::clone_on_copy)]
    pub fn view_header_center<'a>(
        &'a self,
        active_page: &'a PageSelector,
    ) -> Vec<Element<'a, PageMessage>> {
        with_active_page!(self, active_page, |page, mapper| {
            page.map(move |p| {
                p.view_header_center()
                    .into_iter()
                    .map(|e| e.map(mapper.clone()))
                    .collect()
            })
            .unwrap_or_default()
        })
    }

    #[allow(clippy::clone_on_copy)]
    pub fn view_header_end<'a>(
        &'a self,
        active_page: &'a PageSelector,
    ) -> Vec<Element<'a, PageMessage>> {
        with_active_page!(self, active_page, |page, mapper| {
            page.map(move |p| {
                p.view_header_end()
                    .into_iter()
                    .map(|e| e.map(mapper.clone()))
                    .collect()
            })
            .unwrap_or_default()
        })
    }

    pub fn view_context<'a>(
        &'a self,
        active_page: &'a PageSelector,
    ) -> ContextView<'a, PageMessage> {
        with_active_page!(self, active_page, |page, mapper| {
            page.map(|p| p.view_context().map(mapper))
                .unwrap_or_else(|| ContextView {
                    title: fl!("page-not-found"),
                    content: page_not_found(),
                })
        })
    }

    /// Save reading progress for every currently open EPUB/MuPDF viewer.
    /// Called when the application is closing — viewers that were never
    /// individually closed (and so never hit `CloseEpubViewer`/
    /// `CloseMuPdfViewer`) get one last chance to persist.
    pub fn save_all_reading_progress(&self) -> Task<Action<PageMessage>> {
        let document_provider = self.document_provider.clone();
        let saves: Vec<(Fingerprint, ReadingProgress)> = self
            .epub_viewers
            .iter()
            .filter_map(|(fingerprint, viewer)| {
                viewer
                    .current_progress()
                    .map(|progress| (fingerprint.clone(), progress))
            })
            .chain(
                self.mu_pdf_viewers
                    .iter()
                    .filter_map(|(fingerprint, viewer)| {
                        viewer
                            .current_progress()
                            .map(|progress| (fingerprint.clone(), progress))
                    }),
            )
            .collect();

        if saves.is_empty() {
            return Task::none();
        }

        task::future(async move {
            for (fingerprint, progress) in saves {
                save_reading_state(&document_provider, fingerprint, progress).await;
            }
            PageMessage::Noop
        })
    }

    pub fn update(&mut self, message: PageMessage) -> Task<Action<PageMessage>> {
        tracing::debug!("received: {message:?}");
        match message {
            PageMessage::Noop => Task::none(),
            PageMessage::NavigateToDocumentsWithStatus(status) => {
                let filter_task = self
                    .documents
                    .update(DocumentListMessage::StatusFilterChanged(Some(status)))
                    .map(|action| action.map(map_document_list_message));
                let nav_task = task::message(PageMessage::Out(PageOutput::TogglePage(
                    PageSelector::Documents,
                )));
                Task::batch([filter_task, nav_task])
            }
            PageMessage::NavigateToDocumentsWithType(type_) => {
                let filter_task = self
                    .documents
                    .update(DocumentListMessage::TypeFilterChanged(Some(type_)))
                    .map(|action| action.map(map_document_list_message));
                let nav_task = task::message(PageMessage::Out(PageOutput::TogglePage(
                    PageSelector::Documents,
                )));
                Task::batch([filter_task, nav_task])
            }
            PageMessage::Dashboard(msg) => self
                .dashboard
                .update(msg)
                .map(|action| action.map(map_dashboard_message)),
            PageMessage::Refresh => {
                let mut messages = self
                    .document_details
                    .iter()
                    .map(|(fingerprint, _)| {
                        task::message(PageMessage::DocumentDetails(
                            fingerprint.clone(),
                            DocumentDetailsMessage::RefreshDocument,
                        ))
                    })
                    .collect::<Vec<_>>();
                messages.push(task::message(PageMessage::from(
                    DocumentListMessage::LoadArchive,
                )));
                messages.push(task::message(PageMessage::Dashboard(
                    DashboardMessage::LoadDashboard,
                )));
                Task::batch(messages)
            }
            PageMessage::DocumentDetails(fingerprint, message) => self.document_details
                [&fingerprint]
                .update(message)
                .map(move |action| {
                    let fingerprint = fingerprint.clone();
                    action.map(move |msg| map_document_details_message(fingerprint.clone(), msg))
                }),
            PageMessage::AddRemote(url, user_id, passphrase) => {
                let private_mode = self.preferences.current_private_mode();
                let document_provider = self.document_provider.clone();
                task::future(async move {
                    tracing::debug!("adding remote client: {url}");
                    document_provider
                        .add_client(
                            FilesClient::new(url, user_id, passphrase, private_mode)
                                .unwrap()
                                .into(),
                        )
                        .await;
                    PageMessage::Noop
                })
            }
            PageMessage::EditRemote(old_url, new_url, user_id, passphrase) => {
                let selector = ClientSelector::Remote(old_url);
                let private_mode = self.preferences.current_private_mode();
                let document_provider = self.document_provider.clone();
                task::future(async move {
                    document_provider.remove_client(&selector).await;
                    document_provider
                        .add_client(
                            FilesClient::new(new_url, user_id, passphrase, private_mode)
                                .unwrap()
                                .into(),
                        )
                        .await;
                    PageMessage::Noop
                })
            }
            PageMessage::DeleteRemote(url) => {
                let selector = ClientSelector::Remote(url.clone());
                let document_provider = self.document_provider.clone();
                task::future(async move {
                    tracing::debug!("removing remote client: {url}");
                    document_provider.remove_client(&selector).await;
                    PageMessage::Noop
                })
            }
            PageMessage::Preferences(preferences_message) => self
                .preferences
                .update(preferences_message)
                .map(move |action| action.map(map_preferences_message)),
            PageMessage::OnlineLibrary(msg) => self
                .online_library
                .update(msg)
                .map(move |action| action.map(map_online_library_message)),
            PageMessage::ServerLog(msg) => self
                .server_log
                .update(msg)
                .map(move |action| action.map(map_server_log_message)),
            PageMessage::Activity(msg) => self
                .activity
                .update(msg)
                .map(move |action| action.map(map_activity_message)),
            PageMessage::Documents(document_list_message) => self
                .documents
                .update(document_list_message)
                .map(move |action| action.map(map_document_list_message)),
            PageMessage::CloseDocumentDetails(fingerprint) => {
                let selector = PageSelector::DocumentDetails(fingerprint.clone());
                let _ = self.document_details.swap_remove(&fingerprint);
                self.deactivate_page(&selector);
                task::message(PageMessage::Out(PageOutput::PageRemoved(selector)))
            }
            PageMessage::OpenDocumentDetails(document) => {
                let fingerprint = document.document_guid.clone();
                let document_icon = document
                    .contents
                    .first()
                    .map(|c| c.type_.get_file_type_icon())
                    .unwrap_or("text-x-generic-symbolic");

                if self.document_details.contains_key(&fingerprint) {
                    task::message(PageMessage::Out(PageOutput::TogglePage(
                        PageSelector::DocumentDetails(fingerprint),
                    )))
                } else {
                    let parent = self.active.clone();
                    let fingerprint_1 = fingerprint.clone();
                    let (document_details, initialization) = DocumentDetails::new(
                        document,
                        self.documents.document_provider.clone(),
                        self.application_module.clone(),
                    );
                    self.document_details
                        .insert(fingerprint.clone(), document_details);
                    let selector = PageSelector::DocumentDetails(fingerprint);
                    let label = self.display_name(&selector);
                    self.register_page(selector.clone(), document_icon, label, Some(parent));
                    self.active = selector.clone();
                    initialization
                        .map(move |action| {
                            let fingerprint = fingerprint_1.clone();
                            action.map(move |msg| {
                                map_document_details_message(fingerprint.clone(), msg)
                            })
                        })
                        .chain(task::message(PageMessage::Out(PageOutput::PageAdded(
                            selector,
                        ))))
                }
            }
            PageMessage::KeyEvent(page, modifiers, key, text) => match page {
                PageSelector::EpubViewer(fingerprint) => {
                    let Some(viewer) = self.epub_viewers.get_mut(&fingerprint) else {
                        return Task::none();
                    };
                    viewer
                        .update(EpubViewerMessage::Key(modifiers, key, text))
                        .map(move |action| {
                            let fingerprint = fingerprint.clone();
                            action.map(move |msg| map_epub_viewer_message(fingerprint.clone(), msg))
                        })
                }
                PageSelector::MuPdfViewer(fingerprint) => {
                    let Some(viewer) = self.mu_pdf_viewers.get_mut(&fingerprint) else {
                        return Task::none();
                    };
                    viewer
                        .update(MuPdfViewerMessage::Key(modifiers, key, text))
                        .map(move |action| {
                            let fingerprint = fingerprint.clone();
                            action
                                .map(move |msg| map_mu_pdf_viewer_message(fingerprint.clone(), msg))
                        })
                }
                PageSelector::Documents => self
                    .documents
                    .update(DocumentListMessage::Key(modifiers, key))
                    .map(|action| action.map(map_document_list_message)),
                PageSelector::DocumentDetails(fingerprint) => {
                    let Some(details) = self.document_details.get_mut(&fingerprint) else {
                        return Task::none();
                    };
                    details
                        .update(DocumentDetailsMessage::Key(modifiers, key))
                        .map(move |action| {
                            let fingerprint = fingerprint.clone();
                            action.map(move |msg| {
                                map_document_details_message(fingerprint.clone(), msg)
                            })
                        })
                }
                PageSelector::ImageViewer(id) => {
                    let Some(viewer) = self.image_viewers.get_mut(&id) else {
                        return Task::none();
                    };
                    viewer
                        .update(ImageViewerMessage::Key(modifiers, key))
                        .map(move |action| action.map(move |msg| map_image_viewer_message(id, msg)))
                }
                PageSelector::Preferences => self
                    .preferences
                    .update(PreferencesMessage::Key(modifiers, key))
                    .map(move |action| action.map(map_preferences_message)),
                PageSelector::ServerLog => self
                    .server_log
                    .update(ServerLogMessage::Key(modifiers, key))
                    .map(|action| action.map(map_server_log_message)),
                PageSelector::Activity => self
                    .activity
                    .update(ActivityMessage::Key(modifiers, key))
                    .map(|action| action.map(map_activity_message)),
                _ => Task::none(),
            },
            PageMessage::ModifiersChanged(page, modifiers) => match page {
                PageSelector::EpubViewer(fingerprint) => {
                    let Some(viewer) = self.epub_viewers.get_mut(&fingerprint) else {
                        return Task::none();
                    };
                    viewer
                        .update(EpubViewerMessage::ModifiersChanged(modifiers))
                        .map(move |action| {
                            let fingerprint = fingerprint.clone();
                            action.map(move |msg| map_epub_viewer_message(fingerprint.clone(), msg))
                        })
                }
                PageSelector::MuPdfViewer(fingerprint) => {
                    let Some(viewer) = self.mu_pdf_viewers.get_mut(&fingerprint) else {
                        return Task::none();
                    };
                    viewer
                        .update(MuPdfViewerMessage::ModifiersChanged(modifiers))
                        .map(move |action| {
                            let fingerprint = fingerprint.clone();
                            action
                                .map(move |msg| map_mu_pdf_viewer_message(fingerprint.clone(), msg))
                        })
                }
                _ => Task::none(),
            },
            PageMessage::MuPdfViewer(fingerprint, message) => {
                let Some(viewer) = self.mu_pdf_viewers.get_mut(&fingerprint) else {
                    return Task::none();
                };
                viewer.update(message).map(move |action| {
                    let fingerprint = fingerprint.clone();
                    action.map(move |msg| map_mu_pdf_viewer_message(fingerprint.clone(), msg))
                })
            }
            PageMessage::CloseMuPdfViewer(fingerprint, progress_info) => {
                let selector = PageSelector::MuPdfViewer(fingerprint.clone());
                let _ = self.mu_pdf_viewers.swap_remove(&fingerprint);
                self.deactivate_page(&selector);

                let mut tasks = vec![task::message(PageMessage::Out(PageOutput::PageRemoved(
                    selector,
                )))];

                if let Some(progress) = progress_info {
                    tasks.push(save_reading_state_task(
                        self.document_provider.clone(),
                        fingerprint,
                        progress,
                    ));
                }

                Task::batch(tasks)
            }
            PageMessage::EpubViewer(fingerprint, message) => {
                let Some(viewer) = self.epub_viewers.get_mut(&fingerprint) else {
                    return Task::none();
                };
                viewer.update(message).map(move |action| {
                    let fingerprint = fingerprint.clone();
                    action.map(move |msg| map_epub_viewer_message(fingerprint.clone(), msg))
                })
            }
            PageMessage::ImageViewer(id, message) => {
                let Some(viewer) = self.image_viewers.get_mut(&id) else {
                    return Task::none();
                };
                viewer
                    .update(message)
                    .map(move |action| action.map(move |msg| map_image_viewer_message(id, msg)))
            }
            PageMessage::OpenImageViewer(image) => {
                let id = self.next_image_viewer_id;
                self.next_image_viewer_id += 1;
                self.image_viewers.insert(id, ImageViewer::new(id, image));
                let selector = PageSelector::ImageViewer(id);
                self.activate_new_viewer(selector, "image-x-generic-symbolic", Task::none())
            }
            PageMessage::CloseImageViewer(id) => {
                let selector = PageSelector::ImageViewer(id);
                let _ = self.image_viewers.swap_remove(&id);
                self.deactivate_page(&selector);
                task::message(PageMessage::Out(PageOutput::PageRemoved(selector)))
            }
            PageMessage::RequestClosePage(selector) => match selector {
                PageSelector::DocumentDetails(fingerprint) => {
                    task::message(PageMessage::CloseDocumentDetails(fingerprint))
                }
                PageSelector::EpubViewer(fingerprint) => {
                    let progress = self
                        .epub_viewers
                        .get(&fingerprint)
                        .and_then(EpubViewer::current_progress);
                    task::message(PageMessage::CloseEpubViewer(fingerprint, progress))
                }
                PageSelector::MuPdfViewer(fingerprint) => {
                    let progress = self
                        .mu_pdf_viewers
                        .get(&fingerprint)
                        .and_then(MuPdfViewer::current_progress);
                    task::message(PageMessage::CloseMuPdfViewer(fingerprint, progress))
                }
                PageSelector::ImageViewer(id) => task::message(PageMessage::CloseImageViewer(id)),
                _ => Task::none(),
            },
            PageMessage::OpenDocument(document) => {
                let type_ = document
                    .contents
                    .first()
                    .map(|c| c.type_)
                    .unwrap_or(DocumentType::Other);
                match type_ {
                    DocumentType::Epub => self.open_epub_viewer(document),
                    DocumentType::Other => self.open_in_external_viewer(document),
                    _ => self.open_mupdf_viewer(document),
                }
            }
            PageMessage::OpenInMuPdfViewer(document) => self.open_mupdf_viewer(document),
            PageMessage::OpenInExternalViewer(document) => self.open_in_external_viewer(document),
            PageMessage::CloseEpubViewer(fingerprint, progress_info) => {
                let selector = PageSelector::EpubViewer(fingerprint.clone());
                let _ = self.epub_viewers.swap_remove(&fingerprint);
                self.deactivate_page(&selector);

                let mut tasks = vec![task::message(PageMessage::Out(PageOutput::PageRemoved(
                    selector,
                )))];

                if let Some(progress) = progress_info {
                    tasks.push(save_reading_state_task(
                        self.document_provider.clone(),
                        fingerprint,
                        progress,
                    ));
                }

                Task::batch(tasks)
            }
            PageMessage::Out(_) => {
                panic!("{message:?} should be handled by the parent component")
            }
        }
    }

    fn activate_new_viewer(
        &mut self,
        selector: PageSelector,
        icon: &'static str,
        initialization: Task<Action<PageMessage>>,
    ) -> Task<Action<PageMessage>> {
        let parent = self.active.clone();
        let label = self.display_name(&selector);
        self.register_page(selector.clone(), icon, label, Some(parent));
        self.active = selector.clone();
        Task::batch([
            initialization,
            task::message(PageMessage::Out(PageOutput::PageAdded(selector))),
        ])
    }

    fn open_in_external_viewer(&mut self, document: Document) -> Task<Action<PageMessage>> {
        let document_provider = self.document_provider.clone();
        task::future(async move {
            if let Err(e) = document_provider.open_document(document).await {
                tracing::error!("Failed to open file: {e}");
            }
            PageMessage::Noop
        })
    }

    fn open_mupdf_viewer(&mut self, document: Document) -> Task<Action<PageMessage>> {
        let fingerprint = document
            .contents
            .first()
            .map(|c| c.fingerprint.clone())
            .unwrap_or_default();

        if self.mu_pdf_viewers.contains_key(&fingerprint) {
            return task::message(PageMessage::Out(PageOutput::TogglePage(
                PageSelector::MuPdfViewer(fingerprint),
            )));
        }
        let fingerprint_1 = fingerprint.clone();
        let (pdf_viewer, initialization) =
            MuPdfViewer::new(document, self.document_provider.clone());
        self.mu_pdf_viewers.insert(fingerprint.clone(), pdf_viewer);
        let selector = PageSelector::MuPdfViewer(fingerprint);
        let init_task = initialization.map(move |action| {
            let fp = fingerprint_1.clone();
            action.map(move |msg| map_mu_pdf_viewer_message(fp.clone(), msg))
        });
        self.activate_new_viewer(selector, "application-pdf-symbolic", init_task)
    }

    fn open_epub_viewer(&mut self, document: Document) -> Task<Action<PageMessage>> {
        let fingerprint = document
            .contents
            .first()
            .map(|c| c.fingerprint.clone())
            .unwrap_or_default();

        if self.epub_viewers.contains_key(&fingerprint) {
            return task::message(PageMessage::Out(PageOutput::TogglePage(
                PageSelector::EpubViewer(fingerprint),
            )));
        }
        let fingerprint_1 = fingerprint.clone();
        let (epub_viewer, initialization) =
            EpubViewer::new(document, self.document_provider.clone(), self.debug);
        self.epub_viewers.insert(fingerprint.clone(), epub_viewer);
        let selector = PageSelector::EpubViewer(fingerprint);
        let init_task = initialization.map(move |action| {
            let fp = fingerprint_1.clone();
            action.map(move |msg| map_epub_viewer_message(fp.clone(), msg))
        });
        self.activate_new_viewer(selector, "application-epub+zip", init_task)
    }
}

fn map_dashboard_message(msg: DashboardMessage) -> PageMessage {
    match msg {
        DashboardMessage::Out(output) => match output {
            DashboardOutput::NavigateToDocuments => {
                PageMessage::Out(PageOutput::TogglePage(PageSelector::Documents))
            }
            DashboardOutput::NavigateToDocumentsWithStatus(status) => {
                PageMessage::NavigateToDocumentsWithStatus(status)
            }
            DashboardOutput::NavigateToDocumentsWithType(type_) => {
                PageMessage::NavigateToDocumentsWithType(type_)
            }
            DashboardOutput::NavigateToSettings => {
                PageMessage::Out(PageOutput::TogglePage(PageSelector::Preferences))
            }
            DashboardOutput::NavigateToSources => {
                PageMessage::Out(PageOutput::TogglePage(PageSelector::Preferences))
            }
            DashboardOutput::NavigateToOnlineLibrary => {
                PageMessage::Out(PageOutput::TogglePage(PageSelector::OnlineLibrary))
            }
            DashboardOutput::OpenDocument(document) => PageMessage::OpenDocument(*document),
            DashboardOutput::Scan => PageMessage::Out(PageOutput::Scan),
        },
        msg => PageMessage::Dashboard(msg),
    }
}

fn map_online_library_message(msg: OnlineLibraryMessage) -> PageMessage {
    match msg {
        OnlineLibraryMessage::Out(output) => match output {
            OnlineLibraryOutput::BookImported => PageMessage::Out(PageOutput::Scan),
            OnlineLibraryOutput::OpenContext => PageMessage::Out(PageOutput::OpenContext),
        },
        msg => PageMessage::OnlineLibrary(msg),
    }
}

fn map_server_log_message(msg: ServerLogMessage) -> PageMessage {
    match msg {
        ServerLogMessage::Out(output) => match output {
            ServerLogOutput::Start => PageMessage::Out(PageOutput::StartServer),
            ServerLogOutput::Stop => PageMessage::Out(PageOutput::StopServer),
            ServerLogOutput::Restart => PageMessage::Out(PageOutput::RestartServer),
            ServerLogOutput::ReloadConfig => PageMessage::Out(PageOutput::ReloadServerConfig),
            ServerLogOutput::OpenContext => PageMessage::Out(PageOutput::OpenContext),
            ServerLogOutput::CloseContext => PageMessage::Out(PageOutput::CloseContext),
        },
        msg => PageMessage::ServerLog(msg),
    }
}

fn map_activity_message(msg: ActivityMessage) -> PageMessage {
    match msg {
        ActivityMessage::Out(output) => match output {
            ActivityOutput::OpenContext => PageMessage::Out(PageOutput::OpenContext),
            ActivityOutput::CloseContext => PageMessage::Out(PageOutput::CloseContext),
        },
        msg => PageMessage::Activity(msg),
    }
}

fn map_preferences_message(msg: PreferencesMessage) -> PageMessage {
    match msg {
        PreferencesMessage::Out(output) => match output {
            PreferencesOutput::SourceAdded(url, user_id, passphrase) => {
                PageMessage::AddRemote(url, user_id, passphrase)
            }
            PreferencesOutput::SourceEdited(old_url, new_url, user_id, passphrase) => {
                PageMessage::EditRemote(old_url, new_url, user_id, passphrase)
            }
            PreferencesOutput::SourceDeleted(url) => PageMessage::DeleteRemote(url),
            PreferencesOutput::RestartServer => PageMessage::Out(PageOutput::RestartServer),
            PreferencesOutput::OpenContext => PageMessage::Out(PageOutput::OpenContext),
            PreferencesOutput::CloseContext => PageMessage::Out(PageOutput::CloseContext),
            PreferencesOutput::LanguageChanged(languages) => {
                PageMessage::Out(PageOutput::SwitchLanguage(languages))
            }
        },
        msg => PageMessage::Preferences(msg),
    }
}

fn map_document_list_message(msg: DocumentListMessage) -> PageMessage {
    match msg {
        DocumentListMessage::Out(message) => match message {
            DocumentListOutput::OpenDetails(document) => PageMessage::OpenDocumentDetails(document),
            DocumentListOutput::OpenDocument(document) => PageMessage::OpenDocument(document),
            DocumentListOutput::NavigateToSettings => {
                PageMessage::Out(PageOutput::TogglePage(PageSelector::Preferences))
            }
            DocumentListOutput::Scan => PageMessage::Out(PageOutput::Scan),
        },
        msg => PageMessage::Documents(msg),
    }
}

fn map_document_details_message(
    fingerprint: Fingerprint,
    msg: DocumentDetailsMessage,
) -> PageMessage {
    match msg {
        DocumentDetailsMessage::Out(message) => match message {
            DocumentDetailsOutput::Close(fingerprint) => {
                PageMessage::CloseDocumentDetails(fingerprint)
            }
            DocumentDetailsOutput::RefreshDocument(document) => {
                PageMessage::Documents(DocumentListMessage::RefreshDocument(document))
            }
            DocumentDetailsOutput::OpenDocument(document) => PageMessage::OpenDocument(document),
            DocumentDetailsOutput::OpenImageViewer(image) => PageMessage::OpenImageViewer(image),
        },
        msg => PageMessage::DocumentDetails(fingerprint, msg),
    }
}

fn map_mu_pdf_viewer_message(fingerprint: Fingerprint, msg: MuPdfViewerMessage) -> PageMessage {
    match msg {
        MuPdfViewerMessage::Out(message) => match message {
            MuPdfViewerOutput::Close(fingerprint, page_info) => {
                PageMessage::CloseMuPdfViewer(fingerprint, page_info)
            }
            MuPdfViewerOutput::OpenDocumentDetails(document) => {
                PageMessage::OpenDocumentDetails(*document)
            }
            MuPdfViewerOutput::OpenInExternalViewer(document) => {
                PageMessage::OpenInExternalViewer(*document)
            }
        },
        msg => PageMessage::MuPdfViewer(fingerprint, msg),
    }
}

fn map_epub_viewer_message(fingerprint: Fingerprint, msg: EpubViewerMessage) -> PageMessage {
    match msg {
        EpubViewerMessage::Out(message) => match message {
            EpubViewerOutput::Close(fingerprint, progress_info) => {
                PageMessage::CloseEpubViewer(fingerprint, progress_info)
            }
            EpubViewerOutput::OpenImageViewer(image) => PageMessage::OpenImageViewer(image),
            EpubViewerOutput::Activate => PageMessage::Out(PageOutput::TogglePage(
                PageSelector::EpubViewer(fingerprint),
            )),
            EpubViewerOutput::OpenDocumentDetails(document) => {
                PageMessage::OpenDocumentDetails(*document)
            }
            EpubViewerOutput::OpenInMuPdfViewer(document) => {
                PageMessage::OpenInMuPdfViewer(*document)
            }
            EpubViewerOutput::OpenInExternalViewer(document) => {
                PageMessage::OpenInExternalViewer(*document)
            }
        },
        msg => PageMessage::EpubViewer(fingerprint, msg),
    }
}

fn map_image_viewer_message(id: u64, msg: ImageViewerMessage) -> PageMessage {
    match msg {
        ImageViewerMessage::Out(message) => match message {
            ImageViewerOutput::Close(id) => PageMessage::CloseImageViewer(id),
        },
        msg => PageMessage::ImageViewer(id, msg),
    }
}

async fn save_reading_state(
    document_provider: &DocumentProvider,
    fingerprint: Fingerprint,
    progress: ReadingProgress,
) {
    let existing = {
        let aggregator = document_provider.aggregator.read().await;
        aggregator
            .get_reading_state(&fingerprint)
            .await
            .ok()
            .flatten()
    };
    let merged_position = merge(
        existing.as_ref().map(|s| s.position.as_str()),
        &progress.position,
    );

    let now = iso8601_now();
    let state = read_flow_core::api::ReadingState {
        fingerprint,
        status: 0,
        position: merged_position,
        percentage: progress.percentage,
        last_updated: now,
        status_updated_at: "1970-01-01T00:00:00Z".to_string(),
    };
    if let Err(e) = document_provider.upsert_reading_state(state).await {
        tracing::warn!("failed to save reading state: {e}");
    }
}

fn save_reading_state_task(
    document_provider: Arc<DocumentProvider>,
    fingerprint: Fingerprint,
    progress: ReadingProgress,
) -> Task<Action<PageMessage>> {
    task::future(async move {
        save_reading_state(&document_provider, fingerprint, progress).await;
        PageMessage::Noop
    })
}

/// Generate an ISO 8601 UTC timestamp string from the current system time.
fn iso8601_now() -> String {
    use std::time::SystemTime;
    use std::time::UNIX_EPOCH;

    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();

    let days = (secs / 86400) as i64;
    let time_of_day = secs % 86400;
    let hours = time_of_day / 3600;
    let minutes = (time_of_day % 3600) / 60;
    let seconds = time_of_day % 60;

    let z = days + 719468;
    let era = (if z >= 0 { z } else { z - 146096 }) / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };

    format!("{y:04}-{m:02}-{d:02}T{hours:02}:{minutes:02}:{seconds:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_document() -> Document {
        Document {
            document_guid: "doc-guid".into(),
            document_meta: Default::default(),
            contents: Vec::new(),
        }
    }

    #[test]
    fn open_in_mupdf_viewer_maps_to_page_message() {
        let document = sample_document();
        let mapped = map_epub_viewer_message(
            "fp".into(),
            EpubViewerMessage::Out(EpubViewerOutput::OpenInMuPdfViewer(Box::new(
                document.clone(),
            ))),
        );
        assert!(
            matches!(mapped, PageMessage::OpenInMuPdfViewer(d) if d.document_guid == document.document_guid)
        );
    }

    #[test]
    fn open_in_external_viewer_maps_to_page_message() {
        let document = sample_document();
        let mapped = map_epub_viewer_message(
            "fp".into(),
            EpubViewerMessage::Out(EpubViewerOutput::OpenInExternalViewer(Box::new(
                document.clone(),
            ))),
        );
        assert!(
            matches!(mapped, PageMessage::OpenInExternalViewer(d) if d.document_guid == document.document_guid)
        );
    }

    #[test]
    fn mu_pdf_viewer_open_in_external_viewer_maps_to_page_message() {
        let document = sample_document();
        let mapped = map_mu_pdf_viewer_message(
            "fp".into(),
            MuPdfViewerMessage::Out(MuPdfViewerOutput::OpenInExternalViewer(Box::new(
                document.clone(),
            ))),
        );
        assert!(
            matches!(mapped, PageMessage::OpenInExternalViewer(d) if d.document_guid == document.document_guid)
        );
    }

    #[tokio::test]
    async fn save_all_reading_progress_saves_every_open_viewer() {
        let (application_module, document_provider, _db_dir) =
            crate::test_support::document_provider().await;
        let (config, log_bus) = (Config::default(), crate::test_support::log_bus());

        let (mut pages, init_task) = Pages::new(
            application_module.clone(),
            document_provider.clone(),
            config,
            log_bus,
            false,
        );
        crate::test_support::drain(init_task).await;

        let epub_file = crate::page::epub_viewer::test_helper::EpubBuilder::new("Test")
            .body("<p>Hello</p>")
            .build();
        let (epub_document, _epub_dir) = crate::test_support::scan_and_fetch_document(
            &application_module,
            &document_provider,
            epub_file.path().to_path_buf(),
            "test.epub",
        )
        .await;
        let (pdf_document, _pdf_dir) = crate::test_support::scan_and_fetch_document(
            &application_module,
            &document_provider,
            crate::bdd::fixtures::sample_pdf_path(),
            "sample.pdf",
        )
        .await;
        let epub_fingerprint = epub_document.contents[0].fingerprint.clone();
        let pdf_fingerprint = pdf_document.contents[0].fingerprint.clone();

        for document in [epub_document, pdf_document] {
            let messages =
                crate::test_support::drain(pages.update(PageMessage::OpenDocument(document))).await;
            for message in messages {
                if !matches!(message, PageMessage::Out(_)) {
                    let _ = pages.update(message);
                }
            }
        }

        crate::test_support::drain(pages.save_all_reading_progress()).await;

        let aggregator = document_provider.aggregator.read().await;
        let epub_state = aggregator
            .get_reading_state(&epub_fingerprint)
            .await
            .expect("query epub reading state")
            .expect("epub reading state saved");
        assert!(epub_state.position.contains("cfi"));
        let pdf_state = aggregator
            .get_reading_state(&pdf_fingerprint)
            .await
            .expect("query pdf reading state")
            .expect("pdf reading state saved");
        assert!(pdf_state.position.contains("\"page\":1"));
    }

    #[tokio::test]
    async fn save_all_reading_progress_is_a_noop_with_no_open_viewers() {
        let (application_module, document_provider, _db_dir) =
            crate::test_support::document_provider().await;
        let (pages, init_task) = Pages::new(
            application_module,
            document_provider,
            Config::default(),
            crate::test_support::log_bus(),
            false,
        );
        crate::test_support::drain(init_task).await;

        let messages = crate::test_support::drain(pages.save_all_reading_progress()).await;
        assert!(messages.is_empty());
    }

    #[tokio::test]
    async fn request_close_page_for_document_details_forwards_to_close_document_details() {
        let (application_module, document_provider, _db_dir) =
            crate::test_support::document_provider().await;
        let (mut pages, init_task) = Pages::new(
            application_module.clone(),
            document_provider.clone(),
            Config::default(),
            crate::test_support::log_bus(),
            false,
        );
        crate::test_support::drain(init_task).await;

        let epub_file = crate::page::epub_viewer::test_helper::EpubBuilder::new("Test")
            .body("<p>Hello</p>")
            .build();
        let (document, _fixture_dir) = crate::test_support::scan_and_fetch_document(
            &application_module,
            &document_provider,
            epub_file.path().to_path_buf(),
            "test.epub",
        )
        .await;
        let fingerprint = document.document_guid.clone();

        crate::test_support::drain(pages.update(PageMessage::OpenDocumentDetails(document))).await;
        assert!(pages.document_details.contains_key(&fingerprint));

        let messages = crate::test_support::drain(pages.update(PageMessage::RequestClosePage(
            PageSelector::DocumentDetails(fingerprint.clone()),
        )))
        .await;

        assert!(
            messages
                .iter()
                .any(|m| matches!(m, PageMessage::CloseDocumentDetails(fp) if *fp == fingerprint))
        );
    }

    #[tokio::test]
    async fn request_close_page_for_mupdf_viewer_carries_current_progress() {
        let (application_module, document_provider, _db_dir) =
            crate::test_support::document_provider().await;
        let (mut pages, init_task) = Pages::new(
            application_module.clone(),
            document_provider.clone(),
            Config::default(),
            crate::test_support::log_bus(),
            false,
        );
        crate::test_support::drain(init_task).await;

        let (pdf_document, _pdf_dir) = crate::test_support::scan_and_fetch_document(
            &application_module,
            &document_provider,
            crate::bdd::fixtures::sample_pdf_path(),
            "sample.pdf",
        )
        .await;
        let fingerprint = pdf_document
            .contents
            .first()
            .map(|c| c.fingerprint.clone())
            .unwrap_or_default();

        let messages =
            crate::test_support::drain(pages.update(PageMessage::OpenInMuPdfViewer(pdf_document)))
                .await;
        for message in messages {
            if !matches!(message, PageMessage::Out(_)) {
                let _ = pages.update(message);
            }
        }
        assert!(pages.mu_pdf_viewers.contains_key(&fingerprint));

        let messages = crate::test_support::drain(pages.update(PageMessage::RequestClosePage(
            PageSelector::MuPdfViewer(fingerprint.clone()),
        )))
        .await;

        assert!(
            messages
                .iter()
                .any(|m| matches!(m, PageMessage::CloseMuPdfViewer(fp, _) if *fp == fingerprint))
        );
    }
}
