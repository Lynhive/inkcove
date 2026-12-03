#!/usr/bin/env node
// Verify that workspace manifests stay synchronized on the same release version.
const fs = require('node:fs');
const path = require('node:path');

const repoRoot = path.resolve(__dirname, '../..');
const cargoToml = fs.readFileSync(path.join(repoRoot, 'rust/Cargo.toml'), 'utf-8');
const cargoMatch = cargoToml.match(/\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m);
if (!cargoMatch) {
  console.error('Could not find [workspace.package] version in rust/Cargo.toml');
  process.exit(1);
}
const expected = cargoMatch[1];

const checks = [
  {
    file: 'package.json',
    read: (text) => JSON.parse(text).version,
    expected,
  },
  {
    file: 'browser-extension/manifest.json',
    read: (text) => JSON.parse(text).version,
    expected,
  },
  {
    file: 'browser-extension/package.json',
    read: (text) => JSON.parse(text).version,
    expected,
  },
  {
    file: 'rust/installer/msix/AppxManifest.xml',
    read: (text) => {
      const m = text.match(/<Identity\b[^>]*\bVersion="([^"]+)"/);
      return m ? m[1] : null;
    },
    expected: `${expected}.0`,
  },
];

let failed = false;
for (const check of checks) {
  const full = path.join(repoRoot, check.file);
  const actual = check.read(fs.readFileSync(full, 'utf-8'));
  if (actual !== check.expected) {
    console.error(`Version mismatch in ${check.file}: expected ${check.expected}, found ${actual}`);
    failed = true;
  }
}

if (failed) {
  process.exit(1);
}
console.log(`OK: all release manifests match version ${expected}`);
