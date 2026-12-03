const fs = require('node:fs');
const path = require('node:path');
const { nativeRustSources } = require('./rust-sources.cjs');

// Match specific implementation patterns. File moves, checksum parsing, UTF-8
// cursor movement and clocks measured in other units are legitimate operations.
const platform = 'mochi-platform/src/';
const foundation = 'mochi-core/src/foundation/';
const rules = [
  {
    pattern: /\bCo(?:InitializeEx|Uninitialize)\s*\(/g,
    owner: platform + 'com.rs',
    use: 'the thread-local COM apartment guard',
  },
  {
    pattern: /\b(?:creation_flags\s*\(\s*(?:0x0?800_?0000|CREATE_NO_WINDOW)\b|const\s+CREATE_NO_WINDOW\b)/gi,
    owner: platform + 'process.rs',
    use: 'the shared hidden-command helper',
  },
  {
    pattern: /\.encode_wide\(\)\s*\.chain\((?:Some\(0\)|(?:std::)?iter::once\(0\))\)/g,
    owner: platform + 'utf16.rs',
    use: 'the shared NUL-terminated wide-string conversion',
  },
  {
    pattern: /\.file_attributes\(\)\s*&\s*(?:0x0*400|FILE_ATTRIBUTE_REPARSE_POINT)\b/gi,
    owner: foundation + 'paths.rs',
    use: 'the shared reparse-point check',
  },
  {
    pattern: /\.replace\(\s*'\\\\'\s*,\s*"\/"\s*\)/g,
    within: /^(?:mochi-(?:app|core|plugin-host)\/src\/|windows\/host\/)/,
    owner: foundation + 'paths.rs',
    use: 'the shared forward-slash path conversion',
  },
  {
    pattern: /\bMoveFileExW\s*\(/g,
    owner: platform + 'fs_atomic.rs',
    use: 'the shared atomic file replacement',
  },
  {
    pattern: /\bfs::write\(\s*&?(\w+)\s*,[^;]*?\)\?\s*;\s*(?:std::)?fs::rename\(\s*&?\1\s*,/g,
    use: 'the shared atomic write operation',
  },
  {
    pattern: /\bu32::from_str_radix\(\s*(?:hex|[\w.]*color\.trim_start_matches\('#'\))/g,
    within: /^mochi-app\/src\/ui\//,
    use: 'the shared color parser for this input format',
  },
  {
    pattern: /\bSystemTime::now\(\)\s*\.duration_since\((?:std::time::)?UNIX_EPOCH\)\s*\.unwrap_or_default\(\)\s*\.as_millis\(\)/g,
    owner: platform + 'time.rs',
    use: 'the shared Unix-millisecond clock',
  },
  {
    pattern: /\bfn\s+truncate_chars\s*\([^)]*\)[^{]*\{\s*(?:return\s+)?\w+\.chars\(\)\s*\.take\(/g,
    owner: foundation + 'text_util.rs',
    use: 'the shared Unicode scalar truncation helper',
  },
];

function violations(file, source) {
  const messages = [];
  for (const rule of rules) {
    if (file === rule.owner || (rule.within && !rule.within.test(file))) continue;
    for (const match of source.matchAll(rule.pattern)) {
      const lineStart = source.lastIndexOf('\n', match.index - 1) + 1;
      if (source.slice(lineStart, match.index).trimStart().startsWith('//')) continue;
      const line = source.slice(0, lineStart).split('\n').length;
      messages.push(file + ':' + line + ': use ' + rule.use + '.');
    }
  }
  return messages;
}

if (require.main === module) {
  const crates = path.resolve(__dirname, '../crates');
  for (const { file, source } of nativeRustSources(crates)) {
    for (const message of violations(file, fs.readFileSync(source, 'utf8'))) {
      console.error(message);
      process.exitCode = 1;
    }
  }
  if (!process.exitCode) console.log('Native shared-primitive check passed.');
}

module.exports = { violations };
