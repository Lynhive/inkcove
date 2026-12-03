// @vitest-environment jsdom
import { Readability } from '@mozilla/readability'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import '../src/extract'
import {
  bestFromSrcset,
  isPlaceholderImageSrc,
  resolveRealImageUrl,
  sanitize,
} from '../src/extract'
import { detectImageMime } from '../src/image-mime'
beforeEach(() => {
  document.title = '网页标题'
  document.body.innerHTML = ''
  window.getSelection()?.removeAllRanges()
})
describe('网页正文', () => {
  it('保留表格代码，去掉活动内容，转换相对链接', () => {
    document.body.innerHTML =
      '<article><h1>文章标题</h1><p>' +
      '这是一段用于验证网页保存的中文正文。'.repeat(50) +
      '</p><a href="/reference">来源</a><table><thead><tr><th>列</th></tr></thead><tbody><tr><td>内容</td></tr></tbody></table><pre><code>const x = 1;</code></pre><img src="https://example.com/a.png" onerror="alert(1)"></article>'
    const article = globalThis.__mochiExtract!('article')
    expect(article.markdown).toContain('| 列 |')
    expect(article.markdown).toContain('const x = 1;')
    expect(article.html).not.toContain('onerror')
    expect(article.images[0].url).toBe('https://example.com/a.png')
    expect(article.markdown).toContain('mochi-asset-0-end')
  })
  it('识别懒加载图片、跳过占位图并去重 noscript', () => {
    document.body.innerHTML = `
      <div id="js_content" style="visibility: hidden;">
        <h1 id="activity-name">深度技术长文</h1>
        <p>${'这是一段包含懒加载图片的测试正文。'.repeat(35)}</p>
        <img src="data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'></svg>" data-src="https://mmbiz.qpic.cn/mmbiz_png/demo/640?wx_fmt=png" />
        <figure>
          <noscript><img src="https://picx.zhimg.com/v2-abc_r.jpg" /></noscript>
          <img src="data:image/svg+xml;utf8,<svg width='1080' height='720'></svg>" data-actualsrc="https://picx.zhimg.com/v2-abc_r.jpg" />
        </figure>
        <img src="data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7" data-original="//i0.hdslb.com/bfs/article/bili-cover.webp" />
      </div>
    `
    // 模拟真实浏览器中 currentSrc 被占位符抢占的情况
    for (const img of document.images) {
      Object.defineProperty(img, 'currentSrc', {
        value: img.getAttribute('src'),
        configurable: true,
      })
    }
    const article = globalThis.__mochiExtract!('article')
    expect(article.images.map(i => i.url)).toEqual([
      'https://mmbiz.qpic.cn/mmbiz_png/demo/640?wx_fmt=png',
      'https://picx.zhimg.com/v2-abc_r.jpg',
      `${location.protocol}//i0.hdslb.com/bfs/article/bili-cover.webp`,
    ])
  })
  it('选区提取同样跳过 SVG 占位符并还原懒加载真图', () => {
    document.body.innerHTML = `
      <div id="sel">
        <p>选区图文段落</p>
        <img src="data:image/svg+xml;utf8,<svg width='1' height='1'></svg>" data-actualsrc="https://picx.zhimg.com/sel-real.png" />
      </div>
    `
    const range = document.createRange()
    range.selectNodeContents(document.getElementById('sel')!)
    window.getSelection()!.addRange(range)
    const clip = globalThis.__mochiExtract!('selection')
    expect(clip.images).toHaveLength(1)
    expect(clip.images[0].url).toBe('https://picx.zhimg.com/sel-real.png')
    expect(isPlaceholderImageSrc('data:image/svg+xml;utf8,<svg></svg>')).toBe(true)
    const dummy = document.querySelector('img')!
    expect(resolveRealImageUrl(dummy, dummy, 'https://zhuanlan.zhihu.com/p/1')).toBe(
      'https://picx.zhimg.com/sel-real.png'
    )
  })
  it('识别非标准图片 MIME 与文件头魔数', () => {
    const pngMagic = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
    const jpgMagic = new Uint8Array([0xff, 0xd8, 0xff, 0xe0])
    expect(detectImageMime('image/wxpic', pngMagic)).toBe('image/png')
    expect(detectImageMime('application/octet-stream', jpgMagic)).toBe('image/jpeg')
    expect(detectImageMime('image/jpg', new Uint8Array())).toBe('image/jpeg')
    expect(detectImageMime('text/html', new Uint8Array([0x3c, 0x68, 0x74, 0x6d]))).toBeNull()
  })
  it('选区只保存选中内容，空选区报错', () => {
    document.body.innerHTML = '<p>不选择</p><p id="selected">需要保存的文字</p>'
    expect(() => globalThis.__mochiExtract!('selection')).toThrow()
    const range = document.createRange()
    range.selectNodeContents(document.getElementById('selected')!)
    window.getSelection()!.addRange(range)
    const clip = globalThis.__mochiExtract!('selection')
    expect(clip.markdown).toBe('需要保存的文字')
    expect(clip.html).not.toContain('不选择')
  })
  it('移除脚本、表单和 javascript 链接', () => {
    const result = sanitize(
      '<script>alert(1)</script><form><input value="secret"></form><a href="javascript:alert(1)" onclick="evil()">link</a>'
    )
    expect(result).not.toMatch(/script|input|onclick|javascript/i)
  })
  it('按 HTML 规范解析 URL 含逗号的 srcset', () => {
    expect(
      bestFromSrcset(
        'https://cdn.example.com/cdn-cgi/image/w=800,q=85/photo.jpg 800w, https://cdn.example.com/cdn-cgi/image/w=1600,q=85/photo.jpg 1600w'
      )
    ).toBe('https://cdn.example.com/cdn-cgi/image/w=1600,q=85/photo.jpg')
    expect(
      bestFromSrcset('/w_800,c_scale/photo.jpg 800w,/w_1200,c_scale/photo.jpg 1200w')
    ).toBe('/w_1200,c_scale/photo.jpg')
    expect(
      bestFromSrcset('/w_400,q=80/a.jpg, /w_800,q=80/b.jpg 2x')
    ).toBe('/w_800,q=80/b.jpg')

    const img = document.createElement('img')
    img.setAttribute(
      'srcset',
      '/cdn-cgi/image/w=800,q=85/photo.jpg 800w, /cdn-cgi/image/w=1200,q=85/photo.jpg 1200w'
    )
    expect(resolveRealImageUrl(img, null, 'https://example.com/post')).toBe(
      'https://example.com/cdn-cgi/image/w=1200,q=85/photo.jpg'
    )
  })
  it('Readability 回退在未修改的 DOM 副本上保留标题、作者与正文容器', () => {
    document.body.innerHTML = `
      <header>
        <h1 id="activity-name">未修改标题</h1>
        <a id="js_name">原作者</a>
      </header>
      <div id="js_content" style="visibility: hidden; opacity: 0;">
        <p>兜底正文内容</p>
        <img data-src="https://mmbiz.qpic.cn/mmbiz_png/fallback/640.png" src="data:image/svg+xml;utf8,<svg></svg>" />
      </div>
    `
    // 模拟 Readability 破坏性修改传入文档后仍解析失败返回 null
    const parseSpy = vi
      .spyOn(Readability.prototype, 'parse')
      .mockImplementationOnce(function (this: { _doc?: Document }) {
        this._doc?.body.replaceChildren()
        return null
      })
    try {
      const clip = globalThis.__mochiExtract!('article')
      expect(clip.title).toBe('未修改标题')
      expect(clip.author).toBe('原作者')
      expect(clip.markdown).toContain('兜底正文内容')
      expect(clip.images).toHaveLength(1)
      expect(clip.images[0].url).toBe('https://mmbiz.qpic.cn/mmbiz_png/fallback/640.png')
    } finally {
      parseSpy.mockRestore()
    }
  })
  it('选区 printHtml 禁止注入 style 标签和内联 style 属性', () => {
    document.body.innerHTML = `
      <div id="sel-style">
        <style>body { background: url(https://evil.example/leak.png); }</style>
        <p style="background: url(https://evil.example/a.png); color: red;">保留<strong>语义加粗</strong></p>
      </div>
    `
    const range = document.createRange()
    range.selectNodeContents(document.getElementById('sel-style')!)
    window.getSelection()!.addRange(range)
    const clip = globalThis.__mochiExtract!('selection')
    expect(clip.printHtml).toContain('<strong>语义加粗</strong>')
    expect(clip.printHtml).not.toMatch(/<style/i)
    expect(clip.printHtml).not.toMatch(/\bstyle=/i)
    expect(clip.printHtml).not.toContain('evil.example')
  })
})
