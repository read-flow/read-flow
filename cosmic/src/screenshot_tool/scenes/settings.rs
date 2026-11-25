//! Preferences screens, rendered with sample configuration.
//!
//! The Preferences sections are scrollable pages, and the headless renderer
//! only draws what fits in its viewport. Each section is therefore rendered
//! into a taller window and cropped to the output size, starting at the
//! row where the section's content begins.

use std::path::Path;

use cosmic_golden::HeadlessRenderer;

use crate::app::Message;
use crate::page::PageMessage;
use crate::page::PageSelector;
use crate::page::PreferencesMessage;
use crate::page::PreferencesSection;
use crate::screenshot_tool::HEIGHT;
use crate::screenshot_tool::WIDTH;
use crate::screenshot_tool::app_harness::AppHarness;

/// Window height used to lay out a whole section before cropping it.
const TALL_HEIGHT: u32 = 3200;

/// Sample configuration shown in every settings screen. All paths, users and
/// catalogs are placeholders.
const SETTINGS_CONFIG: &str = r#"
[client]
download_folder = "/home/reader/Downloads"

[scan.directories."/home/reader/Books"]
action = "Scan"
tags = ["Library"]
inherit = true

[scan.directories."/home/reader/Downloads"]
action = "Ignore"
tags = []
inherit = false

[server]
address = "0.0.0.0"
port = 8000
download_folder = "/home/reader/Read Flow Uploads"
local_user_id = "reader"
allowed_origins = ["https://read-flow.example.com"]
max_upload_bytes = 104857600

[server.authorized_users.reader]
password = "$argon2id$v=19$m=19456,t=2,p=1$ZXhhbXBsZXNhbHQ$ZXhhbXBsZWhhc2g"
roles = ["owner"]

[server.authorized_users.family]
password = "$argon2id$v=19$m=19456,t=2,p=1$ZXhhbXBsZXNhbHQ$ZmFtaWx5aGFzaA"
roles = ["reader"]

[[online_library.catalogs]]
type = "builtin"
id = "project_gutenberg"
enabled = true

[[online_library.catalogs]]
type = "builtin"
id = "standard_ebooks"
enabled = true

[[online_library.catalogs]]
type = "configured"
name = "Local OPDS"
search_url = "https://opds.example.com/search?q={searchTerms}"
enabled = true

[ui]
private_mode = false
private_tags = ["private", "family"]

[ui.theme]
enabled = true
density = "Standard"
roundness = "SlightlyRound"
frosted = true
frosted_strength = "Medium"
"#;

/// Opens Preferences on `section`, applies `messages` first, and returns the
/// window cropped to `top`. Use `top` = 0 for sections that fit on screen.
async fn render_section(
    sample_library: &Path,
    section: PreferencesSection,
    messages: Vec<PreferencesMessage>,
    top: u32,
) -> anyhow::Result<Vec<u8>> {
    let mut harness = AppHarness::with_config(SETTINGS_CONFIG).await;
    harness
        .send(Message::ActivatePage(PageSelector::Preferences))
        .await;
    for message in messages {
        harness
            .send(Message::Page(Box::new(PageMessage::Preferences(message))))
            .await;
    }
    harness
        .send(Message::Page(Box::new(PageMessage::Preferences(
            PreferencesMessage::SectionChanged(section),
        ))))
        .await;

    let mut renderer = HeadlessRenderer::with_theme(super::super::theme(sample_library)?);
    let tall = harness.render_rgba_sized(&mut renderer, WIDTH, TALL_HEIGHT);
    Ok(crop_rows(&tall, top))
}

/// Keeps `HEIGHT` rows of an RGBA image of width `WIDTH`, starting at row `top`.
fn crop_rows(rgba: &[u8], top: u32) -> Vec<u8> {
    let row_bytes = (WIDTH * 4) as usize;
    let start = top as usize * row_bytes;
    let end = start + HEIGHT as usize * row_bytes;
    let mut out = vec![0u8; HEIGHT as usize * row_bytes];
    let available = rgba.len().min(end).saturating_sub(start);
    out[..available].copy_from_slice(&rgba[start..start + available]);
    out
}

pub(in crate::screenshot_tool) async fn overview(sample_library: &Path) -> anyhow::Result<Vec<u8>> {
    let mut harness = AppHarness::with_config(SETTINGS_CONFIG).await;
    harness
        .send(Message::ActivatePage(PageSelector::Preferences))
        .await;
    let mut renderer = HeadlessRenderer::with_theme(super::super::theme(sample_library)?);
    Ok(harness.render_rgba(&mut renderer))
}

pub(in crate::screenshot_tool) async fn scanning(sample_library: &Path) -> anyhow::Result<Vec<u8>> {
    render_section(sample_library, PreferencesSection::Scanning, vec![], 140).await
}

pub(in crate::screenshot_tool) async fn appearance(
    sample_library: &Path,
) -> anyhow::Result<Vec<u8>> {
    render_section(sample_library, PreferencesSection::Appearance, vec![], 140).await
}

pub(in crate::screenshot_tool) async fn online_library(
    sample_library: &Path,
) -> anyhow::Result<Vec<u8>> {
    render_section(
        sample_library,
        PreferencesSection::OnlineLibrary,
        vec![],
        140,
    )
    .await
}

pub(in crate::screenshot_tool) async fn server(sample_library: &Path) -> anyhow::Result<Vec<u8>> {
    render_section(sample_library, PreferencesSection::Server, vec![], 120).await
}

pub(in crate::screenshot_tool) async fn server_advanced(
    sample_library: &Path,
) -> anyhow::Result<Vec<u8>> {
    render_section(
        sample_library,
        PreferencesSection::Server,
        vec![PreferencesMessage::ToggleServerAdvanced(true)],
        580,
    )
    .await
}

pub(in crate::screenshot_tool) async fn server_local_identity(
    sample_library: &Path,
) -> anyhow::Result<Vec<u8>> {
    render_section(sample_library, PreferencesSection::Server, vec![], 900).await
}

pub(in crate::screenshot_tool) async fn server_authorized_users(
    sample_library: &Path,
) -> anyhow::Result<Vec<u8>> {
    render_section(sample_library, PreferencesSection::Server, vec![], 640).await
}

pub(in crate::screenshot_tool) async fn privacy(sample_library: &Path) -> anyhow::Result<Vec<u8>> {
    render_section(sample_library, PreferencesSection::Privacy, vec![], 0).await
}
