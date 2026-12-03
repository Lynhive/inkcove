# Inkcove internationalization

All UI dictionaries and translation infrastructure live in this crate. The native
application and core services use **rust-i18n 4.2.0**, pinned with its codegen
dependencies to retain compatibility with the workspace's Rust 1.89 MSRV.

`locales/<domain>.zh-CN.json` and `locales/<domain>.en.json` contain flat semantic
keys. Domains group related screens without scattering translation files through
business modules. Both catalogs are embedded into the executable at build time;
no network access or external resource files are needed when running the app.

```rust
let caption = mochi_i18n::text("common.action.save");
let detail = mochi_i18n::message("common.plugin.imported", &[("name", name)]);
```

Use stable, descriptive keys. Never derive keys from the Chinese/English wording,
row positions, hashes, or user data. Changing wording only changes the JSON value.
Use named `%{variable}` placeholders for complete sentences so translations can
reorder them. Store keys in static label tables and translate when displaying
them; do not store a translated string as a business identifier.

Settings → General → Interface language offers 简体中文 and English. The
`general.language` setting uses the existing AppSettings persistence API (storage
key `app.general.language`). Existing installations default to Simplified Chinese.
Unknown saved values fall back to Chinese. The language changes immediately and
is restored before constructing UI state on the next launch.

Use `app_settings::label` and `app_settings::description` to
display descriptor text. Enum values remain unchanged for file/tool compatibility.
Text fields with translated placeholders use `TextField::localized(key)` so an
existing draft can survive language changes. User file names, note content, chat
history, protocol IDs, and previously persisted content are never translated.
Natural-language input aliases and AI prompt/tool payloads keep their existing
semantics; interface labels and notices resolve through the catalogs.
Icon names and categories use keys derived from immutable resource IDs in the
`icons` domain. The asset metadata remains available as bilingual search aliases;
filters and actions use the resource/style IDs, never their translated labels.

Validation:

```powershell
cargo test -p mochi-i18n --locked
cargo test -p mochi-core app_settings --locked
python crates/mochi-i18n/tools/check_catalogs.py
cargo run -p mochi-app -- --snapshot i18n-settings path/to/english.png
```

The build checks key parity, valid semantic keys, nonempty translations and named
placeholder parity. `check_catalogs.py` additionally detects duplicate JSON entries,
missing literal translation references, message argument mismatches, and `text`/`tr`
calls that use templates with placeholders. Snapshot variants include
`i18n-settings-dark-narrow`, `i18n-customization`, `i18n-shortcuts`, and `i18n-home`.
They exercise the real settings menu action, switching both ways, draft
preservation, disk persistence, and initialization after reopening. The isolated
settings and result report are retained beside the image for inspection.
