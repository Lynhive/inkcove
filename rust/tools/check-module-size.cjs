#!/usr/bin/env node
// 检查工作区全部 Rust 源码模块行数上限，统计时跳过构建产物。
const fs = require('node:fs');
const path = require('node:path');
const { nativeRustSources } = require('./rust-sources.cjs');

const MODULE_LIMIT = 1500;
const FACADES = {
  'mochi-app/src/app.rs': 800,
  'mochi-app/src/shell.rs': 500,
  'mochi-app/src/view.rs': 200,
  'mochi-app/src/ui/document.rs': 200,
  'mochi-app/src/ui/assistant.rs': 200,
  'mochi-app/src/ui/base_view.rs': 200,
  'mochi-app/src/ui/home.rs': 200,
  'mochi-app/src/ui/ai_markdown.rs': 200,
  'mochi-app/src/ui/rich.rs': 200,
  'mochi-app/src/ui/workflows.rs': 400,
  'mochi-blocks/src/sync.rs': 200,
};

function countLines(source) {
  if (!source) return 0;
  return source.split('\n').length - Number(source.endsWith('\n'));
}

function limitFor(file) {
  return FACADES[file] ?? MODULE_LIMIT;
}

function overBudget(files) {
  return files.filter(({ file, lines }) => lines > limitFor(file));
}

function collectFiles(crates) {
  for (const file of Object.keys(FACADES)) {
    if (!fs.statSync(path.join(crates, file)).isFile()) throw new Error(`Missing facade: ${file}`);
  }
  return [...nativeRustSources(crates)].sort((a, b) => a.file.localeCompare(b.file)).map(({ file, source }) => ({
    file,
    lines: countLines(fs.readFileSync(source, 'utf8')),
  }));
}

function main() {
  const files = collectFiles(path.resolve(__dirname, '../crates'));
  const violations = overBudget(files);
  for (const { file, lines } of violations) {
    console.error(`${file}: ${lines} lines > ${limitFor(file)}; extract a responsibility or test module.`);
  }
  if (violations.length) process.exitCode = 1;
  else console.log(`Native module-size check passed (${files.length} files, implementation limit ${MODULE_LIMIT}).`);
}

if (require.main === module) main();
module.exports = { countLines, limitFor, overBudget };
