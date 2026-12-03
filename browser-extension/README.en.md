# Inkcove Browser Extension

[English](README.en.md) · [简体中文](README.md)

A Chrome / Edge browser extension (Manifest V3) for saving web articles, selections, and screenshots directly to the local **Inkcove standalone app**. The Microsoft Store version does not support web clipping yet.

## Download & Install

Use the [downloads page](../docs/DOWNLOADS.md#en) for the standalone app and extension. If your standalone installer bundles the extension, open **Settings → Browser Extension → Open Extension Folder**.

1. Extract the downloaded `inkcove.zip` to a permanent folder and locate the folder containing `manifest.json`.
2. Open `chrome://extensions` or `edge://extensions` and enable **Developer mode**.
3. Click **Load unpacked** and select that folder. For a source build, select `browser-extension/dist/`.

## Build & Package

```powershell
cd browser-extension
npm ci
npm test
npm run package
```

- **Development**: Enable Developer Mode in Chrome / Edge and load the unpacked `dist/` directory.
- **Distribution**: `npm run package` outputs `inkcove-web-clipper-chrome-<version>.zip` and `inkcove-web-clipper-edge-<version>.zip` under `artifacts/` for unpacked installation or submission to an extension store.

## First-Time Setup

1. Launch the Inkcove standalone app and open a workspace.
2. Open the extension's **Settings** page and click **Connect Inkcove**.
3. Allow the browser to open `inkcove-clipper://connect`, then approve the request in Inkcove.
4. Repeat for any other browser profiles you use — existing connections stay intact.

> You don't need to copy or enter an extension ID manually. You can revoke access anytime from the extension settings or inside Inkcove's preferences. If you move a portable Inkcove installation, simply launch it once from the new location to refresh the connection.

## Saving & Formats

- **Quick Save**: Sends clips straight to your Inbox for later review and filing.
- **Default Library / Custom Folder**: Saves each clip as a self-contained folder (`Title--ID/document.md|html|pdf` + `assets/`) so moving or archiving it never breaks image links.
- **Limits**: Up to 100 MiB per clip and 20 MiB per image.
- **Formats**:
  - **Markdown & Reader HTML**: Extracts clean article content. Offline image saving requests host permissions on demand and falls back to original links if a download fails.
  - **PDF**: Captures the page's print layout (selectable text for selections, image PDF for screenshots). Exporting PDF requests the optional `debugger` permission solely for printing and detaches immediately afterward.

## Privacy & Local Storage

- **Local-only transfer**: Content is read only when you trigger a clip and sent directly to the local Inkcove app via browser Native Messaging and a local Windows named pipe. No localhost HTTP server, no cloud relay, and no telemetry.
- **Local queue**: Closing the popup won't cancel an active save. Pending or failed jobs are cached in browser IndexedDB for retry and cleared once saved. Deleting an entry from the recent list does not remove files already saved in Inkcove.
- **Permissions**: `activeTab` / `scripting` (content extraction and screenshot cropping), `storage` (preferences and job history), `nativeMessaging` (desktop communication), `alarms` (resuming interrupted saves), plus optional host and `debugger` permissions for offline images and PDF export.

See [`shared/web-clipper-protocol.json`](../shared/web-clipper-protocol.json) for the shared protocol schema.

## License & Third-Party Notices

Licensed under the MIT License. Runtime dependencies (with full license texts bundled under `licenses/` during packaging):

- [Mozilla Readability](https://github.com/mozilla/readability) (Apache-2.0)
- [DOMPurify](https://github.com/cure53/DOMPurify) (Apache-2.0 / MPL-2.0)
- [Turndown](https://github.com/mixmark-io/turndown) (MIT)
- [turndown-plugin-gfm](https://github.com/mixmark-io/turndown-plugin-gfm) (MIT)
- [pdf-lib](https://github.com/Hopding/pdf-lib) (MIT)
