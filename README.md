# nsh-file-dialogs

The system's save dialog and file manager for [Native Shell](https://nsh.dev) apps in TSX.

Native Shell shows these dialogs to Rust code only (`pick_save_path`, `reveal_path`). This module gives them to an app's TSX: a save asks the user where, in the platform's own dialog (AppKit's `NSSavePanel`, the shell's `IFileSaveDialog`, the desktop's file chooser), and writes the file there; a saved file can then be shown selected in Finder, File Explorer or the desktop's file manager.

## Installation

```sh
nsh add github:Fldicoahkiin/nsh-file-dialogs
```

## Usage

```tsx
import { FileDialogs } from "nsh-file-dialogs";

if (FileDialogs.available()) {
  const path = await FileDialogs.save("report.json", JSON.stringify(report), {
    directory: downloads,
    filters: [{ name: "JSON", extensions: ["json"] }],
  });
  if (path !== null) await FileDialogs.reveal(path);
}
```

| Member | Description |
| --- | --- |
| `FileDialogs.available()` | `true` on macOS, Windows and Linux desktops. It can be `true` and a dialog still fail to show (Linux without a file chooser portal). |
| `FileDialogs.save(name, contents, options?)` | Shows the save dialog with `name` suggested and writes `contents` (a string as UTF-8, or a `Uint8Array`, at most 64 MiB) to the file the user picks. Resolves with its path, or `null` when the user cancels. |
| `FileDialogs.reveal(path)` | Shows the file or folder at `path` (absolute) selected in the file manager. A path this run saved is shown; any other must be readable under the app's `fs.read` grant. |

`options`: `title`, `buttonLabel` (the system's Save when not given), `directory` (the folder the dialog starts in), `filters` (`{ name, extensions }[]`, the first chosen).

## Platforms

| Platform | `available()` | Instead |
| --- | --- | --- |
| macOS, Windows, Linux | `true` | |
| iOS, Android | `false` | the share sheet (`Share` in `nsh`) |
| Web | `false` | a download link |
| HarmonyOS | `false` | the share sheet |

## Writing

The dialog asks before a file is replaced. The file is written next to its place, flushed, then renamed over it, so a full disk or a crash leaves what was there. A replaced file keeps its owner and mode (on macOS and Linux), and the new contents are readable only by the user until it has them. A symbolic link, a file with other hard links, a file whose owner cannot be kept, and a place where only the picked file may be written (the macOS App Sandbox, a Flatpak document portal) are written in place. The write runs off the engine's thread.

## Errors

| `code` | When |
| --- | --- |
| `ERR_FEATURE_UNAVAILABLE_ON_PLATFORM` | The platform has no file dialogs. |
| `ERR_OUT_OF_RANGE` | `contents` is more than 64 MiB (a `RangeError`). |
| `ERR_NSH_FILE_DIALOG` | The dialog did not show. |
| `ENOSPC`, `EACCES`, … | The write failed; the error has the `path` and `syscall: "write"`. |
| `ERR_ACCESS_DENIED` | `reveal` of a path this run did not save and the app may not read. |

A cancelled save is not an error: it resolves with `null`.

## Capabilities

None for `save`: the file is written by native code where the user picked in the dialog, as a browser's save picker writes. `reveal` of a path this run did not save asks the app's `fs.read` grant.

## Testing an app that uses it

`nsh test` stands in for the module with `modules`:

```ts
const app = await open("./App.tsx", {
  modules: {
    "nsh-file-dialogs": {
      "FileDialogs.available": () => true,
      "FileDialogs.save": () => "/Users/me/Downloads/report.json",
      "FileDialogs.reveal": () => {},
    },
  },
});
```

## License

MIT or Apache-2.0, at your option.
