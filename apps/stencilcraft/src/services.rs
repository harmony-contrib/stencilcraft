//! Host-injected services for embedded runtimes (such as OpenHarmony):
//! non-blocking file dialogs, clipboard hooks, URL/file opener, branding, and sandbox storage.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

use eframe::egui;

use crate::{Branding, StencilApp};

/// One file-type filter offered by a host file dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFilter {
    pub name: String,
    pub extensions: Vec<String>,
}

impl FileFilter {
    pub fn new(name: impl Into<String>, extensions: &[&str]) -> Self {
        Self {
            name: name.into(),
            extensions: extensions.iter().map(|ext| (*ext).to_owned()).collect(),
        }
    }
}

/// Non-blocking file or folder picker request sent to [`Services::file_dialog`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileDialogRequest {
    /// Choose a single existing file matching any of `filters`.
    OpenFile { filters: Vec<FileFilter> },
    /// Choose a destination path for saving a file with `suggested_name` and `filters`.
    SaveFile {
        suggested_name: String,
        filters: Vec<FileFilter>,
    },
    /// Choose an existing folder (used by tiled SVG export).
    PickFolder,
}

/// Answer delivered asynchronously by [`Services::file_dialog`]: a chosen path (`Some`),
/// user cancellation (`None`), or a host error (`Err`).
pub type FileDialogAnswer = Result<Option<PathBuf>, String>;

/// Host-supplied non-blocking file dialog launcher polled from `StencilApp::logic` / `ui`.
pub type FileDialogFn = Box<dyn Fn(FileDialogRequest) -> Receiver<FileDialogAnswer>>;

/// Host-supplied clipboard callbacks for platforms where desktop clipboard integration is disabled
/// or mediated by an OS plugin.
pub struct ClipboardHooks {
    pub get_text: Box<dyn Fn() -> Option<String>>,
    pub set_text: Box<dyn Fn(&str)>,
}

/// Host-supplied URL/file opener callback (contributor links, print preview output, etc.).
pub type OpenUrlFn = Box<dyn Fn(&str) -> Result<(), String>>;

/// Platform services injected by an embedding host.
#[derive(Default)]
pub struct Services {
    /// Optional host identity (name, PNG icon bytes, and attribution line).
    pub branding: Option<Branding>,
    /// Optional sandbox/application data directory for settings, recovery snapshots, and library.
    /// When `None`, StencilCraft uses its standard desktop profile directories.
    pub data_dir: Option<PathBuf>,
    /// Non-blocking file/folder picker hook replacing synchronous `rfd` calls.
    pub file_dialog: Option<FileDialogFn>,
    /// Optional host clipboard hooks.
    pub clipboard: Option<ClipboardHooks>,
    /// Optional host URL/file opener hook.
    pub open_url: Option<OpenUrlFn>,
    /// Optional exit hook invoked from `eframe::App::on_exit`.
    pub at_exit: Option<Box<dyn FnOnce()>>,
}

type PickCallback = Box<dyn FnOnce(&mut StencilApp, PathBuf)>;

pub(crate) struct PendingFileDialog {
    rx: Receiver<FileDialogAnswer>,
    on_picked: PickCallback,
}

impl StencilApp {
    /// Start a file or folder dialog. Uses [`Services::file_dialog`] asynchronously when provided;
    /// otherwise falls back to synchronous `rfd` on desktop hosts and reports an unavailable status
    /// on targets without a desktop picker (such as OpenHarmony without a host hook).
    pub(crate) fn start_file_dialog(
        &mut self,
        request: FileDialogRequest,
        on_picked: impl FnOnce(&mut StencilApp, PathBuf) + 'static,
    ) {
        if let Some(launcher) = &self.services.file_dialog {
            if self.pending_file_dialog.is_some() {
                self.status = "A file dialog is already open".to_string();
                return;
            }
            let rx = launcher(request);
            self.pending_file_dialog = Some(PendingFileDialog {
                rx,
                on_picked: Box::new(on_picked),
            });
            return;
        }
        #[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
        {
            if let Some(path) = run_desktop_rfd(&request) {
                on_picked(self, path);
            }
        }
        #[cfg(any(target_arch = "wasm32", target_env = "ohos"))]
        {
            let _ = (request, on_picked);
            self.status = "File dialog is not available".to_string();
        }
    }

    /// Poll any in-flight host file dialog without blocking the UI thread.
    pub fn poll_file_dialog(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.pending_file_dialog.take() else {
            return;
        };
        match pending.rx.try_recv() {
            Ok(Ok(Some(path))) => {
                (pending.on_picked)(self, path);
                ctx.request_repaint();
            }
            Ok(Ok(None)) => {}
            Ok(Err(error)) => {
                self.status = format!("file dialog failed: {error}");
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Empty) => {
                self.pending_file_dialog = Some(pending);
            }
            Err(mpsc::TryRecvError::Disconnected) => {}
        }
    }

    /// Publish text to the host clipboard hook when present.
    pub(crate) fn host_clipboard_set_text(&self, text: &str) {
        if let Some(clipboard) = &self.services.clipboard {
            (clipboard.set_text)(text);
        }
    }

    /// Read text from the host clipboard hook when present.
    pub(crate) fn host_clipboard_get_text(&self) -> Option<String> {
        self.services
            .clipboard
            .as_ref()
            .and_then(|clipboard| (clipboard.get_text)())
    }
}

#[cfg(all(not(target_arch = "wasm32"), not(target_env = "ohos")))]
fn run_desktop_rfd(request: &FileDialogRequest) -> Option<PathBuf> {
    match request {
        FileDialogRequest::OpenFile { filters } => {
            let mut dialog = rfd::FileDialog::new();
            for filter in filters {
                let exts: Vec<&str> = filter.extensions.iter().map(String::as_str).collect();
                dialog = dialog.add_filter(&filter.name, &exts);
            }
            dialog.pick_file()
        }
        FileDialogRequest::SaveFile {
            suggested_name,
            filters,
        } => {
            let mut dialog = rfd::FileDialog::new().set_file_name(suggested_name);
            for filter in filters {
                let exts: Vec<&str> = filter.extensions.iter().map(String::as_str).collect();
                dialog = dialog.add_filter(&filter.name, &exts);
            }
            dialog.save_file()
        }
        FileDialogRequest::PickFolder => rfd::FileDialog::new().pick_folder(),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::mpsc;

    use super::{ClipboardHooks, FileDialogAnswer, FileDialogRequest, FileFilter, Services};
    use crate::{StencilApp, TopMenuAction};

    #[test]
    fn async_file_dialog_polls_non_blocking_guards_duplicates_and_handles_cancel_and_error() {
        let requests: Rc<RefCell<Vec<FileDialogRequest>>> = Rc::default();
        let sender: Rc<RefCell<Option<mpsc::Sender<FileDialogAnswer>>>> = Rc::default();
        let req_log = Rc::clone(&requests);
        let sender_slot = Rc::clone(&sender);
        let services = Services {
            file_dialog: Some(Box::new(move |req| {
                req_log.borrow_mut().push(req);
                let (tx, rx) = mpsc::channel();
                *sender_slot.borrow_mut() = Some(tx);
                rx
            })),
            ..Services::default()
        };
        let mut app = StencilApp::with_services(None, services);
        let ctx = eframe::egui::Context::default();

        // Start a save dialog and ensure it does not block or fire early.
        let picked: Rc<RefCell<Option<PathBuf>>> = Rc::default();
        let picked_slot = Rc::clone(&picked);
        app.start_file_dialog(
            FileDialogRequest::SaveFile {
                suggested_name: "design.stencilcraft".to_string(),
                filters: vec![FileFilter::new("StencilCraft", &["stencilcraft"])],
            },
            move |_, path| {
                *picked_slot.borrow_mut() = Some(path);
            },
        );
        assert_eq!(requests.borrow().len(), 1);
        app.poll_file_dialog(&ctx);
        assert!(picked.borrow().is_none());

        // Second request while pending is rejected cleanly.
        app.handle_menu_action(TopMenuAction::OpenDoc);
        assert!(app.status.contains("already open"));
        assert_eq!(requests.borrow().len(), 1);

        // Answer delivers the path on the next poll.
        if let Some(tx) = sender.borrow_mut().take() {
            let _ = tx.send(Ok(Some(PathBuf::from("/tmp/example.stencilcraft"))));
        }
        app.poll_file_dialog(&ctx);
        assert_eq!(
            picked.borrow().as_deref(),
            Some(std::path::Path::new("/tmp/example.stencilcraft"))
        );

        // Cancellation leaves state untouched.
        app.handle_menu_action(TopMenuAction::ExportSvg);
        assert_eq!(requests.borrow().len(), 2);
        if let Some(tx) = sender.borrow_mut().take() {
            let _ = tx.send(Ok(None));
        }
        app.poll_file_dialog(&ctx);
        assert!(app.pending_file_dialog.is_none());

        // Host error surfaces in status.
        app.handle_menu_action(TopMenuAction::ExportDxf);
        if let Some(tx) = sender.borrow_mut().take() {
            let _ = tx.send(Err("permission denied".to_string()));
        }
        app.poll_file_dialog(&ctx);
        assert!(app.status.contains("permission denied"));
    }

    #[test]
    fn clipboard_hooks_capture_copy_and_cut() {
        let written: Rc<RefCell<Vec<String>>> = Rc::default();
        let sink = Rc::clone(&written);
        let services = Services {
            clipboard: Some(ClipboardHooks {
                get_text: Box::new(|| None),
                set_text: Box::new(move |text| sink.borrow_mut().push(text.to_owned())),
            }),
            ..Services::default()
        };
        let mut app = StencilApp::with_services(None, services);
        app.run_command(stencilcraft_engine::Command::ShapeAddRect {
            x: 10.0,
            y: 10.0,
            width: 20.0,
            height: 20.0,
        });
        let id = app.engine.doc.shapes().next().map(|s| s.id).unwrap();
        app.set_selection([id]);
        app.clipboard_copy();
        assert_eq!(written.borrow().len(), 1);
        assert!(written.borrow()[0].contains("<svg"));
    }
}
