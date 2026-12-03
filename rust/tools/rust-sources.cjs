const fs = require('node:fs');
const path = require('node:path');

// Return workspace-relative paths with stable separators on Windows and Unix.
function* rustSources(root, relative = '') {
  for (const entry of fs.readdirSync(path.join(root, relative), { withFileTypes: true })) {
    const file = relative ? `${relative}/${entry.name}` : entry.name;
    if (entry.isDirectory() && entry.name !== 'target') {
      yield* rustSources(root, file);
    } else if (entry.isFile() && file.endsWith('.rs')) {
      yield file;
    }
  }
}

// Keep external host modules in the same checks as Cargo workspace sources.
function* nativeRustSources(crates) {
  for (const file of rustSources(crates)) {
    yield { file, source: path.join(crates, file) };
  }
  const host = path.resolve(crates, '../../windows/host');
  for (const file of rustSources(host)) {
    yield { file: `windows/host/${file}`, source: path.join(host, file) };
  }
}

module.exports = { rustSources, nativeRustSources };
