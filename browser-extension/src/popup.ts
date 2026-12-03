import { rpc, native, element, directoryTree } from './ui'
import { applyI18n, t } from './i18n'
import type { Context, Job, Format, Mode, Destination, SaveRequest } from './types'
applyI18n()
const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T
let context: Context | undefined,
  tab: chrome.tabs.Tab | undefined,
  libraryId: string | undefined,
  folder = ''
let imageOrigins: string[] = []
const mode = $<HTMLSelectElement>('mode'),
  format = $<HTMLSelectElement>('format'),
  message = $('message')
$('settings').onclick = () => chrome.runtime.openOptionsPage()
function help() {
  const screenshot = mode.value === 'screenshot'
  $('crop-row').hidden = !screenshot
  $('images-row').hidden = screenshot || format.value === 'pdf'
  $('format-help').textContent =
    format.value === 'pdf' && !screenshot
      ? t('pdfFormatHelp', '全文 PDF 保留网页打印排版；选区 PDF 只保存选中内容。')
      : ''
  void chrome.storage.local.set({ format: format.value })
}
mode.onchange = help
format.onchange = help
async function save(destination: Destination) {
  if (!context || !tab?.id) return
  try {
    let downloadImages = $<HTMLInputElement>('images').checked
    // 只申请本页点击操作涉及的来源和图片域名权限。
    const permissions: chrome.permissions.Permissions = {}
    if (format.value === 'pdf' && mode.value !== 'screenshot')
      permissions.permissions = ['debugger']
    if (
      downloadImages &&
      mode.value !== 'screenshot' &&
      format.value !== 'pdf' &&
      imageOrigins.length
    )
      permissions.origins = imageOrigins
    if (permissions.permissions?.length || permissions.origins?.length) {
      const granted = await chrome.permissions.request(permissions)
      if (!granted && permissions.permissions?.length)
        throw new Error(t('pdfDebuggerRequired', 'PDF 需要调试权限；可改选 Markdown 或 HTML'))
      if (!granted && permissions.origins?.length) downloadImages = false
    }
    const request: SaveRequest = {
      tabId: tab.id,
      workspace: context.workspace,
      mode: mode.value as Mode,
      format: format.value as Format,
      destination,
      libraryId,
      folder,
      downloadImages,
      crop: $<HTMLInputElement>('crop').checked,
      title: $<HTMLInputElement>('title').value,
    }
    await rpc({ type: 'save', request })
    message.textContent = t('savingNotice', '正在保存，可以关闭此弹窗。')
    if (request.mode === 'screenshot') window.close()
    else await showJobs()
  } catch (error) {
    message.textContent = String(error)
  }
}
$('inbox').onclick = () => void save('inbox')
$('default').onclick = () => void save('default')
$('save-custom').onclick = () => void save('custom')
$('custom').onclick = () => {
  if (!context) return
  $('picker').hidden = !$('picker').hidden
  if (!$('picker').hidden)
    directoryTree($('tree'), context, (id, path, label) => {
      libraryId = id
      folder = path
      $('target').textContent = label
      $<HTMLButtonElement>('save-custom').disabled = false
    })
}
async function showJobs() {
  try {
    const records = await rpc<Job[]>({ type: 'jobs' })
    const box = $('jobs')
    box.replaceChildren()
    for (const job of records.slice(0, 8)) {
      const row = element('div', undefined, 'job')
      row.append(element('strong', job.request.title || t('clipFallbackTitle', '网页保存')))
      row.append(
        element(
          'span',
          (
            {
              capturing: t('statusCapturing', '正在提取'),
              uploading: t('statusUploading', '正在传入 Inkcove'),
              failed: t('statusFailed', '保存失败'),
              saved: t('statusSaved', '已保存'),
            } as const
          )[job.status]
        )
      )
      if (job.document) row.append(element('div', job.document, 'hint'))
      if (job.error) row.append(element('div', job.error, 'error'))
      if (job.warnings.length)
        row.append(
          element(
            'div',
            t('imagesKeptRemote', `${job.warnings.length} 张图片保留原链接`, String(job.warnings.length)),
            'hint'
          )
        )
      if (job.status === 'failed') {
        const retry = element('button', t('retryButton', '重试'))
        retry.onclick = async () => {
          await rpc({ type: 'retry', id: job.id })
          await showJobs()
        }
        row.append(retry)
      }
      if (['saved', 'failed'].includes(job.status)) {
        const remove = element('button', t('removeRecordButton', '移除记录'))
        remove.onclick = async () => {
          await rpc({ type: 'delete', id: job.id })
          await showJobs()
        }
        row.append(remove)
      }
      box.append(row)
    }
    if (!records.length) box.append(element('p', t('recentClipsEmpty', '保存的文章会显示在这里。'), 'hint'))
  } catch (error) {
    message.textContent = String(error)
  }
}
async function init() {
  const saved = await chrome.storage.local.get('format')
  if (typeof saved.format === 'string' && ['markdown', 'html', 'pdf'].includes(saved.format))
    format.value = saved.format
  help()
  ;[tab] = await chrome.tabs.query({ active: true, currentWindow: true })
  $<HTMLInputElement>('title').value = tab?.title || ''
  if (!tab?.id || !tab.url?.startsWith('http'))
    throw new Error(t('normalWebpageOnly', '请在普通网页上使用墨池扩展'))
  try {
    const [state] = await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      func: () => {
        const parseSrcsetUrls = (srcset: string | null): string[] => {
          if (!srcset) return []
          const isWs = (ch: string) =>
            ch === ' ' || ch === '\t' || ch === '\n' || ch === '\r' || ch === '\f'
          const urls: string[] = []
          let pos = 0
          const len = srcset.length
          while (pos < len) {
            while (pos < len && (isWs(srcset[pos]) || srcset[pos] === ',')) pos++
            if (pos >= len) break
            const start = pos
            while (pos < len && !isWs(srcset[pos])) pos++
            let url = srcset.slice(start, pos)
            if (url.endsWith(',')) {
              url = url.replace(/,+$/, '')
            } else {
              while (pos < len && isWs(srcset[pos])) pos++
              let inParens = false
              while (pos < len) {
                const ch = srcset[pos]
                if (ch === '(') inParens = true
                else if (ch === ')') inParens = false
                else if (ch === ',' && !inParens) break
                pos++
              }
              if (pos < len && srcset[pos] === ',') pos++
            }
            if (url) urls.push(url)
          }
          return urls
        }
        return {
          selection: !!window.getSelection()?.toString().trim(),
          origins: [
            ...new Set(
              [...document.images].flatMap(img => {
                const candidates = [
                  img.getAttribute('data-actualsrc'),
                  img.getAttribute('data-original'),
                  img.getAttribute('data-raw-src'),
                  img.getAttribute('data-src'),
                  img.getAttribute('data-lazy-src'),
                  img.getAttribute('data-url'),
                  ...parseSrcsetUrls(img.getAttribute('data-srcset')),
                  ...parseSrcsetUrls(img.getAttribute('srcset')),
                  img.currentSrc,
                  img.getAttribute('src'),
                ]
                const found: string[] = []
                for (const raw of candidates) {
                  if (!raw || /^data:/i.test(raw.trim())) continue
                  try {
                    const u = new URL(raw.trim(), location.href)
                    if (['http:', 'https:'].includes(u.protocol)) found.push(u.origin + '/*')
                  } catch {
                    // ignore malformed candidate
                  }
                }
                return found
              })
            ),
          ],
        }
      },
    })
    if (state.result) {
      mode.querySelector<HTMLOptionElement>('option[value="selection"]')!.disabled =
        !state.result.selection
      imageOrigins = state.result.origins
    }
  } catch {
    mode.querySelector<HTMLOptionElement>('option[value="selection"]')!.disabled = true
  }
  context = await native<Context>('context')
  $('workspace').textContent = context.name
  const defaultDir = context.defaults.directory.split('/').slice(1).join(' / ')
  $('default').textContent = t(
    'saveToDefaultWithDir',
    `存入默认知识库 · ${defaultDir}`,
    defaultDir
  )
  for (const id of ['inbox', 'default', 'custom']) $<HTMLButtonElement>(id).disabled = false
}
void init().catch(error => {
  message.textContent = String(error)
  $('workspace').textContent = t('disconnectedWorkspace', '未连接 · 请打开设置完成绑定')
})
void showJobs()
setInterval(() => void showJobs(), 1500)
