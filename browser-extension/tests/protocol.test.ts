import { describe, it, expect, vi, afterEach } from 'vitest'
import { readFileSync } from 'node:fs'
import path from 'node:path'
import {
  VERSION,
  HOST,
  MAX_TOTAL,
  MAX_IMAGE,
  encode,
  decode,
  readingHtml,
  nativeRequest,
} from '../src/protocol'
const fixture = JSON.parse(
  readFileSync(path.resolve('../shared/web-clipper-protocol.json'), 'utf8')
)
afterEach(() => {
  vi.unstubAllGlobals()
})
describe('与桌面端共享的协议', () => {
  it('协议版本、连接标识与大小限制与共享配置一致', () => {
    expect(VERSION).toBe(fixture.version)
    expect(HOST).toBe(fixture.host)
    expect(MAX_TOTAL).toBe(fixture.limits.totalBytes)
    expect(MAX_IMAGE).toBe(fixture.limits.imageBytes)
  })
  it('二进制编解码往返保持字节一致', () => {
    const bytes = Uint8Array.from({ length: 196608 }, (_, i) => i % 256)
    expect(decode(encode(bytes))).toEqual(bytes)
  })
  it('阅读版 HTML 正确转义标题并限制脚本执行', () => {
    const html = readingHtml('<标题>', 'https://example.com/?a="b"', '<p>正文</p>', 0)
    expect(html).toContain('&lt;标题&gt;')
    expect(html).toContain("default-src 'none'")
    expect(html).toContain('<p>正文</p>')
  })
  it('nativeRequest 不允许 fields 覆盖 version、id 或 op', async () => {
    const messageListeners: Array<(reply: unknown) => void> = []
    const disconnectListeners: Array<() => void> = []
    const posted: Record<string, unknown>[] = []
    const port = {
      onMessage: { addListener: (fn: (reply: unknown) => void) => messageListeners.push(fn) },
      onDisconnect: { addListener: (fn: () => void) => disconnectListeners.push(fn) },
      postMessage: (msg: Record<string, unknown>) => {
        posted.push(msg)
        queueMicrotask(() => {
          for (const listener of messageListeners) {
            listener({ version: VERSION, id: msg.id, ok: true, result: { pong: true } })
          }
        })
      },
      disconnect: vi.fn(),
    }
    vi.stubGlobal('chrome', {
      runtime: {
        connectNative: vi.fn(() => port),
        lastError: undefined,
      },
    })
    const result = await nativeRequest('ping', {
      op: 'begin',
      version: 999,
      id: 'spoofed-id',
      workspace: 'ws-1',
    })
    expect(result).toEqual({ pong: true })
    expect(posted).toHaveLength(1)
    expect(posted[0].op).toBe('ping')
    expect(posted[0].version).toBe(VERSION)
    expect(posted[0].id).not.toBe('spoofed-id')
    expect(typeof posted[0].id).toBe('string')
    expect(posted[0].workspace).toBe('ws-1')
    // Disconnect fake port so module-level port cache is cleared for any later test.
    for (const listener of disconnectListeners) listener()
  })
})
