//! Optional identity supplied by an embedding host (such as HarmonyOS).

use std::borrow::Cow;

use eframe::egui;

/// Host-owned display name, PNG icon, and attribution.
///
/// Leaving [`crate::Services::branding`] as `None` retains StencilCraft's upstream identity.
/// Contributor credits remain available in the About dialog either way.
#[derive(Clone, Copy, Debug)]
pub struct Branding {
    pub name: &'static str,
    pub icon_png: &'static [u8],
    pub attribution: &'static str,
}

#[cfg(all(feature = "upstream-branding", not(target_env = "ohos")))]
pub(crate) const UPSTREAM_ICON_PNG: Option<&[u8]> = Some(if cfg!(stencilcraft_nightly_v1) {
    include_bytes!("../../../assets/app-icon/stencilcraft-nightly.png")
} else {
    include_bytes!("../../../assets/app-icon/hicolor/256x256/apps/ai.storyteller.stencilcraft.png")
});

#[cfg(any(not(feature = "upstream-branding"), target_env = "ohos"))]
pub(crate) const UPSTREAM_ICON_PNG: Option<&[u8]> = None;

/// Replace upstream `StencilCraft` branding in translated text with the host's display name.
pub(crate) fn label<'a>(branding: Option<Branding>, text: &'a str) -> Cow<'a, str> {
    match branding {
        Some(brand) if text.contains("StencilCraft") => {
            Cow::Owned(text.replace("StencilCraft", brand.name))
        }
        _ => Cow::Borrowed(text),
    }
}

/// Default upstream application display name for this build flavor.
pub(crate) fn upstream_app_name() -> &'static str {
    if crate::launch_profile::current().is_nightly() {
        "StencilCraft Nightly"
    } else {
        "StencilCraft"
    }
}

impl Branding {
    pub(crate) fn texture(self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        let key = egui::Id::unique((
            "stencilcraft-host-brand",
            self.icon_png.as_ptr(),
            self.icon_png.len(),
        ));
        if let Some(cached) = ctx.data(|data| data.get_temp::<Option<egui::TextureHandle>>(key)) {
            return cached;
        }
        let texture = craft_raster_codecs::common::decode_rgba(
            self.icon_png,
            craft_raster_codecs::common::DecodeLimits::default(),
        )
        .ok()
        .map(|rgba| {
            let (w, h) = rgba.dimensions();
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [w as usize, h as usize],
                &rgba.into_raw(),
            );
            ctx.load_texture(
                "stencilcraft-host-brand",
                image,
                egui::TextureOptions::LINEAR,
            )
        });
        ctx.data_mut(|data| data.insert_temp(key, texture.clone()));
        texture
    }

    pub(crate) fn show_icon(self, ui: &mut egui::Ui, side: f32) {
        if let Some(texture) = self.texture(ui.ctx()) {
            ui.add(
                egui::Image::new(&texture)
                    .fit_to_exact_size(egui::Vec2::splat(side))
                    .alt_text(self.name),
            );
        }
    }
}

impl crate::StencilApp {
    /// Active display name: the embedding host's brand name, or StencilCraft's own.
    pub fn display_name(&self) -> &'static str {
        self.services
            .branding
            .map_or_else(upstream_app_name, |brand| brand.name)
    }

    /// Document-qualified title for window chrome and host window titles.
    pub fn window_title(&self) -> String {
        let doc_name = self
            .open_path
            .as_deref()
            .and_then(|p| std::path::Path::new(p).file_name()?.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| {
                format!("{}.{}", self.doc_title, stencilcraft_doc::FORMAT_EXTENSION)
            });
        format!("{} — {doc_name}", self.display_name())
    }

    /// Substitute the host display name in upstream UI strings when branded.
    pub(crate) fn brand_text<'a>(&self, text: &'a str) -> Cow<'a, str> {
        label(self.services.branding, text)
    }
}

#[cfg(test)]
mod tests {
    use super::{Branding, label};
    use crate::{Services, StencilApp};

    const TEST_BRAND: Branding = Branding {
        name: "Cutrune",
        icon_png: b"not a png",
        attribution: "Cutrune · Based on StencilCraft. MIT OR Apache-2.0.",
    };

    #[test]
    fn host_branding_updates_display_name_title_and_labels() {
        let mut app = StencilApp::new(None);
        assert_eq!(app.display_name(), "StencilCraft");
        assert_eq!(label(None, "About StencilCraft"), "About StencilCraft");

        app.services = Services {
            branding: Some(TEST_BRAND),
            ..Services::default()
        };
        assert_eq!(app.display_name(), "Cutrune");
        assert!(app.window_title().starts_with("Cutrune — "));
        assert_eq!(app.brand_text("About StencilCraft"), "About Cutrune");
        assert_eq!(label(Some(TEST_BRAND), "Close"), "Close");

        let ctx = eframe::egui::Context::default();
        assert!(TEST_BRAND.texture(&ctx).is_none());
    }
}
