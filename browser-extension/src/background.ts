import { PDFDocument } from 'pdf-lib'
import { getJob, putJob, jobs, deleteJob, store } from './db'
import { detectImageMime, IMAGE_MIME_EXT } from './image-mime'
import {
  nativeRequest,
  sha256,
  encode,
  decode,
  MAX_IMAGE,
  MAX_TOTAL,
  readingHtml,
  escapeHtml,
} from './protocol'
import type { Job, SaveRequest, Extracted, ClipFile, Context } from './types'

const running = new Set<string>()
const SESSION_RULE_ID_MIN = 41000
const SESSION_RULE_ID_MAX = 41999
const VISIBLE_JOB_CAP = 8
let nextSessionRuleId = SESSION_RULE_ID_MIN
const activeSessionRuleIds = new Set<number>()
let sessionRulesCleaned = false

export async function cleanupOrphanedSessionRules(): Promise<void> {
  if (
    !chrome.declarativeNetRequest?.getSessionRules ||
    !chrome.declarativeNetRequest?.updateSessionRules
  ) {
    return
  }
  try {
    const existing = await chrome.declarativeNetRequest.getSessionRules()
    const staleIds = existing
      .map(rule => rule.id)
      .filter(
        id =>
          id >= SESSION_RULE_ID_MIN &&
          id <= SESSION_RULE_ID_MAX &&
          !activeSessionRuleIds.has(id)
      )
    if (staleIds.length) {
      await chrome.declarativeNetRequest.updateSessionRules({ removeRuleIds: staleIds })
    }
    sessionRulesCleaned = true
  } catch {
    // 忽略不支持或暂时不可用的规则清理错误
  }
}

async function allocateSessionRuleId(): Promise<number> {
  const used = new Set(activeSessionRuleIds)
  if (chrome.declarativeNetRequest?.getSessionRules) {
    try {
      const existing = await chrome.declarativeNetRequest.getSessionRules()
      for (const rule of existing) used.add(rule.id)
    } catch {
      // 忽略查询错误，回退到进程内计数
    }
  }
  const span = SESSION_RULE_ID_MAX - SESSION_RULE_ID_MIN + 1
  for (let i = 0; i < span; i++) {
    const candidate =
      SESSION_RULE_ID_MIN + ((nextSessionRuleId - SESSION_RULE_ID_MIN + i) % span)
    if (!used.has(candidate)) {
      nextSessionRuleId =
        SESSION_RULE_ID_MIN + ((candidate - SESSION_RULE_ID_MIN + 1) % span)
      return candidate
    }
  }
  const fallback = nextSessionRuleId
  nextSessionRuleId =
    SESSION_RULE_ID_MIN + ((nextSessionRuleId - SESSION_RULE_ID_MIN + 1) % span)
  return fallback
}

export async function pruneOldJobs(): Promise<void> {
  try {
    const all = (await jobs()).sort((a, b) => b.created - a.created)
    for (const job of all.slice(VISIBLE_JOB_CAP)) {
      if (running.has(job.id)) continue
      if (job.status === 'failed' || job.status === 'saved') {
        await deleteJob(job.id)
      }
    }
  } catch {
    // 忽略旧记录清理失败，不影响当前保存结果
  }
}
async function status(job: Job) {
  await putJob(job)
  await chrome.action.setBadgeText({
    text: job.status === 'saved' ? '✓' : job.status === 'failed' ? '!' : '…',
  })
  await chrome.action.setBadgeBackgroundColor({
    color: job.status === 'failed' ? '#b84040' : '#176858',
  })
}
async function boundedImage(url: string): Promise<Blob> {
  const response = await fetch(url, { credentials: 'include', signal: AbortSignal.timeout(20000) })
  if (!response.ok) throw new Error(`图片下载失败 (${response.status})`)
  const headerMime = response.headers.get('content-type')
  const reader = response.body?.getReader()
  if (!reader) throw new Error('图片内容为空')
  const parts: Uint8Array[] = []
  let length = 0
  try {
    while (true) {
      const { done, value } = await reader.read()
      if (done) break
      length += value.length
      if (length > MAX_IMAGE) throw new Error('单张图片超过 20 MiB')
      parts.push(value)
    }
  } catch (error) {
    await reader.cancel()
    throw error
  }
  const head = new Uint8Array(Math.min(length, 32))
  let offset = 0
  for (const part of parts) {
    const slice = part.subarray(0, head.length - offset)
    head.set(slice, offset)
    offset += slice.length
    if (offset >= head.length) break
  }
  const mime = detectImageMime(headerMime, head)
  if (!mime) throw new Error('不支持的图片格式')
  return new Blob(parts as BlobPart[], { type: mime })
}

/**
 * 优先在当前标签页上下文中拉取图片，复用页面自身的缓存与会话信息；
 * 如果受跨域限制无法直接读取，则回退到后台通过临时规则补齐页面来源信息后再下载。
 */
async function fetchImageInPageContext(
  tabId: number,
  imageUrl: string,
  maxBytes: number
): Promise<Blob | null> {
  try {
    const [res] = await chrome.scripting.executeScript({
      target: { tabId },
      func: async (targetUrl: string, limit: number) => {
        try {
          const r = await fetch(targetUrl, {
            credentials: 'include',
            cache: 'force-cache',
            signal: AbortSignal.timeout(12000),
          })
          if (!r.ok) return null
          const buf = await r.arrayBuffer()
          if (buf.byteLength === 0 || buf.byteLength > limit) return null
          const bytes = new Uint8Array(buf)
          let binary = ''
          for (let i = 0; i < bytes.length; i += 0x8000) {
            binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
          }
          return {
            b64: btoa(binary),
            contentType: r.headers.get('content-type') || '',
          }
        } catch {
          return null
        }
      },
      args: [imageUrl, maxBytes],
    })
    if (!res?.result?.b64) return null
    const bytes = decode(res.result.b64)
    const mime = detectImageMime(res.result.contentType, bytes.subarray(0, 32))
    if (!mime) return null
    return new Blob([bytes as BlobPart], { type: mime })
  } catch {
    return null
  }
}

export async function withRefererSessionRule<T>(
  imageUrl: string,
  refererUrl: string,
  fn: () => Promise<T>
): Promise<T> {
  if (!chrome.declarativeNetRequest?.updateSessionRules || imageUrl.startsWith('data:')) {
    return fn()
  }
  if (!sessionRulesCleaned) {
    await cleanupOrphanedSessionRules()
  }
  const ruleId = await allocateSessionRuleId()
  activeSessionRuleIds.add(ruleId)
  let installed = false
  try {
    const targetHost = new URL(imageUrl).hostname
    await chrome.declarativeNetRequest.updateSessionRules({
      removeRuleIds: [ruleId],
      addRules: [
        {
          id: ruleId,
          priority: 1,
          action: {
            type: 'modifyHeaders' as chrome.declarativeNetRequest.RuleActionType,
            requestHeaders: [
              {
                header: 'Referer',
                operation: 'set' as chrome.declarativeNetRequest.HeaderOperation,
                value: refererUrl,
              },
              {
                header: 'Origin',
                operation: 'remove' as chrome.declarativeNetRequest.HeaderOperation,
              },
            ],
          },
          condition: {
            requestDomains: [targetHost],
            tabIds: [-1],
            resourceTypes: [
              'xmlhttprequest' as chrome.declarativeNetRequest.ResourceType,
              'image' as chrome.declarativeNetRequest.ResourceType,
              'other' as chrome.declarativeNetRequest.ResourceType,
            ],
          },
        },
      ],
    })
    installed = true
  } catch {
    installed = false
  }
  try {
    return await fn()
  } finally {
    activeSessionRuleIds.delete(ruleId)
    if (installed) {
      await chrome.declarativeNetRequest
        .updateSessionRules({ removeRuleIds: [ruleId] })
        .catch(() => {})
    }
  }
}

async function downloadArticleImage(
  tabId: number,
  imageUrl: string,
  pageUrl: string
): Promise<Blob> {
  if (imageUrl.startsWith('data:')) {
    return boundedImage(imageUrl)
  }
  // 页面上下文也会发起网络请求，须先检查本张图片的域名权限。
  const origin = new URL(imageUrl).origin + '/*'
  const hasOrigin = await chrome.permissions.contains({ origins: [origin] })
  if (!hasOrigin) {
    throw new Error(`尚未授权图片域名 (${new URL(imageUrl).hostname})`)
  }
  const fromPage = await fetchImageInPageContext(tabId, imageUrl, MAX_IMAGE)
  if (fromPage) return fromPage

  return withRefererSessionRule(imageUrl, pageUrl, () => boundedImage(imageUrl))
}
async function extract(tabId: number, mode: SaveRequest['mode']): Promise<Extracted> {
  await chrome.scripting.executeScript({ target: { tabId }, files: ['extract.js'] })
  const [result] = await chrome.scripting.executeScript({
    target: { tabId },
    func: m => {
      if (!globalThis.__mochiExtract) throw new Error('正文提取器未加载')
      return globalThis.__mochiExtract(m)
    },
    args: [mode],
  })
  if (!result?.result) throw new Error('无法提取此页面')
  return result.result
}
async function cropRegion(
  tabId: number,
  crop: boolean
): Promise<{
  x: number
  y: number
  width: number
  height: number
  viewportWidth: number
  viewportHeight: number
}> {
  const [r] = await chrome.scripting.executeScript({
    target: { tabId },
    func: async (crop: boolean) => {
      if (!crop)
        return {
          x: 0,
          y: 0,
          width: innerWidth,
          height: innerHeight,
          viewportWidth: innerWidth,
          viewportHeight: innerHeight,
        }
      return new Promise<{
        x: number
        y: number
        width: number
        height: number
        viewportWidth: number
        viewportHeight: number
      }>((resolve, reject) => {
        const overlay = document.createElement('div')
        Object.assign(overlay.style, {
          position: 'fixed',
          inset: '0',
          zIndex: '2147483647',
          cursor: 'crosshair',
          background: 'rgba(0,0,0,.14)',
          touchAction: 'none',
        })
        const frame = document.createElement('div')
        Object.assign(frame.style, {
          position: 'absolute',
          border: '2px solid #30ba94',
          background: 'rgba(255,255,255,.15)',
          pointerEvents: 'none',
        })
        overlay.append(frame)
        const label = document.createElement('div')
        label.textContent = '拖动框选 · Esc 取消'
        Object.assign(label.style, {
          position: 'absolute',
          top: '18px',
          left: '50%',
          transform: 'translateX(-50%)',
          padding: '10px 18px',
          background: '#163a31',
          color: 'white',
          font: '14px system-ui',
          borderRadius: '8px',
        })
        overlay.append(label)
        let start: { x: number; y: number } | null = null
        let timer: ReturnType<typeof setTimeout>
        const cleanup = () => {
          overlay.remove()
          document.removeEventListener('keydown', key, true)
          clearTimeout(timer)
        }
        const key = (e: KeyboardEvent) => {
          if (e.key === 'Escape') {
            e.preventDefault()
            e.stopPropagation()
            cleanup()
            reject(new Error('已取消框选'))
          }
        }
        document.addEventListener('keydown', key, true)
        timer = setTimeout(() => {
          cleanup()
          reject(new Error('框选超时'))
        }, 120000)
        overlay.onpointerdown = e => {
          e.preventDefault()
          start = { x: e.clientX, y: e.clientY }
          overlay.setPointerCapture(e.pointerId)
        }
        overlay.onpointermove = e => {
          if (!start) return
          Object.assign(frame.style, {
            left: `${Math.min(start.x, e.clientX)}px`,
            top: `${Math.min(start.y, e.clientY)}px`,
            width: `${Math.abs(start.x - e.clientX)}px`,
            height: `${Math.abs(start.y - e.clientY)}px`,
          })
        }
        overlay.onpointerup = async e => {
          if (!start) return
          const x = Math.max(0, Math.min(start.x, e.clientX)),
            y = Math.max(0, Math.min(start.y, e.clientY)),
            width = Math.min(innerWidth, Math.max(start.x, e.clientX)) - x,
            height = Math.min(innerHeight, Math.max(start.y, e.clientY)) - y
          cleanup()
          if (width < 4 || height < 4) {
            reject(new Error('框选范围太小'))
            return
          }
          await new Promise(requestAnimationFrame)
          await new Promise(requestAnimationFrame)
          resolve({ x, y, width, height, viewportWidth: innerWidth, viewportHeight: innerHeight })
        }
        document.documentElement.append(overlay)
      })
    },
    args: [crop],
  })
  if (!r?.result) throw new Error('截图失败')
  return r.result
}
async function screenshot(tab: chrome.tabs.Tab, request: SaveRequest): Promise<Blob> {
  const rect = await cropRegion(tab.id!, request.crop)
  const active = await chrome.tabs.query({ active: true, windowId: tab.windowId })
  if (active[0]?.id !== tab.id) throw new Error('截图时页面已切换，请重试')
  const url = await chrome.tabs.captureVisibleTab(tab.windowId, { format: 'png' })
  const image = await createImageBitmap(await (await fetch(url)).blob())
  const sx = image.width / rect.viewportWidth,
    sy = image.height / rect.viewportHeight
  const canvas = new OffscreenCanvas(Math.round(rect.width * sx), Math.round(rect.height * sy))
  canvas
    .getContext('2d')!
    .drawImage(
      image,
      rect.x * sx,
      rect.y * sy,
      rect.width * sx,
      rect.height * sy,
      0,
      0,
      canvas.width,
      canvas.height
    )
  image.close()
  return canvas.convertToBlob({ type: 'image/png' })
}
async function printPdf(tabId: number, html?: string): Promise<Blob> {
  if (!(await chrome.permissions.contains({ permissions: ['debugger'] })))
    throw new Error('请先允许 PDF 所需的调试权限')
  let temporary: number | undefined
  let key: string | undefined
  let attached = false
  try {
    if (html) {
      key = crypto.randomUUID()
      await store('print', 'readwrite', s => s.put({ html, ready: false }, key!))
      const tab = await chrome.tabs.create({
        url: chrome.runtime.getURL(`print.html?id=${key}`),
        active: false,
      })
      temporary = tab.id
      tabId = tab.id!
      let ready = false
      for (let i = 0; i < 150; i++) {
        const state = await store<{ ready: boolean }>('print', 'readonly', s => s.get(key!))
        if (state?.ready) {
          ready = true
          break
        }
        await new Promise(r => setTimeout(r, 100))
      }
      if (!ready) throw new Error('PDF 排版超时')
    }
    await chrome.debugger.attach({ tabId }, '1.3')
    attached = true
    const result = (await chrome.debugger.sendCommand({ tabId }, 'Page.printToPDF', {
      printBackground: true,
      preferCSSPageSize: true,
      transferMode: 'ReturnAsStream',
    })) as { stream?: string; data?: string }
    if (result.data) return new Blob([decode(result.data) as BlobPart], { type: 'application/pdf' })
    if (!result.stream) throw new Error('浏览器未返回 PDF')
    const chunks: Uint8Array[] = []
    let size = 0
    try {
      while (true) {
        const part = (await chrome.debugger.sendCommand({ tabId }, 'IO.read', {
          handle: result.stream,
          size: 196608,
        })) as { data: string; base64Encoded?: boolean; eof: boolean }
        const bytes = part.base64Encoded ? decode(part.data) : new TextEncoder().encode(part.data)
        size += bytes.length
        if (size > MAX_TOTAL) throw new Error('PDF 超过 100 MiB')
        chunks.push(bytes)
        if (part.eof) break
      }
    } finally {
      await chrome.debugger
        .sendCommand({ tabId }, 'IO.close', { handle: result.stream })
        .catch(() => {})
    }
    return new Blob(chunks as BlobPart[], { type: 'application/pdf' })
  } finally {
    if (attached) await chrome.debugger.detach({ tabId }).catch(() => {})
    if (temporary) await chrome.tabs.remove(temporary).catch(() => {})
    if (key) await store('print', 'readwrite', s => s.delete(key!))
  }
}
async function capture(job: Job): Promise<void> {
  const request = job.request
  const tab = await chrome.tabs.get(request.tabId)
  if (!tab.url || !/^https?:\/\//.test(tab.url)) throw new Error('此页面不支持保存，请打开普通网页')
  const capturedAt = Date.now()
  let title = request.title?.trim() || tab.title?.trim() || '网页收藏',
    author: string | null = null,
    excerpt = '',
    html = '',
    markdown = ''
  const files: ClipFile[] = []
  let document: Blob
  if (request.mode === 'screenshot') {
    const png = await screenshot(tab, request)
    if (png.size > MAX_IMAGE) throw new Error('截图超过 20 MiB')
    if (request.format === 'pdf') {
      const pdf = await PDFDocument.create()
      const image = await pdf.embedPng(await png.arrayBuffer())
      const scale = Math.min(1, 14400 / Math.max(image.width, image.height))
      const page = pdf.addPage([image.width * scale, image.height * scale])
      page.drawImage(image, {
        x: 0,
        y: 0,
        width: image.width * scale,
        height: image.height * scale,
      })
      document = new Blob([(await pdf.save()) as BlobPart], { type: 'application/pdf' })
    } else {
      files.push({ name: 'assets/screenshot.png', blob: png })
      html = '<img src="assets/screenshot.png" alt="网页截图">'
      markdown = '![网页截图](assets/screenshot.png)'
      document = new Blob()
    }
  } else {
    const article = await extract(request.tabId, request.mode)
    if (article.images.length > 999) throw new Error('正文图片超过 999 张，请改用选区保存')
    title = request.title?.trim() || article.title.trim() || title
    author = article.author
    excerpt = article.excerpt
    html = article.html
    markdown = article.markdown
    if (request.format === 'pdf') {
      let pdfHtml: string | undefined
      if (request.mode === 'selection') {
        let printBody = article.printHtml
        let inlinedBytes = 0
        for (const [i, image] of article.images.entries()) {
          if (image.url.startsWith('data:')) {
            if (printBody.includes(image.token)) {
              printBody = printBody.replaceAll(image.token, () => escapeHtml(image.url))
            }
            continue
          }
          let dataUrl = ''
          try {
            if (request.downloadImages === false) throw new Error('未启用离线图片')
            const blob = await downloadArticleImage(request.tabId, image.url, tab.url)
            inlinedBytes += blob.size
            if (inlinedBytes > MAX_TOTAL) throw new Error('单次保存附件超过 100 MiB')
            const bytes = new Uint8Array(await blob.arrayBuffer())
            dataUrl = `data:${blob.type};base64,${encode(bytes)}`
          } catch (e) {
            job.warnings.push(`图片 ${i + 1} 未内嵌到 PDF：${String(e)}`)
          }
          if (printBody.includes(image.token)) {
            printBody = printBody.replaceAll(image.token, () => escapeHtml(dataUrl))
          } else if (dataUrl) {
            const escapedUrl = escapeHtml(image.url)
            printBody = printBody.replaceAll(
              `src="${escapedUrl}"`,
              () => `src="${escapeHtml(dataUrl)}"`
            )
          }
        }
        pdfHtml = readingHtml(title, tab.url, printBody, capturedAt)
      }
      document = await printPdf(request.tabId, pdfHtml)
    } else {
      for (const [i, image] of article.images.entries()) {
        let replacement = image.url
        try {
          if (request.downloadImages === false) throw new Error('未启用离线图片')
          const blob = await downloadArticleImage(request.tabId, image.url, tab.url)
          const ext = IMAGE_MIME_EXT[blob.type] || 'png'
          replacement = `assets/image-${i}.${ext}`
          files.push({ name: replacement, blob })
        } catch (e) {
          job.warnings.push(`图片 ${i + 1} 保留原链接：${String(e)}`)
        }
        html = html.replaceAll(image.token, () => escapeHtml(replacement))
        markdown = markdown.replaceAll(image.token, () =>
          replacement.replace(/\(/g, '%28').replace(/\)/g, '%29')
        )
        if (files.reduce((n, f) => n + f.blob.size, 0) > MAX_TOTAL)
          throw new Error('单次保存附件超过 100 MiB')
      }
      document = new Blob()
    }
  }
  if (request.format === 'html')
    document = new Blob([readingHtml(title, tab.url, html, capturedAt)], {
      type: 'text/html;charset=utf-8',
    })
  if (request.format === 'markdown')
    document = new Blob(
      [
        `# ${title.replace(/[\r\n]/g, ' ')}\n\n来源：<${tab.url}>\n保存时间：${new Date(capturedAt).toISOString()}${author ? `\n作者：${author}` : ''}\n\n${markdown}\n`,
      ],
      { type: 'text/markdown;charset=utf-8' }
    )
  const ext = request.format === 'markdown' ? 'md' : request.format
  files.unshift({ name: `document.${ext}`, blob: document! })
  if (files.reduce((n, f) => n + f.blob.size, 0) > MAX_TOTAL)
    throw new Error('单次保存不能超过 100 MiB')
  job.files = files
  job.clip = {
    clipId: job.id,
    workspace: request.workspace,
    title,
    url: tab.url,
    author,
    capturedAt,
    mode: request.mode,
    format: request.format,
    destination: request.destination,
    libraryId: request.libraryId,
    folder: request.folder,
    excerpt,
    files: await Promise.all(
      files.map(async f => ({ name: f.name, size: f.blob.size, sha256: await sha256(f.blob) }))
    ),
  }
  await putJob(job)
}
async function run(id: string) {
  if (running.has(id)) return
  running.add(id)
  const job = await getJob(id)
  if (!job) {
    running.delete(id)
    return
  }
  try {
    if (!job.clip || !job.files) {
      job.status = 'capturing'
      await status(job)
      await capture(job)
    }
    job.status = 'uploading'
    delete job.error
    await status(job)
    const common = { workspace: job.request.workspace, clipId: job.id }
    const existing = await nativeRequest<{ status: string; document?: string }>('result', common)
    if (existing.status === 'saved') {
      job.document = existing.document
    } else {
      await nativeRequest('begin', { workspace: job.request.workspace, clip: job.clip })
      for (const file of job.files!) {
        for (let offset = 0; offset < file.blob.size; offset += 196608) {
          const bytes = new Uint8Array(await file.blob.slice(offset, offset + 196608).arrayBuffer())
          await nativeRequest('chunk', { ...common, name: file.name, offset, data: encode(bytes) })
        }
        if (file.blob.size === 0)
          await nativeRequest('chunk', { ...common, name: file.name, offset: 0, data: '' })
      }
      const result = await nativeRequest<{ status: string; document: string }>('commit', common)
      if (result.status !== 'saved') throw new Error('Inkcove 未确认保存成功')
      job.document = result.document
    }
    job.status = 'saved'
    delete job.files
    delete job.clip
    await status(job)
  } catch (e) {
    job.status = 'failed'
    job.error = e instanceof Error ? e.message : String(e)
    await status(job)
  } finally {
    running.delete(id)
    await pruneOldJobs()
  }
}
chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  if (
    sender.id !== chrome.runtime.id ||
    (sender.tab && !sender.url?.startsWith(chrome.runtime.getURL('')))
  )
    return
  ;(async () => {
    switch (message.type) {
      case 'native': {
        if (!['ping', 'context', 'folders', 'defaults', 'disconnect'].includes(message.op))
          throw new Error('未知操作')
        return nativeRequest(message.op, message.fields || {})
      }
      case 'save': {
        const context = await nativeRequest<Context>('context')
        if (context.workspace !== message.request.workspace)
          throw new Error('工作区已切换，请刷新后重试')
        const job: Job = {
          id: crypto.randomUUID(),
          request: message.request,
          created: Date.now(),
          status: 'capturing',
          warnings: [],
        }
        await putJob(job)
        void run(job.id)
        return { id: job.id }
      }
      case 'jobs':
        return (await jobs())
          .sort((a, b) => b.created - a.created)
          .map(({ files, clip, ...job }) => job)
      case 'retry':
        void run(message.id)
        return {}
      case 'delete':
        if (running.has(message.id)) throw new Error('任务仍在保存，请稍后删除')
        await deleteJob(message.id)
        return {}
      default:
        throw new Error('未知扩展操作')
    }
  })().then(
    result => sendResponse({ ok: true, result }),
    error => sendResponse({ ok: false, error: String(error.message || error) })
  )
  return true
})
async function recover() {
  await cleanupOrphanedSessionRules()
  for (const job of await jobs()) {
    if (job.status === 'uploading' && job.clip && job.files) void run(job.id)
    else if (job.status === 'capturing' && !running.has(job.id)) {
      job.status = 'failed'
      job.error = '浏览器中断了内容提取，请回到原页面后重试'
      await status(job)
    }
  }
  await pruneOldJobs()
}
chrome.runtime.onStartup.addListener(() => void recover())
chrome.alarms.onAlarm.addListener(alarm => {
  if (alarm.name === 'recover') void recover()
})
chrome.runtime.onInstalled.addListener(() => {
  void cleanupOrphanedSessionRules()
  void chrome.alarms.create('recover', { periodInMinutes: 1 })
})
