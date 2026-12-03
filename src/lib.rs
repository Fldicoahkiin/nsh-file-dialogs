//! The system's save dialog and file manager for Native Shell apps' TSX:
//! `import { FileDialogs } from "nsh-file-dialogs"`.
//!
//! Native Shell shows these to Rust only (`pick_save_path`, `reveal_path`);
//! this module gives them to an app's TSX. The file the user picks in the save
//! dialog is written here, by native code: the dialog is the user's choice of
//! where, so no `fs.write` grant is asked for, as a browser's save picker asks
//! none. Desktops only; elsewhere `available()` is false and the calls reject
//! with `ERR_FEATURE_UNAVAILABLE_ON_PLATFORM`.

use std::cell::RefCell;
use std::collections::HashSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use nsh_core::element::{JsHost, JsIn, JsKind, JsOwned, PropError, TsTypes, codes, io_code};
use nsh_core::file_dialog::{FileFilter, SaveDialog};
use nsh_core::prelude::*;

/// The most one save writes: what a page holds in memory while the dialog is open.
pub const MAX_SAVE: usize = 64 * 1024 * 1024;

/// The dialog could not show (no window, no file chooser portal).
pub const DIALOG_FAILED: &str = "ERR_NSH_FILE_DIALOG";
/// The contents are past `MAX_SAVE`.
pub const TOO_LONG: &str = "ERR_OUT_OF_RANGE";

/// What a save writes: text (as UTF-8) or bytes.
#[derive(Debug, Clone, PartialEq)]
pub enum Contents {
    Text(String),
    Bytes(Vec<u8>),
    /// Bytes past `MAX_SAVE`, left uncopied: their length.
    TooLong(usize),
}

impl JsValue for Contents {
    fn ts_type(_types: &mut TsTypes) -> String {
        "string | Uint8Array".into()
    }

    fn from_js(value: JsIn<'_>) -> Result<Self, PropError> {
        if let Some(text) = value.as_string() {
            return Ok(Self::Text(text));
        }
        // Measured before the copy: a buffer far past the limit is refused without one.
        if value.kind() == JsKind::Object
            && let Some(len) = value.field("byteLength")?.get().as_number()
            && len > MAX_SAVE as f64
        {
            return Ok(Self::TooLong(len as usize));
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
            Self::TooLong(len) => (*len as f64).to_js(host),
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

thread_local! {
    /// What this run saved: `reveal` shows these without asking `fs.read`.
    static SAVED: RefCell<HashSet<PathBuf>> = RefCell::new(HashSet::new());
}

fn unavailable(what: &str) -> JsError {
    JsError::Error(format!("{what}: this platform has no file dialogs"))
        .with_code(codes::UNAVAILABLE)
}

fn too_long(len: usize) -> JsError {
    JsError::Range(format!(
        "FileDialogs.save: {len} bytes is more than one save writes ({MAX_SAVE})"
    ))
    .with_code(TOO_LONG)
}

/// Whether other names share the file: replacing it would cut them loose.
#[cfg(unix)]
fn is_shared(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.nlink() > 1
}

#[cfg(not(unix))]
fn is_shared(_meta: &std::fs::Metadata) -> bool {
    false
}

/// Gives the new file the owner and mode of the one it replaces. False when
/// the owner cannot be kept: only writing in place keeps it then.
#[cfg(unix)]
fn take_place_of(file: &std::fs::File, meta: &std::fs::Metadata) -> io::Result<bool> {
    use std::os::unix::fs::{MetadataExt, fchown};
    if let Err(error) = fchown(file, Some(meta.uid()), Some(meta.gid())) {
        return match error.kind() {
            io::ErrorKind::PermissionDenied => Ok(false),
            _ => Err(error),
        };
    }
    // After the owner: a change of owner clears the set-id bits.
    file.set_permissions(meta.permissions())?;
    Ok(true)
}

#[cfg(not(unix))]
fn take_place_of(_file: &std::fs::File, _meta: &std::fs::Metadata) -> io::Result<bool> {
    Ok(true)
}

/// Writes `bytes` to `path` so that a failure leaves what was there: a file
/// beside it, flushed, then renamed over it, with the owner and mode of the
/// file it replaces. A link, a file other names share, a file whose owner
/// cannot be kept, and a place where only the picked file may be written (the
/// macOS sandbox, a Flatpak portal) are written in place.
pub fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let existing = match std::fs::symlink_metadata(path) {
        Ok(meta) => Some(meta),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    if existing
        .as_ref()
        .is_some_and(|meta| meta.file_type().is_symlink() || is_shared(meta))
    {
        return std::fs::write(path, bytes);
    }
    let folder = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let part = folder.join(format!(".{name}.{}-{stamp}.partial", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    // Replacing a file: no one else reads the new one before it has that file's mode.
    #[cfg(unix)]
    if existing.is_some() {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = match options.open(&part) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            return std::fs::write(path, bytes);
        }
        Err(error) => return Err(error),
    };
    // The file is closed at the end of this block, before the rename: Windows renames no open file.
    let written = {
        let mut file = file;
        let placed = match &existing {
            Some(meta) => take_place_of(&file, meta),
            None => Ok(true),
        };
        placed.and_then(|placed| {
            if placed {
                file.write_all(bytes)?;
                file.sync_all()?;
            }
            Ok(placed)
        })
    };
    let renamed = written.and_then(|placed| {
        if placed {
            std::fs::rename(&part, path)?;
        }
        Ok(placed)
    });
    match renamed {
        Ok(true) => Ok(()),
        Ok(false) => {
            let _ = std::fs::remove_file(&part);
            std::fs::write(path, bytes)
        }
        Err(error) => {
            let _ = std::fs::remove_file(&part);
            Err(error)
        }
    }
}

/// Writes off the engine's thread: a big file would hold the page still.
#[cfg(not(target_arch = "wasm32"))]
async fn write_off_thread(path: PathBuf, bytes: Vec<u8>) -> Result<io::Result<()>, JsError> {
    blocking(move || write_file(&path, &bytes))
        .await
        .map_err(|error| JsError::Error(format!("FileDialogs.save: {error}")))
}

/// The web has no threads to write from, and no save dialog either: `save` stops before this.
#[cfg(target_arch = "wasm32")]
async fn write_off_thread(path: PathBuf, bytes: Vec<u8>) -> Result<io::Result<()>, JsError> {
    Ok(write_file(&path, &bytes))
}

/// A failed write as the fs module reports one: its code, path and syscall.
fn write_failed(path: &Path, error: &io::Error) -> JsError {
    let failed = JsError::Error(format!(
        "FileDialogs.save: {} could not be written: {error}",
        path.display()
    ))
    .with("path", path.display().to_string())
    .with("syscall", "write");
    match io_code(error) {
        Some(code) => failed.with_code(code),
        None => failed,
    }
}

/// The system's save dialog and file manager.
#[module]
pub struct FileDialogs;

#[module]
impl FileDialogs {
    /// Whether this platform shows them: macOS, Windows and Linux desktops. It
    /// can be true and a dialog still fail to show (Linux without a file
    /// chooser portal): `save` then rejects with `ERR_NSH_FILE_DIALOG`.
    pub fn available() -> bool {
        cfg!(any(
            target_os = "macos",
            target_os = "windows",
            all(target_os = "linux", not(target_env = "ohos"))
        ))
    }

    /// Shows the save dialog with `name` suggested, and writes `contents` (at
    /// most 64 MiB) to the file the user picks. The path written; `null` when
    /// the user cancelled. Rejects with `ERR_FEATURE_UNAVAILABLE_ON_PLATFORM`,
    /// `ERR_OUT_OF_RANGE`, `ERR_NSH_FILE_DIALOG`, or the write's own code
    /// (`ENOSPC`, `EACCES`, …) with its `path`.
    pub fn save(
        name: String,
        contents: Contents,
        options: Option<SaveOptions>,
    ) -> Result<Later<Option<String>>, JsError> {
        if !Self::available() {
            return Err(unavailable("FileDialogs.save"));
        }
        let bytes = match contents {
            Contents::Text(text) => text.into_bytes(),
            Contents::Bytes(bytes) => bytes,
            Contents::TooLong(len) => return Err(too_long(len)),
        };
        if bytes.len() > MAX_SAVE {
            return Err(too_long(bytes.len()));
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
            let picked = pick_save_path(dialog).await.map_err(|error| {
                JsError::Error(format!(
                    "FileDialogs.save: the save dialog did not show: {error}"
                ))
                .with_code(DIALOG_FAILED)
            })?;
            let Some(path) = picked else {
                return Ok(None);
            };
            write_off_thread(path.clone(), bytes)
                .await?
                .map_err(|error| write_failed(&path, &error))?;
            SAVED.with(|saved| saved.borrow_mut().insert(path.clone()));
            Ok::<_, JsError>(Some(path.to_string_lossy().into_owned()))
        }))
    }

    /// Shows the file or folder at `path` (absolute) selected in the file
    /// manager: Finder, File Explorer, the desktop's own. A path this run saved
    /// is shown; any other must be one the app may read (`fs.read`), else it
    /// rejects with `ERR_ACCESS_DENIED`.
    pub fn reveal(path: String, sys: System) -> Result<Later<()>, JsError> {
        if !Self::available() {
            return Err(unavailable("FileDialogs.reveal"));
        }
        let wanted = PathBuf::from(&path);
        let saved = SAVED.with(|saved| saved.borrow().contains(&wanted));
        if !saved {
            let data_dir = sys.data_dir.clone().unwrap_or_default();
            sys.access
                .authorize_file_with_paths(&wanted, &data_dir, &sys.paths, false)
                .map_err(|_| {
                    JsError::access_denied(
                        format!("FileDialogs.reveal: {path} may not be read"),
                        "fs.read",
                        path.clone(),
                    )
                })?;
        }
        Ok(Later::new(async move {
            reveal_path(wanted)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "nsh-file-dialogs-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn writes_a_new_file_and_leaves_nothing_beside_it() {
        let dir = folder();
        let path = dir.join("report.json");
        write_file(&path, b"{}").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"{}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }

    #[test]
    fn replaces_a_file_the_user_chose_to_overwrite() {
        let dir = folder();
        let path = dir.join("report.json");
        std::fs::write(&path, b"old").unwrap();
        write_file(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }

    #[test]
    fn leaves_what_was_there_when_the_write_fails() {
        let dir = folder();
        // A folder where the file would go: the rename over it fails.
        let path = dir.join("taken");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("inside"), b"kept").unwrap();
        assert!(write_file(&path, b"new").is_err());
        assert_eq!(std::fs::read(path.join("inside")).unwrap(), b"kept");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_file_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder();
        let path = dir.join("secret.json");
        std::fs::write(&path, b"old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        write_file(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_with_other_names_is_written_through_them() {
        let dir = folder();
        let path = dir.join("report.json");
        let other = dir.join("other-name.json");
        std::fs::write(&path, b"old").unwrap();
        std::fs::hard_link(&path, &other).unwrap();
        write_file(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&other).unwrap(), b"new");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_written_through_and_stays_a_link() {
        let dir = folder();
        let target = dir.join("target.json");
        let link = dir.join("link.json");
        std::fs::write(&target, b"old").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        write_file(&link, b"new").unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
    }

    #[test]
    fn a_write_failure_carries_its_code_and_path() {
        let error = write_failed(
            Path::new("/nowhere/report.json"),
            &io::Error::from(io::ErrorKind::PermissionDenied),
        );
        let text = format!("{error:?}");
        assert!(text.contains("EACCES"), "{text}");
        assert!(text.contains("/nowhere/report.json"), "{text}");
    }
}
