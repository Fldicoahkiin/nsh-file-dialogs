//! The system's save dialog and file manager for Native Shell apps' TSX:
//! `import { FileDialogs } from "nsh-file-dialogs"`.
//!
//! Native Shell shows these to Rust only (`pick_save_path`, `reveal_path`);
//! this module gives them to an app's TSX. The file the user picks in the save
//! dialog is written here, by native code: the dialog is the user's choice of
//! where, so no `fs.write` grant is asked for. Desktops only; elsewhere
//! `available()` is false and the calls reject.

use std::path::PathBuf;

use nsh_core::element::{JsHost, JsIn, JsOwned, PropError, TsTypes};
use nsh_core::file_dialog::{FileFilter, SaveDialog};
use nsh_core::prelude::*;

/// What a save writes: text (as UTF-8) or bytes.
#[derive(Debug, Clone, PartialEq)]
pub enum Contents {
    Text(String),
    Bytes(Vec<u8>),
}

impl JsValue for Contents {
    fn ts_type(_types: &mut TsTypes) -> String {
        "string | Uint8Array".into()
    }

    fn from_js(value: JsIn<'_>) -> Result<Self, PropError> {
        if let Some(text) = value.as_string() {
            return Ok(Self::Text(text));
        }
        value
            .as_bytes()
            .map(Self::Bytes)
            .ok_or_else(|| value.expected("a string or a Uint8Array"))
    }

    fn to_js<'a>(&self, host: &'a dyn JsHost) -> Result<JsOwned<'a>, PropError> {
        match self {
            Self::Text(text) => text.to_js(host),
            Self::Bytes(bytes) => bytes.to_js(host),
        }
    }
}

impl Contents {
    fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Text(text) => text.as_bytes(),
            Self::Bytes(bytes) => bytes,
        }
    }
}

/// A group of file types the dialog offers: `{ name: "JSON", extensions: ["json"] }`.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
#[prop(exact)]
pub struct Filter {
    /// What the dialog shows for it.
    name: String,
    /// Its extensions, without the dot.
    extensions: Vec<String>,
}

/// How the save dialog shows.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
#[prop(exact)]
pub struct SaveOptions {
    /// The dialog's title; the system's when not given.
    title: Option<String>,
    /// The label of the button that saves; the system's (Save) when not given.
    button_label: Option<String>,
    /// The folder the dialog starts in; the system's choice when not given.
    directory: Option<String>,
    /// The file types offered, the first chosen; any when not given.
    filters: Option<Vec<Filter>>,
}

fn not_here(what: &str) -> JsError {
    JsError::Error(format!("{what}: this platform has no file dialogs"))
}

/// The system's save dialog and file manager.
#[module]
pub struct FileDialogs;

#[module]
impl FileDialogs {
    /// Whether this platform shows them: desktops (macOS, Windows, Linux).
    pub fn available() -> bool {
        cfg!(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux"
        ))
    }

    /// Shows the save dialog with `name` suggested, and writes `contents` to
    /// the file the user picks. The path written; `null` when the user
    /// cancelled. Rejects when the dialog could not show or the file could
    /// not be written.
    pub fn save(
        name: String,
        contents: Contents,
        options: Option<SaveOptions>,
    ) -> Result<Later<Option<String>>, JsError> {
        if !Self::available() {
            return Err(not_here("FileDialogs.save"));
        }
        let options = options.unwrap_or_default();
        let mut dialog = SaveDialog::new().file_name(name);
        if let Some(title) = options.title {
            dialog = dialog.title(title);
        }
        if let Some(label) = options.button_label {
            dialog = dialog.button_label(label);
        }
        if let Some(directory) = options.directory {
            dialog = dialog.directory(PathBuf::from(directory));
        }
        for filter in options.filters.unwrap_or_default() {
            dialog = dialog.filter(FileFilter::new(filter.name, filter.extensions));
        }
        Ok(Later::new(async move {
            let picked = pick_save_path(dialog)
                .await
                .map_err(|error| JsError::Error(format!("FileDialogs.save: {error}")))?;
            let Some(path) = picked else {
                return Ok(None);
            };
            std::fs::write(&path, contents.as_bytes()).map_err(|error| {
                JsError::Error(format!(
                    "FileDialogs.save: {} could not be written: {error}",
                    path.display()
                ))
            })?;
            Ok::<_, JsError>(Some(path.to_string_lossy().into_owned()))
        }))
    }

    /// Shows the file or folder at `path` (absolute) selected in the file
    /// manager: Finder, File Explorer, the desktop's own.
    pub fn reveal(path: String) -> Result<Later<()>, JsError> {
        if !Self::available() {
            return Err(not_here("FileDialogs.reveal"));
        }
        Ok(Later::new(async move {
            reveal_path(PathBuf::from(&path))
                .await
                .map_err(|error| JsError::Error(format!("FileDialogs.reveal: {path}: {error}")))
        }))
    }
}

/// Registers the `nsh-file-dialogs` module for Native Shell apps.
#[native_module("nsh-file-dialogs")]
fn native(registry: &mut Registry) {
    registry.module::<FileDialogs>();
}
