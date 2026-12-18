//! StencilCraft's host of the framework runtime: the embed hooks its eframe `App` calls
//! (docs/craft-framework.md section 2.2 of craft-libs), and the reads of the keys the runtime
//! routes to the window instead of to egui.

use std::sync::{Arc, Mutex};

use eframe::egui;

#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
use craft_host::target::Backend;
use craft_host::target::Caps;
use craft_host::target::ShellInfo;
use craft_host::{AppInfo, Host};
use craft_i18n::Lang;
use craft_keymap::{Chord, Key, Mods};
#[cfg(target_env = "ohos")]
use craft_ui::fonts::{FontCandidates, SystemCandidates};
use craft_ui::fonts::{I18nScripts, UiFonts};
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::commands::{
    AppCatalog, Binding, CommandDef, CommandInput, CommandKind, Dispatch, FirePhase, Scope,
};
use craft_ui::runtime::env::Direction;
#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
use craft_ui::runtime::env::SystemReader;
use craft_ui::runtime::focus::{EditSet, KeyUse};
use craft_ui::runtime::frame::FrameInput;
use craft_ui::runtime::keys::{Intent, with_window_intents};
use craft_ui::shell::embed::{self, CloseDecision};
use craft_window::system::NoWindows;
#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
use craft_window::system::SystemWindows;
use craft_window::system::WindowSystem;

use crate::branding::Branding;

/// The settings folder name and display name the framework's dialogs and the window host use.
const APP: AppInfo = AppInfo {
    id: "stencilcraft",
    name: "StencilCraft",
    version: env!("CARGO_PKG_VERSION"),
};

struct CachedHost {
    lang: Lang,
    brand: Option<&'static str>,
    host: Arc<Host>,
}

/// Base host configured with shared `I18n`, specialized per active `Lang` and optional host
/// branding without bumping `Host::generation()` between frames when unchanged.
fn host_for(lang: Lang, branding: Option<Branding>) -> Arc<Host> {
    static CACHED: Mutex<Option<CachedHost>> = Mutex::new(None);
    let brand_name = branding.map(|b| b.name);
    let mut guard = CACHED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(cached) = guard.as_ref()
        && cached.lang == lang
        && cached.brand == brand_name
    {
        return Arc::clone(&cached.host);
    }
    let info = AppInfo {
        id: APP.id,
        name: brand_name.unwrap_or(APP.name),
        version: APP.version,
    };
    let mut builder = Host::builder(info).i18n(crate::i18n::shared());
    if let Some(icon_png) = branding
        .map(|b| b.icon_png)
        .or(crate::branding::UPSTREAM_ICON_PNG)
    {
        builder = builder.icon_png(icon_png);
    }
    let next = Arc::new(builder.build().with_lang(lang));
    *guard = Some(CachedHost {
        lang,
        brand: brand_name,
        host: Arc::clone(&next),
    });
    next
}

/// The rail's existing tool table is also the source of command metadata. Register the
/// labels/icons/chords with the command board without moving legacy key dispatch yet.
pub(crate) fn tool_catalog(lang: Lang) -> Option<AppCatalog> {
    static CACHED: Mutex<Option<(Lang, Option<AppCatalog>)>> = Mutex::new(None);
    let mut guard = CACHED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((cached_lang, catalog)) = guard.as_ref()
        && *cached_lang == lang
    {
        return catalog.clone();
    }
    let generation = crate::i18n::languages()
        .iter()
        .position(|entry| entry.lang == lang)
        .unwrap_or(0) as u64;
    let build = || -> Result<AppCatalog, String> {
        let mut defs = Vec::new();
        for (_, tools) in crate::TOOL_GROUPS {
            for (tool, label, shortcut) in *tools {
                let mut def =
                    CommandDef::new(tool.command_id(), crate::i18n::t(label), Scope::app())
                        .with_icon(tool.icon_name())
                        .with_kind(CommandKind::Tool {
                            group: Some("stencilcraft.editor".to_owned()),
                        })
                        .with_dispatch(Dispatch::App);
                if let Some(shortcut) = shortcut {
                    // Preserve the old advertised shortcut. Its raw key handler remains the owner.
                    let binding = Binding::parse(shortcut).map_err(|e| e.to_string())?;
                    def = def.with_default(binding);
                }
                defs.push(def);
            }
        }
        AppCatalog::new(defs, generation).map_err(|e| e.to_string())
    };
    let catalog = match build() {
        Ok(catalog) => Some(catalog),
        Err(error) => {
            eprintln!("could not register StencilCraft tool commands: {error}");
            None
        }
    };
    *guard = Some((lang, catalog.clone()));
    catalog
}

#[cfg(target_env = "ohos")]
struct HarmonyFonts;

#[cfg(target_env = "ohos")]
impl FontCandidates for HarmonyFonts {
    fn files(&self, script: &str, han: Option<craft_i18n::Han>) -> Vec<std::path::PathBuf> {
        let sc = "/system/fonts/HarmonyOS_Sans_SC.ttf";
        let tc = "/system/fonts/HarmonyOS_Sans_TC.ttf";
        let mut files = Vec::new();
        if matches!(script, "Hani" | "Hira" | "Kana" | "Bopo" | "Hang") {
            let traditional = matches!(
                han,
                Some(craft_i18n::Han::Traditional | craft_i18n::Han::HongKong)
            );
            let ordered = if traditional { [tc, sc] } else { [sc, tc] };
            files.extend(ordered.into_iter().map(std::path::PathBuf::from));
        }
        files.push(std::path::PathBuf::from("/system/fonts/HarmonyOS_Sans.ttf"));
        if !matches!(script, "Hani" | "Hira" | "Kana" | "Bopo" | "Hang") {
            files.push(std::path::PathBuf::from(sc));
        }
        for fallback in [
            "/system/fonts/NotoSansCJK-Regular.ttc",
            "/system/fonts/DroidSansFallback.ttf",
        ] {
            files.push(std::path::PathBuf::from(fallback));
        }
        files.retain(|path| path.is_file());
        files
    }

    fn covers(&self, data: &[u8], c: char) -> Option<u32> {
        SystemCandidates.covers(data, c)
    }
}

fn ui_fonts_for(lang: Lang) -> UiFonts<'static> {
    let fonts = UiFonts::new(&I18nScripts).ui_language(crate::i18n::code(lang));
    #[cfg(target_env = "ohos")]
    let fonts = fonts.on_demand(Arc::new(HarmonyFonts));
    fonts
}

/// Installs the runtime on the native app's context, with the platform's windows and the
/// window frame `frame` decided at start, then the interface fonts. Call once, from eframe's
/// creator.
#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
pub fn install(ctx: &egui::Context, frame: craft_window::policy::Decision) -> Result<(), String> {
    let repaint = ctx.clone();
    let system = SystemReader::start(move || repaint.request_repaint());
    let spec = spec(
        ShellInfo::default().backend(Backend::from_env()),
        Arc::new(SystemWindows),
    )
    .system(system)
    .frame(frame);
    install_spec(ctx, spec)
}

/// Installs the runtime with no desktop window system: for embedded hosts (OpenHarmony, web)
/// and test harnesses. Keeps `Frame::Native` and renders menus in-window (no fake desktop
/// captions or macOS screen menu bar).
pub fn install_headless(ctx: &egui::Context) -> Result<(), String> {
    let mut shell = ShellInfo::default();
    // No native screen menu bar: menus draw cleanly inside the app bar.
    shell.caps.remove(Caps::NATIVE_MENU_BAR);
    install_spec(ctx, spec(shell, Arc::new(NoWindows)))
}

fn spec(shell: ShellInfo, windows: Arc<dyn WindowSystem>) -> InstallSpec {
    InstallSpec::new(shell, windows).app_id(APP.id)
}

fn install_spec(ctx: &egui::Context, spec: InstallSpec) -> Result<(), String> {
    let codes: Vec<&'static str> = crate::i18n::languages().iter().map(|l| l.code).collect();
    let lang = crate::i18n::current();
    let fonts = ui_fonts_for(lang).languages(&codes);
    embed::install(ctx, spec, &fonts)
        .map(|_| ())
        .map_err(|error| format!("the runtime could not be installed: {error}"))
}

/// Re-installs the UI font stack when the active language changes so script shaping/fallbacks match.
pub fn install_fonts(ctx: &egui::Context, lang: Lang) {
    let codes: Vec<&'static str> = crate::i18n::languages().iter().map(|l| l.code).collect();
    let _ = ui_fonts_for(lang).languages(&codes).install(ctx);
}

/// Before each frame, from `raw_input_hook`: the app's theme as the runtime's root, and its host.
/// StencilCraft binds neither F6 nor Tab, so no framework binding is unbound.
pub fn before_input(
    ctx: &egui::Context,
    theme: stencilcraft_ui_egui::ColorTheme,
    branding: Option<Branding>,
) -> Option<crate::ActiveTool> {
    let lang = crate::i18n::current();
    let rtl = crate::i18n::is_rtl_lang(lang);
    let dir = if rtl { Direction::Rtl } else { Direction::Ltr };
    ctx.all_styles_mut(|style| {
        if style.right_to_left != rtl {
            style.right_to_left = rtl;
        }
    });
    let mut tool = None;
    embed::before_input(ctx, |output| {
        tool = output.fired.into_iter().rev().find_map(|fired| {
            if fired.phase == FirePhase::Press {
                crate::ActiveTool::from_command_id(&fired.command.id)
            } else {
                None
            }
        });
        let mut input = FrameInput::new(stencilcraft_ui_egui::root_env(theme).direction(dir))
            .host(host_for(lang, branding));
        if let Some(catalog) = tool_catalog(lang) {
            input = input.commands(CommandInput::new().catalog(catalog));
        }
        input
    });
    tool
}

/// Each pass, first in `ui`: hands the runtime the native window.
pub fn before_ui(ctx: &egui::Context, frame: &eframe::Frame) {
    #[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
    embed::before_ui(ctx, frame);
    #[cfg(any(target_arch = "wasm32", target_env = "ohos"))]
    let _ = (ctx, frame);
}

/// Each frame, last in `logic`: the root window's close path. StencilCraft autosaves and keeps
/// recovered designs, so a close request closes the window, as it did before the runtime.
pub fn close_path(ctx: &egui::Context) {
    embed::logic(ctx, || CloseDecision::Close);
}

/// ⌘/Ctrl+Alt with a key.
const fn cmd_alt(key: Key) -> Chord {
    Chord::new(
        Mods {
            cmd: true,
            ctrl: false,
            alt: true,
            shift: false,
        },
        key,
    )
}

/// The app's ⌘/Ctrl+Alt+digit shortcuts (Unlock All, Show All, Zoom to Selection, Release
/// Guides). Claimed, so Alt+numpad code entry on Windows and Linux leaves them to the app.
const CANVAS_CLAIMS: &[Chord] = &[
    cmd_alt(Key::Num0),
    cmd_alt(Key::Num2),
    cmd_alt(Key::Num3),
    cmd_alt(Key::Num5),
];

/// Declares the app's own canvas widget `id` the window's document canvas for this pass. The
/// edit chords, egui's clipboard events and the claimed chords stay in egui's input for it,
/// where the app's own shortcut table reads them.
pub fn host_canvas(ctx: &egui::Context, id: egui::Id) {
    craft_ui::runtime::focus::host_canvas(
        ctx,
        id,
        KeyUse::CANVAS
            .with_edits(EditSet::ALL)
            .with_claims(CANVAS_CLAIMS),
    );
}

/// Takes this pass's window Escape (`Intent::Cancel`); whether there was one.
pub fn take_window_cancel(ctx: &egui::Context) -> bool {
    with_window_intents(ctx, false, |intents| intents.take(Intent::Cancel))
}

/// Gives `ui` the app's own egui style, for panel bodies and the canvas group view inside the
/// dock, which would otherwise lay the app's code out in the dock's spacing.
pub fn app_style(ui: &mut egui::Ui) {
    ui.set_style(ui.ctx().global_style());
}
