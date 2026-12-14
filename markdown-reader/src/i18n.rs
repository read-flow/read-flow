use std::sync::LazyLock;

use i18n_embed::DefaultLocalizer;
use i18n_embed::LanguageLoader;
use i18n_embed::Localizer;
use i18n_embed::fluent::FluentLanguageLoader;
use i18n_embed::fluent::fluent_language_loader;
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "i18n/"]
struct Localizations;

pub static LOADER: LazyLock<FluentLanguageLoader> = LazyLock::new(|| {
    let loader: FluentLanguageLoader = fluent_language_loader!();
    loader
        .load_fallback_language(&Localizations)
        .expect("fallback language");
    loader
});

pub fn init() {
    let localizer: Box<dyn Localizer> = Box::new(DefaultLocalizer::new(&*LOADER, &Localizations));
    if let Err(error) =
        localizer.select(&i18n_embed::DesktopLanguageRequester::requested_languages())
    {
        tracing::warn!("could not select language: {error}");
    }
}

macro_rules! fl {
    ($id:literal) => {
        i18n_embed_fl::fl!($crate::i18n::LOADER, $id)
    };
}
pub(crate) use fl;
