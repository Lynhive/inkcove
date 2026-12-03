const { test } = require('node:test');
const assert = require('node:assert/strict');
const { violations } = require('./check-shared-primitives.cjs');

const screen = 'mochi-app/src/ui/example.rs';

test('reports the location of duplicate implementations across line breaks', () => {
  const lines = [
    'fn save() {',
    '    fs::write(&temp, bytes)?;',
    '    fs::rename(temp, target)?;',
    '    value.encode_wide()',
    '        .chain(Some(0)).collect()',
    '}',
  ];
  const messages = violations(screen, lines.join('\r\n'));
  assert.equal(messages.length, 2);
  assert.ok(messages.some(m => m.startsWith(screen + ':2:')));
  assert.ok(messages.some(m => m.startsWith(screen + ':4:')));
});

test('allows shared implementations, other units, ordinary moves and checksums', () => {
  assert.deepEqual(violations('mochi-platform/src/com.rs', 'CoUninitialize()'), []);
  assert.deepEqual(violations(screen, [
    '/// CoInitializeEx() owns a thread-affine reference.',
    'fs::write(log, bytes)?;',
    'fs::rename(old, new)?;',
    'let crc = u32::from_str_radix(checksum, 16)?;',
    'let secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();',
  ].join('\n')), []);
});

test('checks path separators in consumers of the shared path helpers', () => {
  const conversion = String.raw`path.to_string_lossy().replace('\\', "/")`;
  assert.equal(violations(screen, conversion).length, 1);
  assert.equal(violations('windows/host/workspace_layout.rs', conversion).length, 1);
  assert.deepEqual(violations('mochi-core/src/foundation/paths.rs', conversion), []);
  assert.deepEqual(violations('mochi-blocks/src/sync/snapshot.rs', conversion), []);
});
