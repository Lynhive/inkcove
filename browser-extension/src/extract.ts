import { Readability } from '@mozilla/readability'
import DOMPurify from 'dompurify'
import TurndownService from 'turndown'
import { gfm } from 'turndown-plugin-gfm'
import type { Extracted, Mode } from './types'

const LAZY_SRC_ATTRS = [
  'data-actualsrc',
  'data-original',
  'data-raw-src',
  'data-src',
  'data-lazy-src',
  'data-url',
] as const

export function isPlaceholderImageSrc(raw: string | null | undefined): boolean {
  if (!raw) return true
  const s = raw.trim()
  if (!s || s === 'about:blank' || /^javascript:/i.test(s)) return true
  // 过滤常见的 1×1 SVG / 透明 GIF 懒加载占位图
  if (/^data:image\/svg/i.test(s)) return true
  if (/^data:image\/gif;base64,R0lGODlhAQAB/i.test(s)) return true
  if (/\/(blank|spacer|1x1|pixel)\.(gif|png)(\?|$)/i.test(s)) return true
  return false
}

function isAsciiWhitespace(ch: string): boolean {
  return ch === ' ' || ch === '\t' || ch === '\n' || ch === '\r' || ch === '\f'
}

export function parseSrcset(
  srcset: string | null | undefined
): Array<{ url: string; descriptor: string }> {
  if (!srcset) return []
  const candidates: Array<{ url: string; descriptor: string }> = []
  let pos = 0
  const len = srcset.length
  while (pos < len) {
    while (pos < len && (isAsciiWhitespace(srcset[pos]) || srcset[pos] === ',')) pos++
    if (pos >= len) break
    const urlStart = pos
    while (pos < len && !isAsciiWhitespace(srcset[pos])) pos++
    let url = srcset.slice(urlStart, pos)
    let descriptor = ''
    if (url.endsWith(',')) {
      url = url.replace(/,+$/, '')
    } else {
      while (pos < len && isAsciiWhitespace(srcset[pos])) pos++
      const descStart = pos
      let inParens = false
      while (pos < len) {
        const ch = srcset[pos]
        if (ch === '(') inParens = true
        else if (ch === ')') inParens = false
        else if (ch === ',' && !inParens) break
        pos++
      }
      descriptor = srcset.slice(descStart, pos).trim()
      if (pos < len && srcset[pos] === ',') pos++
    }
    if (url) candidates.push({ url, descriptor })
  }
  return candidates
}

export function bestFromSrcset(srcset: string | null | undefined): string | null {
  let bestUrl: string | null = null
  let bestScore = -1
  for (const { url, descriptor } of parseSrcset(srcset)) {
    if (!url || isPlaceholderImageSrc(url)) continue
    const desc = descriptor.split(/\s+/)[0] || ''
    const score = /^\d+w$/i.test(desc)
      ? parseFloat(desc) || 0
      : /^\d+(?:\.\d+)?x$/i.test(desc)
        ? (parseFloat(desc) || 1) * 1000
        : 1
    if (score >= bestScore) {
      bestScore = score
      bestUrl = url
    }
  }
  return bestUrl
}

export function resolveRealImageUrl(
  img: Element,
  liveImg?: HTMLImageElement | null,
  baseHref: string = location.href
): string | null {
  const candidates: (string | null | undefined)[] = []
  for (const attr of LAZY_SRC_ATTRS) {
    candidates.push(img.getAttribute(attr))
  }
  candidates.push(
    bestFromSrcset(img.getAttribute('data-srcset')),
    bestFromSrcset(img.getAttribute('srcset')),
    liveImg?.currentSrc,
    img.getAttribute('src')
  )
  for (const raw of candidates) {
    if (isPlaceholderImageSrc(raw)) continue
    try {
      const resolved = new URL(raw!.trim(), baseHref)
      if (['http:', 'https:', 'data:'].includes(resolved.protocol)) {
        return resolved.href
      }
    } catch {
      // 忽略单个损坏候选属性，继续尝试后续属性
    }
  }
  return null
}

export function sanitize(html: string): string {
  return DOMPurify.sanitize(html, {
    USE_PROFILES: { html: true },
    FORBID_TAGS: [
      'form',
      'input',
      'button',
      'textarea',
      'select',
      'iframe',
      'object',
      'embed',
      'style',
      'link',
      'meta',
      'base',
    ],
    FORBID_ATTR: ['srcset', 'style', 'id', 'name'],
  })
}
export function sanitizePrintHtml(html: string): string {
  return DOMPurify.sanitize(html, {
    USE_PROFILES: { html: true },
    FORBID_TAGS: [
      'script',
      'style',
      'iframe',
      'object',
      'embed',
      'form',
      'input',
      'button',
      'textarea',
      'select',
      'link',
      'meta',
      'base',
    ],
    FORBID_ATTR: ['style', 'srcset'],
  })
}

globalThis.__mochiExtract = (mode: Mode): Extracted => {
  let html = '',
    printHtml = '',
    title = document.title,
    author: string | null = null
  if (mode === 'selection') {
    const selection = window.getSelection()
    if (!selection?.rangeCount || selection.isCollapsed) throw new Error('请先选择需要收藏的内容')
    const range = selection.getRangeAt(0)
    const box = document.createElement('div')
    box.append(range.cloneContents())
    for (const ns of box.querySelectorAll('noscript')) {
      if (ns.parentElement?.querySelector('img')) ns.remove()
    }
    for (const img of box.querySelectorAll('img')) {
      const resolved = resolveRealImageUrl(img, null, location.href)
      if (resolved) img.setAttribute('src', resolved)
      else img.remove()
      img.removeAttribute('srcset')
    }
    html = box.innerHTML
    for (const a of box.querySelectorAll('a[href]')) {
      try {
        a.setAttribute('href', new URL(a.getAttribute('href')!, location.href).href)
      } catch {
        a.removeAttribute('href')
      }
    }
    printHtml = sanitizePrintHtml(box.innerHTML)
  } else {
    const clone = document.cloneNode(true) as Document
    const liveImages = [...document.images]
    ;[...clone.images].forEach((img, i) => {
      const resolved = resolveRealImageUrl(img, liveImages[i], location.href)
      if (resolved) {
        img.setAttribute('src', resolved)
      }
      img.removeAttribute('srcset')
    })
    // 部分页面会在 <figure> 内同时保留 <noscript> 兜底图和懒加载 <img>，还原真图后移除冗余 noscript 防止重复。
    for (const ns of clone.querySelectorAll('noscript')) {
      if (ns.parentElement?.querySelector('img[src]')) ns.remove()
    }
    // 部分正文容器初始带有行内隐藏样式，清理后避免 Readability 误判为不可见内容。
    const wxContent = clone.getElementById('js_content')
    if (wxContent) {
      wxContent.style.removeProperty('visibility')
      wxContent.style.removeProperty('opacity')
    }
    // Readability 会修改传入的文档树，单独克隆后再解析以保留未修改的兜底节点。
    const readabilityClone = clone.cloneNode(true) as Document
    const article = new Readability(readabilityClone).parse()
    const fallbackContainer = clone.querySelector(
      '#js_content, .Post-RichTextContainer, .RichContent-inner, .article-holder, .opus-module-content'
    )
    if (article?.content && (article.textContent?.trim() || article.content.includes('<img'))) {
      html = article.content
      title = article.title || title
      author = article.byline || null
    } else if (
      fallbackContainer &&
      (fallbackContainer.textContent?.trim() || fallbackContainer.querySelector('img'))
    ) {
      html = fallbackContainer.innerHTML
      title =
        clone.querySelector('#activity-name, .Post-Title, .title-container h1')?.textContent?.trim() ||
        title
      author =
        clone.querySelector('#js_name, .AuthorInfo-name, .up-name')?.textContent?.trim() || null
    } else {
      throw new Error('无法识别文章正文，请改用选区或截图')
    }
    printHtml = sanitizePrintHtml(html)
  }
  const box = document.createElement('div')
  box.innerHTML = sanitize(html)
  for (const a of box.querySelectorAll('a[href]')) {
    try {
      const u = new URL(a.getAttribute('href')!, location.href)
      if (['http:', 'https:', 'mailto:'].includes(u.protocol)) a.setAttribute('href', u.href)
      else a.removeAttribute('href')
    } catch {
      a.removeAttribute('href')
    }
  }
  const images: Extracted['images'] = []
  for (const img of box.querySelectorAll('img')) {
    const resolved = resolveRealImageUrl(img, null, location.href)
    if (!resolved) {
      img.remove()
      continue
    }
    const token = `mochi-asset-${images.length}-end`
    images.push({ token, url: resolved })
    img.src = token
    img.removeAttribute('srcset')
  }
  if (mode === 'selection' && images.length > 0) {
    const printBox = document.createElement('div')
    printBox.innerHTML = printHtml
    let idx = 0
    for (const img of printBox.querySelectorAll('img')) {
      const resolved = resolveRealImageUrl(img, null, location.href)
      if (!resolved) {
        img.remove()
        continue
      }
      const match =
        images[idx]?.url === resolved
          ? images[idx++]
          : images.find(item => item.url === resolved)
      if (match) {
        img.setAttribute('src', match.token)
      }
      img.removeAttribute('srcset')
    }
    printHtml = printBox.innerHTML
  }
  const turndown = new TurndownService({ headingStyle: 'atx', codeBlockStyle: 'fenced' })
  turndown.use(gfm)
  return {
    title,
    url: location.href,
    author,
    html: box.innerHTML,
    markdown: turndown.turndown(box),
    printHtml,
    excerpt: box.textContent?.trim().slice(0, 800) || '',
    images,
  }
}
