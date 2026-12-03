<div align='center'>

<img src='public/logo.svg' alt='' width='64' height='64'>

# Inkcove · 墨池

Inkcove is a local Markdown notebook for Windows. Keep notes and attachments in a folder, write and look things up side by side, organize records in tables, and ask an AI assistant about a passage.

[Downloads](docs/DOWNLOADS.md#en) · [Microsoft Store](https://apps.microsoft.com/detail/9NRB36S144CG) · [Quick start](#quick-start) · [Build from source](#build-from-source) · [简体中文](README.md)

</div>

![The notes workspace with a file list, editor, and outline](docs/screenshots/study-editor.webp)

[Editor and split view](#write-and-read) · [Tables and boards](#organize-structured-information) · [Mind maps](#map-ideas) · [AI assistant](#ask-ai-beside-a-document) · [Templates](#start-from-a-template) · [Agenda](#plan-with-agenda) · [Workflows](#automate-repeatable-steps)

## Quick start

1. Download the [Windows standalone installer](https://download.inkcove.org/inkcove.exe) or install Inkcove from the [Microsoft Store](https://apps.microsoft.com/detail/9NRB36S144CG). Choose a local folder for your workspace on first launch. Web clipping requires the standalone app and the [browser extension](docs/DOWNLOADS.md#extension-en).
2. Press <kbd>Ctrl+N</kbd> to create a note. New notes use <code>.md</code> by default; use the import command to add existing files.
3. Press <kbd>Ctrl+P</kbd> to open a file, or <kbd>Ctrl+Shift+F</kbd> to search the workspace. For quick capture, press <kbd>Ctrl+Shift+Space</kbd> and sort saved items from the inbox.

![Home dashboard showing recent notes, today's agenda, and activity heatmap](docs/screenshots/study-home.webp)

## Write and read

Browse folders in the library on the left and jump to a heading from the outline on the right. To keep a reference open as you write, press <kbd>Ctrl+Shift+P</kbd> and choose **Split Editor to the Right**. Each pane has its own tabs and scroll position.

![Two documents open in split view](docs/screenshots/study-split.webp)

The editor renders inline and display equations. Switch to block source or full source to edit the markup. Choose <code>.mc</code> when you need collapsible blocks or code cards.

![Formatted equations and an outline in the editor](docs/screenshots/study-math.webp)

Code blocks include syntax highlighting, line numbers, and a copy button. Switch between light and dark themes in the appearance settings.

![Code blocks in the dark editor theme](docs/screenshots/study-code.webp)

## Organize structured information

Create a database from the command palette and add text, date, or select fields to your records. Save frequently used filters and sorts as views so you can return to them later.

![Database view alongside the AI assistant analysis](docs/screenshots/study-vocabulary.webp)

Group records by a field to display them as columns on a board. Switch back to the grid to compare and edit the same records row by row.

![Records arranged in a board view](docs/screenshots/study-board.webp)

<details>
<summary>See the same records in the grid</summary>

![The board’s records displayed in a grid](docs/screenshots/study-problem-set.webp)

</details>

## Map ideas

Add topics and child nodes to a mind map. Fold branches, pan, or zoom to focus on one part of the map. Open a freeform canvas when you want to position notes, text, and links yourself.

![A mind map with expanded and folded branches](docs/screenshots/study-mindmap.webp)

## Ask AI beside a document

Inkcove AI is built in. Choose a model provider in Settings → AI, then press <kbd>Ctrl+J</kbd> to ask about the current document or selection. Open the Inkcove AI page to continue the conversation in a full window.

![A document beside the AI assistant panel](docs/screenshots/study-assistant.webp)

![Full Inkcove AI page with interactive visual demonstration](docs/screenshots/study-ai-page.webp)

## Start from a template

Choose a template in Template Center to create a document. Save your own templates for structures you use often.

![Template Center showing available templates](docs/screenshots/study-templates.webp)

## Plan with Agenda

Press <kbd>Ctrl+Alt+S</kbd> to open the built-in Agenda. Add tasks, events, or recurring items, then switch between to-do, weekly plan, and monthly calendar views to track progress.

![The Agenda view showing to-dos and their status](docs/screenshots/study-agenda.webp)

![Monthly calendar view in Agenda](docs/screenshots/study-agenda-month.webp)

![Weekly plan view with scheduled tasks and time totals](docs/screenshots/study-agenda-week.webp)

## Desktop Cards

Install the Desktop Cards pack to pin your schedule, notes, AI assistant, Pomodoro timer, or folder shortcuts directly onto the Windows desktop, with live preview and customizable size, opacity, and styling.

![Desktop Cards settings with live desktop preview](docs/screenshots/study-desktop-cards.webp)

## Automate repeatable steps

Install the Automations pack and open Workflow Center. Connect nodes to define steps and branches, then configure each node's inputs and run settings.

![A workflow canvas with connected nodes](docs/screenshots/study-workflow.webp)

## More features

| Feature | How to use it |
| --- | --- |
| Links and discovery | Use backlinks to find notes that reference the current one, or explore connections in the knowledge graph. |
| Web clipper | Use the standalone app with the Chrome / Edge extension to save pages to your workspace. The Microsoft Store version does not support web clipping yet. [Downloads](docs/DOWNLOADS.md#en) · [Install and connect](browser-extension/README.en.md) |
| Official plugins | Install Automations, Pomodoro, and Desktop Cards from the extension settings. [Downloads and installation](docs/DOWNLOADS.md#standalone-en) |
| Appearance and plugins | Adjust fonts, themes, and shortcuts. [Official marketplace](https://github.com/Lynhive/inkcove-community) · [Extension packaging](community/README.md) |
| Sync | Run end-to-end encrypted workspace sync on your own server. [Sync server](sync-server/README.md) |

## Updates and feedback

The standalone download link always serves the current stable installer. The app checks a static version manifest on `inkcove.org` and asks before downloading a newer version. The Store edition updates through the Microsoft Store. [Downloads and updates](docs/DOWNLOADS.md#en) · [Source and issues on GitHub](https://github.com/Lynhive/inkcove)

## Build from source

The Windows client uses Rust, Win32, Direct2D, and DirectWrite. On Windows 10 or 11 x64, install Visual Studio C++ Build Tools, the Windows SDK, and the pinned Rust toolchain. From the repository root, run:

~~~powershell
cd rust
cargo run --locked -p mochi-app
~~~

More information: [Rust developer guide](rust/README.md) · [Toolchain configuration](rust/rust-toolchain.toml) · [Repository layout](REPOSITORY.md)

[MIT license](LICENSE) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Privacy](PRIVACY_POLICY.md) · [Terms of service](TERMS_OF_SERVICE.md)
