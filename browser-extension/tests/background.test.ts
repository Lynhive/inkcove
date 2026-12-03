import { beforeEach, afterEach, describe, expect, it, vi } from 'vitest'
import type { Extracted, Job, SaveRequest } from '../src/types'

const jobStore = new Map<string, Job>()

vi.mock('../src/db', () => ({
  getJob: vi.fn(async (id: string) => jobStore.get(id)),
  putJob: vi.fn(async (job: Job) => {
    jobStore.set(job.id, job)
  }),
  jobs: vi.fn(async () => [...jobStore.values()]),
  deleteJob: vi.fn(async (id: string) => {
    jobStore.delete(id)
  }),
  store: vi.fn(),
}))

const nativeRequestMock = vi.fn()
vi.mock('../src/protocol', async () => {
  const actual = await vi.importActual<typeof import('../src/protocol')>('../src/protocol')
  return {
    ...actual,
    nativeRequest: (...args: unknown[]) => nativeRequestMock(...args),
  }
})

type MessageListener = (
  message: Record<string, unknown>,
  sender: chrome.runtime.MessageSender,
  sendResponse: (response: unknown) => void
) => boolean | void

describe('background service worker', () => {
  let onMessageListener: MessageListener | undefined
  let sessionRules: chrome.declarativeNetRequest.Rule[]
  let updateSessionRulesMock: ReturnType<typeof vi.fn>
  let getSessionRulesMock: ReturnType<typeof vi.fn>

  beforeEach(async () => {
    vi.resetModules()
    jobStore.clear()
    nativeRequestMock.mockReset()
    onMessageListener = undefined
    sessionRules = []

    getSessionRulesMock = vi.fn(async () => [...sessionRules])
    updateSessionRulesMock = vi.fn(
      async (opts: {
        removeRuleIds?: number[]
        addRules?: chrome.declarativeNetRequest.Rule[]
      }) => {
        if (opts.removeRuleIds) {
          const removeSet = new Set(opts.removeRuleIds)
          sessionRules = sessionRules.filter(r => !removeSet.has(r.id))
        }
        if (opts.addRules) {
          for (const rule of opts.addRules) {
            if (sessionRules.some(r => r.id === rule.id)) {
              throw new Error(`Duplicate rule ID ${rule.id}`)
            }
            sessionRules.push(rule)
          }
        }
      }
    )

    vi.stubGlobal('chrome', {
      runtime: {
        id: 'ext-id',
        getURL: (p: string) => `chrome-extension://ext-id/${p}`,
        onMessage: {
          addListener: (fn: MessageListener) => {
            onMessageListener = fn
          },
        },
        onStartup: { addListener: vi.fn() },
        onInstalled: { addListener: vi.fn() },
      },
      alarms: {
        onAlarm: { addListener: vi.fn() },
        create: vi.fn(),
      },
      action: {
        setBadgeText: vi.fn(async () => {}),
        setBadgeBackgroundColor: vi.fn(async () => {}),
      },
      declarativeNetRequest: {
        getSessionRules: getSessionRulesMock,
        updateSessionRules: updateSessionRulesMock,
      },
    })
  })

  afterEach(() => {
    vi.unstubAllGlobals()
  })

  async function sendRpc(message: Record<string, unknown>) {
    await import('../src/background')
    expect(onMessageListener).toBeDefined()
    return new Promise<{ ok: boolean; result?: unknown; error?: string }>(resolve => {
      onMessageListener!(
        message,
        { id: 'ext-id', url: 'chrome-extension://ext-id/options.html' } as chrome.runtime.MessageSender,
        response => resolve(response as { ok: boolean; result?: unknown; error?: string })
      )
    })
  }

  function setupArticleCapture(urls: string[]) {
    const article: Extracted = {
      title: 'Saved article',
      url: 'https://article.example.com/post/1',
      author: null,
      excerpt: 'Article text',
      printHtml: '<p>Article text</p>',
      html: urls.map((_, i) => `<img src="mochi-asset-${i}-end">`).join(''),
      markdown: urls.map((_, i) => `![Image ${i}](mochi-asset-${i}-end)`).join('\n'),
      images: urls.map((url, i) => ({ token: `mochi-asset-${i}-end`, url })),
    }
    const contains = vi.fn(async (_permissions: chrome.permissions.Permissions) => true)
    const pageImage = vi.fn(async (_url: string) => ({
      b64: btoa('image bytes'),
      contentType: 'image/png',
    }) as { b64: string; contentType: string } | null)
    const executeScript = vi.fn(async (options: { files?: string[]; args?: unknown[] }) => {
      if (options.files) return []
      if (options.args?.length === 1) return [{ result: article }]
      return [{ result: await pageImage(options.args![0] as string) }]
    })
    Object.assign(chrome, {
      tabs: { get: vi.fn(async () => ({ id: 1, url: article.url, title: article.title })) },
      permissions: { contains },
      scripting: { executeScript },
    })
    const fetchImage = vi.fn(async () => new Response('image bytes', {
      headers: { 'content-type': 'image/png' },
    }))
    // All image requests are stubbed: these regressions never contact remote hosts.
    vi.stubGlobal('fetch', fetchImage)
    nativeRequestMock.mockImplementation(async (op: string) => {
      if (op === 'context') return { workspace: 'ws' }
      if (op === 'result') return { status: 'missing' }
      if (op === 'commit') return { status: 'saved', document: 'Saved article' }
      return {}
    })
    return { contains, pageImage, fetchImage }
  }

  async function startArticleSave(overrides: Partial<SaveRequest> = {}) {
    const response = await sendRpc({
      type: 'save',
      request: {
        tabId: 1,
        workspace: 'ws',
        mode: 'article',
        format: 'markdown',
        destination: 'inbox',
        folder: '',
        downloadImages: true,
        crop: false,
        ...overrides,
      } satisfies SaveRequest,
    })
    expect(response.ok).toBe(true)
    return (response.result as { id: string }).id
  }

  async function savedJob(id: string) {
    await vi.waitFor(() => expect(jobStore.get(id)?.status).toBe('saved'))
    return jobStore.get(id)!
  }

  function uploadedFile(name: string) {
    const chunks = nativeRequestMock.mock.calls
      .filter(([op, fields]) => op === 'chunk' && fields.name === name)
      .map(([, fields]) => Buffer.from(fields.data, 'base64'))
    return Buffer.concat(chunks).toString('utf8')
  }

  it.each(['markdown', 'html'] as const)(
    '%s 未授权图片在权限检查完成前后都不发起下载，并保留原链接',
    async format => {
      const imageUrl = 'https://denied.example.com/photo.png'
      const { contains, pageImage, fetchImage } = setupArticleCapture([imageUrl])
      let resolvePermission!: (allowed: boolean) => void
      contains.mockImplementation(() => new Promise(resolve => { resolvePermission = resolve }))
      const id = await startArticleSave({ format })
      await vi.waitFor(() => expect(contains).toHaveBeenCalledWith({
        origins: ['https://denied.example.com/*'],
      }))
      expect(pageImage).not.toHaveBeenCalled()
      expect(fetchImage).not.toHaveBeenCalled()

      resolvePermission(false)
      const job = await savedJob(id)
      expect(pageImage).not.toHaveBeenCalled()
      expect(fetchImage).not.toHaveBeenCalled()
      expect(updateSessionRulesMock).not.toHaveBeenCalled()
      expect(job.warnings).toHaveLength(1)
      expect(uploadedFile(format === 'markdown' ? 'document.md' : 'document.html'))
        .toContain(imageUrl)
    }
  )

  it('授权后仍优先使用页面上下文下载图片', async () => {
    const imageUrl = 'https://allowed.example.com/photo.png'
    const { contains, pageImage, fetchImage } = setupArticleCapture([imageUrl])
    let resolvePermission!: (allowed: boolean) => void
    contains.mockImplementation(() => new Promise(resolve => { resolvePermission = resolve }))
    const id = await startArticleSave()
    await vi.waitFor(() => expect(contains).toHaveBeenCalledOnce())
    expect(pageImage).not.toHaveBeenCalled()
    expect(fetchImage).not.toHaveBeenCalled()

    resolvePermission(true)
    const job = await savedJob(id)
    expect(pageImage).toHaveBeenCalledWith(imageUrl)
    expect(fetchImage).not.toHaveBeenCalled()
    expect(job.warnings).toEqual([])
    expect(uploadedFile('document.md')).toContain('assets/image-0.png')
    expect(uploadedFile('assets/image-0.png')).toBe('image bytes')
  })

  it('已授权图片的页面读取失败后仍通过后台临时来源规则下载', async () => {
    const imageUrl = 'https://allowed.example.com/photo.png'
    const { contains, pageImage, fetchImage } = setupArticleCapture([imageUrl])
    pageImage.mockResolvedValue(null)
    const id = await startArticleSave()
    const job = await savedJob(id)

    expect(contains).toHaveBeenCalledWith({ origins: ['https://allowed.example.com/*'] })
    expect(pageImage).toHaveBeenCalledWith(imageUrl)
    expect(fetchImage).toHaveBeenCalledWith(imageUrl, expect.objectContaining({ credentials: 'include' }))
    expect(updateSessionRulesMock).toHaveBeenCalledWith(expect.objectContaining({
      addRules: [expect.objectContaining({
        condition: expect.objectContaining({ requestDomains: ['allowed.example.com'], tabIds: [-1] }),
      })],
    }))
    expect(sessionRules).toEqual([])
    expect(job.warnings).toEqual([])
    expect(uploadedFile('assets/image-0.png')).toBe('image bytes')
  })

  it('混合域名逐张检查权限，仅下载已授权图片，其余保留原链接', async () => {
    const allowed = 'https://allowed.example.com/photo.png'
    const denied = 'https://denied.example.com/photo.png'
    const { contains, pageImage, fetchImage } = setupArticleCapture([allowed, denied])
    contains.mockImplementation(async permissions => permissions.origins?.[0] === 'https://allowed.example.com/*')
    const id = await startArticleSave({ mode: 'selection', format: 'html' })
    const job = await savedJob(id)

    expect(contains.mock.calls).toEqual([
      [{ origins: ['https://allowed.example.com/*'] }],
      [{ origins: ['https://denied.example.com/*'] }],
    ])
    expect(pageImage.mock.calls).toEqual([[allowed]])
    expect(fetchImage).not.toHaveBeenCalled()
    expect(job.warnings).toHaveLength(1)
    expect(uploadedFile('document.html')).toContain('src="assets/image-0.png"')
    expect(uploadedFile('document.html')).toContain(`src="${denied}"`)
    expect(uploadedFile('assets/image-1.png')).toBe('')
  })

  it('用户关闭离线图片时，即使已有权限也不在任何上下文下载', async () => {
    const imageUrl = 'https://allowed.example.com/photo.png'
    const { contains, pageImage, fetchImage } = setupArticleCapture([imageUrl])
    const id = await startArticleSave({ downloadImages: false })
    await savedJob(id)

    expect(contains).not.toHaveBeenCalled()
    expect(pageImage).not.toHaveBeenCalled()
    expect(fetchImage).not.toHaveBeenCalled()
    expect(uploadedFile('document.md')).toContain(imageUrl)
  })

  it('内嵌 data 图片仍可保存为离线资源，无需域名权限', async () => {
    const imageUrl = 'data:image/png;base64,aW1hZ2UgYnl0ZXM='
    const { contains, pageImage, fetchImage } = setupArticleCapture([imageUrl])
    const id = await startArticleSave()
    const job = await savedJob(id)

    expect(contains).not.toHaveBeenCalled()
    expect(pageImage).not.toHaveBeenCalled()
    expect(fetchImage).toHaveBeenCalledWith(imageUrl, expect.anything())
    expect(job.warnings).toEqual([])
    expect(uploadedFile('document.md')).toContain('assets/image-0.png')
  })

  it('允许 native disconnect 操作并拒绝未知操作', async () => {
    nativeRequestMock.mockResolvedValue({ disconnected: true })
    const okRes = await sendRpc({ type: 'native', op: 'disconnect' })
    expect(okRes).toEqual({ ok: true, result: { disconnected: true } })
    expect(nativeRequestMock).toHaveBeenCalledWith('disconnect', {})

    nativeRequestMock.mockClear()
    const badRes = await sendRpc({ type: 'native', op: 'begin', fields: { clip: {} } })
    expect(badRes.ok).toBe(false)
    expect(badRes.error).toContain('未知操作')
    expect(nativeRequestMock).not.toHaveBeenCalled()
  })

  it('withRefererSessionRule 仅作用于非标签页请求并清理重启残留规则', async () => {
    // 模拟 Service Worker 重启前遗留在保留区间的孤立规则
    sessionRules.push({
      id: 41000,
      priority: 1,
      action: { type: 'modifyHeaders' as chrome.declarativeNetRequest.RuleActionType },
      condition: { requestDomains: ['stale.example.com'] },
    })

    const { withRefererSessionRule } = await import('../src/background')
    let activeDuringFetch: chrome.declarativeNetRequest.Rule[] = []
    const value = await withRefererSessionRule(
      'https://img.example.com/photo.png',
      'https://article.example.com/post/1',
      async () => {
        activeDuringFetch = [...sessionRules]
        return 'done'
      }
    )

    expect(value).toBe('done')
    expect(activeDuringFetch).toHaveLength(1)
    expect(activeDuringFetch[0].condition.tabIds).toEqual([-1])
    expect(activeDuringFetch[0].condition.requestDomains).toEqual(['img.example.com'])
    // 孤立规则和本次临时规则都应已清理
    expect(sessionRules).toEqual([])
    expect(updateSessionRulesMock).toHaveBeenCalledWith(
      expect.objectContaining({
        removeRuleIds: [activeDuringFetch[0].id],
        addRules: [expect.objectContaining({ id: activeDuringFetch[0].id })],
      })
    )
  })

  it('pruneOldJobs 清理超过可见上限的旧 failed 任务以释放 Blob', async () => {
    const { pruneOldJobs } = await import('../src/background')
    for (let i = 1; i <= 10; i++) {
      jobStore.set(`job-${i}`, {
        id: `job-${i}`,
        created: i * 1000,
        status: 'failed',
        error: 'network error',
        warnings: [],
        request: {
          tabId: 1,
          workspace: 'ws',
          mode: 'article',
          format: 'markdown',
          destination: 'inbox',
          folder: '',
          downloadImages: true,
          crop: false,
        },
        files: [{ name: 'document.md', blob: new Blob(['data']) }],
      })
    }

    await pruneOldJobs()
    expect(jobStore.size).toBe(8)
    expect(jobStore.has('job-1')).toBe(false)
    expect(jobStore.has('job-2')).toBe(false)
    expect(jobStore.has('job-10')).toBe(true)
    expect(jobStore.has('job-3')).toBe(true)
  })
})
