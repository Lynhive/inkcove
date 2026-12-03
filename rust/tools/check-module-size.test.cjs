const { test } = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { countLines, limitFor, overBudget } = require('./check-module-size.cjs');
const { rustSources, nativeRustSources } = require('./rust-sources.cjs');

test('line counts support empty files, CRLF and a missing final newline', () => {
  assert.equal(countLines(''), 0);
  assert.equal(countLines('one'), 1);
  assert.equal(countLines('one\n'), 1);
  assert.equal(countLines('one\r\ntwo\r\n'), 2);
  assert.equal(countLines('one\ntwo'), 2);
});

test('new modules fail only when exceeding the implementation budget', () => {
  const file = 'mochi-app/src/app/new_feature.rs';
  assert.equal(limitFor(file), 1500);
  assert.deepEqual(overBudget([{ file, lines: 1500 }]), []);
  assert.equal(overBudget([{ file, lines: 1501 }]).length, 1);
});

test('facades have a tighter budget than implementation modules', () => {
  assert.equal(limitFor('mochi-app/src/app.rs'), 800);
  assert.equal(limitFor('mochi-app/src/ui/document.rs'), 200);
  assert.equal(overBudget([{ file: 'mochi-app/src/ui/document.rs', lines: 201 }]).length, 1);
});

test('previously oversized modules now use the implementation budget', () => {
  const file = 'mochi-app/src/app/file_approvals.rs';
  assert.equal(limitFor(file), 1500);
  assert.deepEqual(overBudget([{ file, lines: 1500 }]), []);
  assert.equal(overBudget([{ file, lines: 1501 }]).length, 1);
});

test('native checks include every external Windows host module', () => {
  const crates = path.resolve(__dirname, '../crates');
  const host = path.resolve(__dirname, '../../windows/host');
  const expected = [...rustSources(host)].map(file => `windows/host/${file}`).sort();
  const sources = [...nativeRustSources(crates)];
  const actual = sources.filter(({ file }) => file.startsWith('windows/host/')).map(({ file }) => file).sort();
  assert.ok(expected.length > 0);
  assert.deepEqual(actual, expected);
  assert.equal(sources.length, new Set(sources.map(({ source }) => source)).size);
});
