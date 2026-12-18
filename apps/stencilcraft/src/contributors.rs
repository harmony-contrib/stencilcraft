//! Contributor profiles from this application's bundled suite snapshot.
use eframe::egui;
use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Deserialize)]
struct Snapshot {
    contributors: Vec<Account>,
}

#[derive(Deserialize)]
struct Account {
    login: String,
}

static SNAPSHOT: LazyLock<Result<Snapshot, serde_json::Error>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../../contributors/contributors.json")));

pub(crate) type OpenUrlCallback<'a> = &'a dyn Fn(&str) -> Result<(), String>;

pub(crate) fn show(ui: &mut egui::Ui, unavailable: &str, open_url: Option<OpenUrlCallback<'_>>) {
    let Ok(snapshot) = &*SNAPSHOT else {
        ui.label(unavailable);
        return;
    };
    egui::ScrollArea::vertical()
        .max_height(ui.spacing().interact_size.y * 8.0)
        .show(ui, |ui| {
            for account in &snapshot.contributors {
                let label = format!("@{}", account.login);
                let url = format!("https://github.com/{}", account.login);
                if let Some(open) = open_url {
                    if ui.link(label).on_hover_text(&url).clicked()
                        && let Err(error) = open(&url)
                    {
                        log::warn!("could not open contributor link {url}: {error}");
                    }
                } else {
                    ui.hyperlink_to(label, url);
                }
            }
        });
}

pub(crate) fn about(
    parent: &mut egui::Ui,
    open: &mut bool,
    branding: Option<crate::branding::Branding>,
    open_url: Option<OpenUrlCallback<'_>>,
) {
    use craft_ui::contract::{Bind, Props as _, ShowContainer as _};
    use craft_ui::dialog::Dialog;
    use craft_ui::sections::{DialogRole, FooterButton};
    if !*open {
        return;
    }
    let title =
        crate::branding::label(branding, &crate::i18n::t("About StencilCraft")).into_owned();
    let app_name = branding.map_or_else(crate::branding::upstream_app_name, |brand| brand.name);
    let shown = Dialog::new(title)
        .id_salt("about-stencilcraft")
        .opened(Bind::bound(open))
        .buttons([FooterButton::new(
            crate::i18n::t("Close"),
            DialogRole::Cancel,
        )])
        .show(parent, |ui, _| {
            if let Some(brand) = branding {
                ui.horizontal(|ui| {
                    brand.show_icon(ui, 36.0);
                    ui.heading(app_name);
                });
                if !brand.attribution.is_empty() {
                    ui.label(brand.attribution);
                }
            } else {
                ui.heading(app_name);
            }
            ui.label(crate::build_flavor::VERSION);
            ui.label("MIT OR Apache-2.0");
            ui.heading(crate::i18n::t("Contributors"));
            show(
                ui,
                &crate::i18n::t("Contributor credits unavailable"),
                open_url,
            );
        });
    if shown.output.closed.is_some() || shown.output.picked.is_some() {
        *open = false;
    }
}
