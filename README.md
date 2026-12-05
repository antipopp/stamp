# Stamp

Press ⌘⇧2 to freeze the screen, drag a rectangle, scribble on it, and copy it,
save it, or hand it straight to a coding agent. A Lightshot-style screenshot
tool for macOS, built with [Rune](https://github.com/anomalyco/rune).

![Stamp's editor: a frozen screen with a selection, arrows, shapes, a highlighter and text on it, the tool column on the right and Ask OpenCode, Copy and Save under it](docs/images/editor.png)

Every capture opens in place: draw with a pen, line, arrow, rectangle, ellipse,
highlighter or text, pixelate what shouldn't be seen, then press ⏎ to copy the
image, ⌘S to save it, or run one of your macros on it. The image comes out at
the display's full resolution, exactly as drawn.

![The exported image: the selected area with every annotation, at Retina resolution](docs/images/export.png)

Macros are buttons you define: a shell command that gets the screenshot's path
and, if you want, a prompt you type first. **Ask OpenCode** is on by default and
opens a Terminal with `opencode run -f <screenshot> "<your question>"`;
**Ask Codex** and **Ask Claude** come ready to switch on in Settings.

![The Ask OpenCode prompt under the action bar](docs/images/ask.png)

Nothing you draw is final: with the Select tool click any annotation to move
it, restyle it, delete it, or edit its text.

![A selected text annotation with its Edit and Delete buttons](docs/images/select.png)

<img src="docs/images/settings.png" width="500" alt="Stamp's settings: the capture shortcut and the list of macros">

## Install

Stamp is built from source (Apple silicon, tested on macOS 27).

1. Install Rust with [rustup](https://rustup.rs). The repo pins its toolchain.
2. Build and install the app:

   ```sh
   git clone https://github.com/antipopp/stamp
   cd stamp
   scripts/bundle.sh --install    # builds /Applications/Stamp.app
   ```

3. Open Stamp from Applications. It lives in the menu bar. The first capture
   asks for **Screen Recording** permission. Grant it in System Settings ›
   Privacy & Security, then reopen Stamp.

## Use

| Key | Action |
| --- | --- |
| ⌘⇧2 | Capture (change it in Settings) |
| 1–9 | Pick a tool: select, pen, line, arrow, rectangle, ellipse, highlighter, text, pixelate |
| ⇧ while drawing | Straight 45° lines, squares and circles |
| ⏎ or ⌘C | Copy to the clipboard and close |
| ⌘S | Save to the screenshot folder (Desktop by default) and close |
| ⌘Z / ⌘⇧Z | Undo / redo |
| ⌫ | Delete the selected annotation |
| Esc | Deselect, then close |

Double-click a text annotation (or click it with the text tool) to edit it. The
**A** sizes in the tool column set the text size.

## Settings

Open **Settings…** from the menu bar icon to record a new shortcut and edit
macros. Each macro has a name, a command, a **Show in editor** switch and a
choice between running in a new Terminal window and running in the background.
Three come preset:

| Macro | Command | On by default |
| --- | --- | --- |
| Ask OpenCode | `cd ~ && opencode run --title 'Stamp screenshot' -f {file} {prompt}; opencode -c` | yes |
| Ask Codex | `cd ~ && codex {prompt} -i {file}` | no |
| Ask Claude | `cd ~ && claude {prompt}' (screenshot: '{file}')'` | no |

In the command:

- `{file}` is the path of the exported PNG;
- `{prompt}` asks you for a prompt before running.

Both are shell-quoted for you. Background macros log to
`~/Library/Logs/Stamp/macros.log`. Settings are saved to
`~/Library/Application Support/Stamp/config.json`.

## Build

```sh
cargo run                                   # menu-bar app, debug build
cargo run -- --preview                      # the editor over a sample screenshot
cargo run -- --scene editing --snap out.png # render the editor headlessly
cargo run -- --settings --snap out.png      # render the settings window headlessly
cargo test
scripts/bundle.sh                           # target/Stamp.app
```
