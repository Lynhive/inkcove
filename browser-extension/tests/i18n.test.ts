import { describe, it, expect } from 'vitest'
import { readFileSync } from 'node:fs'
import path from 'node:path'

describe('extension locales', () => {
  it('keeps en and zh_CN message catalogs in parity with manifest placeholders', () => {
    const root = path.resolve(import.meta.dirname, '..')
    const en = JSON.parse(readFileSync(path.join(root, '_locales/en/messages.json'), 'utf8'))
    const zh = JSON.parse(readFileSync(path.join(root, '_locales/zh_CN/messages.json'), 'utf8'))
    const manifest = JSON.parse(readFileSync(path.join(root, 'manifest.json'), 'utf8'))

    expect(manifest.default_locale).toBe('en')
    expect(Object.keys(en).sort()).toEqual(Object.keys(zh).sort())
    for (const [key, entry] of Object.entries(en as Record<string, { message: string }>)) {
      expect(entry.message.trim().length, `empty en key: ${key}`).toBeGreaterThan(0)
      expect((zh[key] as { message: string }).message.trim().length, `empty zh key: ${key}`).toBeGreaterThan(0)
    }
    for (const msgKey of ['extName', 'extDescription', 'actionTitle']) {
      expect(en[msgKey]).toBeDefined()
      expect(zh[msgKey]).toBeDefined()
    }
  })
})
