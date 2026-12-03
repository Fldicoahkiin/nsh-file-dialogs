# nsh-file-dialogs

The system's save dialog and file manager for [Native Shell](https://nsh.dev) apps in TSX.

Native Shell shows these dialogs to Rust code only (`pick_save_path`, `reveal_path`). This module gives them to an app's TSX: a save asks the user where, in the platform's own dialog (AppKit's `NSSavePanel`, the shell's `IFileSaveDialog`, GTK's file dialog), and writes the file there; a saved file can then be shown selected in Finder, File Explorer or the desktop's file manager.

## Installation

```sh
nsh add github:Fldicoahkiin/nsh-file-dialogs
```

## Usage

```tsx
import { FileDialogs } from "nsh-file-dialogs";

if (await FileDialogs.available()) {
  const path = await FileDialogs.save("report.json", JSON.stringify(report), {
    directory: downloads,
    filters: [{ name: "JSON", extensions: ["json"] }],
  });
  if (path !== null) await FileDialogs.reveal(path);
}
```

| Member | Description |
| --- | --- |
| `FileDialogs.available()` | `true` on macOS, Windows and Linux. Elsewhere the other calls reject. |
| `FileDialogs.save(name, contents, options?)` | Shows the save dialog with `name` suggested and writes `contents` (a string as UTF-8, or a `Uint8Array`) to the file the user picks. Resolves with its path, or `null` when the user cancels. Rejects when the dialog cannot show or the file cannot be written. |
| `FileDialogs.reveal(path)` | Shows the file or folder at `path` (absolute) selected in the file manager. |

`options`: `title`, `buttonLabel` (the system's Save when not given), `directory` (the folder the dialog starts in), `filters` (`{ name, extensions }[]`, the first chosen).

## Capabilities

None. The file is written by native code at the path the user picked in the dialog, so the app needs no `fs.write` grant for it; the dialog is the user's choice of where.

## License

MIT or Apache-2.0, at your option.
