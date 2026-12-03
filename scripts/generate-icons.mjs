// Pure Node.js (zero external dependencies) SVG-to-PNG/ICO/ICNS icon generator.
// Rasterizes `public/logo.svg` directly with 4x4 supersampled anti-aliasing and
// encodes PNG, Windows ICO, macOS ICNS, and browser-extension icons using only
// Node.js built-in modules (`node:fs/promises`, `node:path`, `node:url`, `node:zlib`).

import fs from 'node:fs/promises'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import zlib from 'node:zlib'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const svgPath = path.join(root, 'public', 'logo.svg')
const outDir = path.join(root, 'build')
const extIconsDir = path.join(root, 'browser-extension', 'icons')
const EXT_ICON_SIZES = [16, 32, 48, 128]
const ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]
const ICNS_TYPES = [
  ['ic07', 128],
  ['ic08', 256],
  ['ic09', 512],
  ['ic10', 1024],
  ['ic11', 32],
  ['ic12', 64],
  ['ic13', 256],
  ['ic14', 512],
]
const RENDER_SIZES = [...new Set([1024, ...ICO_SIZES, ...ICNS_TYPES.map(([, s]) => s)])].sort(
  (a, b) => a - b
)

// --- Minimal SVG parser (gradients + rect/ellipse/circle/line/path) ---------

function parseAttrs(str) {
  const attrs = {}
  const re = /([A-Za-z_:][\w:.-]*)\s*=\s*"([^"]*)"/g
  let m
  while ((m = re.exec(str))) attrs[m[1]] = m[2]
  return attrs
}

function parseColor(hex, opacity = 1) {
  if (!hex || hex === 'none') return null
  const clean = hex.trim().replace(/^#/, '')
  let r, g, b
  if (clean.length === 3) {
    r = parseInt(clean[0] + clean[0], 16)
    g = parseInt(clean[1] + clean[1], 16)
    b = parseInt(clean[2] + clean[2], 16)
  } else {
    r = parseInt(clean.slice(0, 2), 16)
    g = parseInt(clean.slice(2, 4), 16)
    b = parseInt(clean.slice(4, 6), 16)
  }
  return [r, g, b, Math.max(0, Math.min(1, Number(opacity)))]
}

function parsePercentOrNum(val, fallback) {
  if (val === undefined) return fallback
  const s = String(val).trim()
  return s.endsWith('%') ? parseFloat(s) / 100 : parseFloat(s)
}

function parseStops(inner) {
  const stops = []
  const re = /<stop\b([^>]*)\/?>/g
  let m
  while ((m = re.exec(inner))) {
    const a = parseAttrs(m[1])
    const offset = parsePercentOrNum(a.offset, 0)
    const opacity = a['stop-opacity'] !== undefined ? parseFloat(a['stop-opacity']) : 1
    const rgba = parseColor(a['stop-color'] || '#000000', opacity)
    stops.push({ offset, rgba })
  }
  stops.sort((a, b) => a.offset - b.offset)
  return stops
}

function sampleStops(stops, t) {
  const u = Math.max(0, Math.min(1, t))
  if (u <= stops[0].offset) return stops[0].rgba
  for (let i = 1; i < stops.length; i++) {
    if (u <= stops[i].offset) {
      const a = stops[i - 1]
      const b = stops[i]
      const span = b.offset - a.offset || 1
      const f = (u - a.offset) / span
      return [
        a.rgba[0] + (b.rgba[0] - a.rgba[0]) * f,
        a.rgba[1] + (b.rgba[1] - a.rgba[1]) * f,
        a.rgba[2] + (b.rgba[2] - a.rgba[2]) * f,
        a.rgba[3] + (b.rgba[3] - a.rgba[3]) * f,
      ]
    }
  }
  return stops[stops.length - 1].rgba
}

function parseSvg(svg) {
  const svgTag = svg.match(/<svg\b([^>]*)>/)
  const svgAttrs = svgTag ? parseAttrs(svgTag[1]) : {}
  const vb = (svgAttrs.viewBox || '0 0 512 512').trim().split(/[\s,]+/).map(Number)
  const viewBox = { x: vb[0] || 0, y: vb[1] || 0, w: vb[2] || 512, h: vb[3] || 512 }

  const gradients = new Map()
  const gradRe = /<(linearGradient|radialGradient)\b([^>]*)>([\s\S]*?)<\/\1>/g
  let gm
  while ((gm = gradRe.exec(svg))) {
    const kind = gm[1]
    const a = parseAttrs(gm[2])
    const stops = parseStops(gm[3])
    if (kind === 'linearGradient') {
      gradients.set(a.id, {
        kind: 'linear',
        x1: parsePercentOrNum(a.x1, 0),
        y1: parsePercentOrNum(a.y1, 0),
        x2: parsePercentOrNum(a.x2, 1),
        y2: parsePercentOrNum(a.y2, 0),
        stops,
      })
    } else {
      gradients.set(a.id, {
        kind: 'radial',
        cx: parsePercentOrNum(a.cx, 0.5),
        cy: parsePercentOrNum(a.cy, 0.5),
        r: parsePercentOrNum(a.r, 0.5),
        stops,
      })
    }
  }

  const shapes = []
  const body = svg.replace(/<defs>[\s\S]*?<\/defs>/g, '')
  const shapeRe = /<(rect|ellipse|circle|line|path)\b([^>]*)\/?>/g
  let sm
  while ((sm = shapeRe.exec(body))) {
    const tag = sm[1]
    const a = parseAttrs(sm[2])
    shapes.push({ tag, attrs: a })
  }
  return { viewBox, gradients, shapes }
}

function resolvePaint(value, gradients) {
  if (!value || value === 'none') return null
  const url = value.match(/^url\(#([^)]+)\)$/)
  if (url) return { type: 'gradient', gradient: gradients.get(url[1]) }
  const rgba = parseColor(value, 1)
  return rgba ? { type: 'solid', rgba } : null
}

function evalPaint(paint, x, y, bbox) {
  if (!paint) return null
  if (paint.type === 'solid') return paint.rgba
  const g = paint.gradient
  if (!g || !g.stops.length) return null
  const nx = bbox.w > 0 ? (x - bbox.x) / bbox.w : 0
  const ny = bbox.h > 0 ? (y - bbox.y) / bbox.h : 0
  if (g.kind === 'linear') {
    const dx = g.x2 - g.x1
    const dy = g.y2 - g.y1
    const denom = dx * dx + dy * dy || 1
    const t = ((nx - g.x1) * dx + (ny - g.y1) * dy) / denom
    return sampleStops(g.stops, t)
  }
  const dx = nx - g.cx
  const dy = ny - g.cy
  const t = Math.hypot(dx, dy) / (g.r || 1)
  return sampleStops(g.stops, t)
}

// --- Geometry helpers -------------------------------------------------------

function flattenPath(d) {
  const tokens = d.match(/[MLCQZmlcqz]|-?\d*\.?\d+(?:e[-+]?\d+)?/g) || []
  const subpaths = []
  let pts = []
  let cx = 0,
    cy = 0,
    sx = 0,
    sy = 0
  let i = 0
  let cmd = ''
  const num = () => parseFloat(tokens[i++])
  const push = (x, y) => {
    pts.push([x, y])
    cx = x
    cy = y
  }
  while (i < tokens.length) {
    if (/^[A-Za-z]$/.test(tokens[i])) cmd = tokens[i++]
    if (cmd === 'M' || cmd === 'm') {
      if (pts.length) subpaths.push(pts)
      pts = []
      const x = num() + (cmd === 'm' ? cx : 0)
      const y = num() + (cmd === 'm' ? cy : 0)
      sx = x
      sy = y
      push(x, y)
      cmd = cmd === 'm' ? 'l' : 'L'
    } else if (cmd === 'L' || cmd === 'l') {
      const x = num() + (cmd === 'l' ? cx : 0)
      const y = num() + (cmd === 'l' ? cy : 0)
      push(x, y)
    } else if (cmd === 'C' || cmd === 'c') {
      const rel = cmd === 'c'
      const x1 = num() + (rel ? cx : 0),
        y1 = num() + (rel ? cy : 0)
      const x2 = num() + (rel ? cx : 0),
        y2 = num() + (rel ? cy : 0)
      const x3 = num() + (rel ? cx : 0),
        y3 = num() + (rel ? cy : 0)
      const x0 = cx,
        y0 = cy
      const steps = 48
      for (let s = 1; s <= steps; s++) {
        const t = s / steps
        const u = 1 - t
        const x = u * u * u * x0 + 3 * u * u * t * x1 + 3 * u * t * t * x2 + t * t * t * x3
        const y = u * u * u * y0 + 3 * u * u * t * y1 + 3 * u * t * t * y2 + t * t * t * y3
        push(x, y)
      }
    } else if (cmd === 'Q' || cmd === 'q') {
      const rel = cmd === 'q'
      const x1 = num() + (rel ? cx : 0),
        y1 = num() + (rel ? cy : 0)
      const x2 = num() + (rel ? cx : 0),
        y2 = num() + (rel ? cy : 0)
      const x0 = cx,
        y0 = cy
      const steps = 32
      for (let s = 1; s <= steps; s++) {
        const t = s / steps
        const u = 1 - t
        const x = u * u * x0 + 2 * u * t * x1 + t * t * x2
        const y = u * u * y0 + 2 * u * t * y1 + t * t * y2
        push(x, y)
      }
    } else if (cmd === 'Z' || cmd === 'z') {
      if (pts.length) {
        pts.push([sx, sy])
        subpaths.push(pts)
        pts = []
      }
      cx = sx
      cy = sy
    } else {
      i++
    }
  }
  if (pts.length) subpaths.push(pts)
  return subpaths
}

function roundedRectSdf(px, py, x, y, w, h, r) {
  const cx = x + w * 0.5
  const cy = y + h * 0.5
  const hx = w * 0.5 - r
  const hy = h * 0.5 - r
  const qx = Math.abs(px - cx) - hx
  const qy = Math.abs(py - cy) - hy
  return Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - r
}

function ellipseApproxSdf(px, py, cx, cy, rx, ry) {
  const dx = (px - cx) / rx
  const dy = (py - cy) / ry
  const k0 = Math.hypot(dx, dy)
  if (k0 === 0) return -Math.min(rx, ry)
  const k1 = Math.hypot(dx / rx, dy / ry)
  return (k0 * (k0 - 1)) / k1
}

function segmentDistance(px, py, x1, y1, x2, y2) {
  const vx = x2 - x1
  const vy = y2 - y1
  const len2 = vx * vx + vy * vy || 1
  const t = Math.max(0, Math.min(1, ((px - x1) * vx + (py - y1) * vy) / len2))
  return Math.hypot(px - (x1 + vx * t), py - (y1 + vy * t))
}

function pointInPolygons(px, py, polygons) {
  let inside = false
  for (const poly of polygons) {
    for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
      const xi = poly[i][0],
        yi = poly[i][1]
      const xj = poly[j][0],
        yj = poly[j][1]
      if (yi > py !== yj > py && px < ((xj - xi) * (py - yi)) / (yj - yi) + xi) {
        inside = !inside
      }
    }
  }
  return inside
}

function compileShape(shape, gradients) {
  const a = shape.attrs
  const fill = resolvePaint(a.fill, gradients)
  const stroke = resolvePaint(a.stroke, gradients)
  const strokeWidth = parseFloat(a['stroke-width'] || '0')
  const halfStroke = strokeWidth * 0.5

  if (shape.tag === 'rect') {
    const x = parseFloat(a.x || '0'),
      y = parseFloat(a.y || '0')
    const w = parseFloat(a.width || '0'),
      h = parseFloat(a.height || '0')
    const r = parseFloat(a.rx || a.ry || '0')
    const bbox = { x, y, w, h }
    return {
      bbox,
      bounds: [x - halfStroke - 2, y - halfStroke - 2, x + w + halfStroke + 2, y + h + halfStroke + 2],
      fill,
      stroke,
      halfStroke,
      sampleFill: (px, py) => roundedRectSdf(px, py, x, y, w, h, r) <= 0,
      sampleStroke: (px, py) => Math.abs(roundedRectSdf(px, py, x, y, w, h, r)) <= halfStroke,
    }
  }

  if (shape.tag === 'ellipse' || shape.tag === 'circle') {
    const cx = parseFloat(a.cx || '0'),
      cy = parseFloat(a.cy || '0')
    const rx = parseFloat(shape.tag === 'circle' ? a.r : a.rx)
    const ry = parseFloat(shape.tag === 'circle' ? a.r : a.ry)
    const bbox = { x: cx - rx, y: cy - ry, w: rx * 2, h: ry * 2 }
    return {
      bbox,
      bounds: [cx - rx - halfStroke - 2, cy - ry - halfStroke - 2, cx + rx + halfStroke + 2, cy + ry + halfStroke + 2],
      fill,
      stroke,
      halfStroke,
      sampleFill: (px, py) => {
        const dx = (px - cx) / rx
        const dy = (py - cy) / ry
        return dx * dx + dy * dy <= 1
      },
      sampleStroke: (px, py) => Math.abs(ellipseApproxSdf(px, py, cx, cy, rx, ry)) <= halfStroke,
    }
  }

  if (shape.tag === 'line') {
    const x1 = parseFloat(a.x1 || '0'),
      y1 = parseFloat(a.y1 || '0')
    const x2 = parseFloat(a.x2 || '0'),
      y2 = parseFloat(a.y2 || '0')
    const minX = Math.min(x1, x2),
      minY = Math.min(y1, y2)
    const maxX = Math.max(x1, x2),
      maxY = Math.max(y1, y2)
    const bbox = { x: minX, y: minY, w: maxX - minX, h: maxY - minY }
    return {
      bbox,
      bounds: [minX - halfStroke - 2, minY - halfStroke - 2, maxX + halfStroke + 2, maxY + halfStroke + 2],
      fill: null,
      stroke,
      halfStroke,
      sampleFill: () => false,
      sampleStroke: (px, py) => segmentDistance(px, py, x1, y1, x2, y2) <= halfStroke,
    }
  }

  // <path>
  const polygons = flattenPath(a.d || '')
  let minX = Infinity,
    minY = Infinity,
    maxX = -Infinity,
    maxY = -Infinity
  for (const poly of polygons) {
    for (const [x, y] of poly) {
      if (x < minX) minX = x
      if (y < minY) minY = y
      if (x > maxX) maxX = x
      if (y > maxY) maxY = y
    }
  }
  const bbox = { x: minX, y: minY, w: maxX - minX, h: maxY - minY }
  return {
    bbox,
    bounds: [minX - halfStroke - 2, minY - halfStroke - 2, maxX + halfStroke + 2, maxY + halfStroke + 2],
    fill,
    stroke,
    halfStroke,
    sampleFill: (px, py) => pointInPolygons(px, py, polygons),
    sampleStroke: () => false,
  }
}

// --- Software rasterizer with 4x4 supersampling -----------------------------

function blendPixel(buf, idx, sr, sg, sb, sa) {
  if (sa <= 0) return
  const dr = buf[idx]
  const dg = buf[idx + 1]
  const db = buf[idx + 2]
  const da = buf[idx + 3] / 255
  const outA = sa + da * (1 - sa)
  if (outA <= 0) return
  buf[idx] = Math.round((sr * sa + dr * da * (1 - sa)) / outA)
  buf[idx + 1] = Math.round((sg * sa + dg * da * (1 - sa)) / outA)
  buf[idx + 2] = Math.round((sb * sa + db * da * (1 - sa)) / outA)
  buf[idx + 3] = Math.round(outA * 255)
}

function renderRgba(parsed, size) {
  const buf = new Uint8Array(size * size * 4)
  const compiled = parsed.shapes.map((s) => compileShape(s, parsed.gradients))
  const scaleX = parsed.viewBox.w / size
  const scaleY = parsed.viewBox.h / size
  const ss = size <= 128 ? 4 : 2
  const invSamples = 1 / (ss * ss)
  const offsets = []
  for (let sy = 0; sy < ss; sy++) {
    for (let sx = 0; sx < ss; sx++) {
      offsets.push([(sx + 0.5) / ss, (sy + 0.5) / ss])
    }
  }

  for (const shape of compiled) {
    const x0 = Math.max(0, Math.floor((shape.bounds[0] - parsed.viewBox.x) / scaleX))
    const y0 = Math.max(0, Math.floor((shape.bounds[1] - parsed.viewBox.y) / scaleY))
    const x1 = Math.min(size - 1, Math.ceil((shape.bounds[2] - parsed.viewBox.x) / scaleX))
    const y1 = Math.min(size - 1, Math.ceil((shape.bounds[3] - parsed.viewBox.y) / scaleY))

    for (let py = y0; py <= y1; py++) {
      const cy = parsed.viewBox.y + (py + 0.5) * scaleY
      for (let px = x0; px <= x1; px++) {
        const cx = parsed.viewBox.x + (px + 0.5) * scaleX
        const idx = (py * size + px) * 4

        if (shape.fill) {
          let hits = 0
          for (let k = 0; k < offsets.length; k++) {
            const sx = parsed.viewBox.x + (px + offsets[k][0]) * scaleX
            const sy = parsed.viewBox.y + (py + offsets[k][1]) * scaleY
            if (shape.sampleFill(sx, sy)) hits++
          }
          if (hits > 0) {
            const c = evalPaint(shape.fill, cx, cy, shape.bbox)
            if (c) blendPixel(buf, idx, c[0], c[1], c[2], c[3] * hits * invSamples)
          }
        }

        if (shape.stroke && shape.halfStroke > 0) {
          let hits = 0
          for (let k = 0; k < offsets.length; k++) {
            const sx = parsed.viewBox.x + (px + offsets[k][0]) * scaleX
            const sy = parsed.viewBox.y + (py + offsets[k][1]) * scaleY
            if (shape.sampleStroke(sx, sy)) hits++
          }
          if (hits > 0) {
            const c = evalPaint(shape.stroke, cx, cy, shape.bbox)
            if (c) blendPixel(buf, idx, c[0], c[1], c[2], c[3] * hits * invSamples)
          }
        }
      }
    }
  }
  return buf
}

// --- Pure Node PNG / ICO / ICNS encoders ------------------------------------

const CRC_TABLE = new Uint32Array(256)
for (let n = 0; n < 256; n++) {
  let c = n
  for (let k = 0; k < 8; k++) c = (c & 1) ? 0xedb88320 ^ (c >>> 1) : c >>> 1
  CRC_TABLE[n] = c >>> 0
}

function crc32(buf) {
  let c = 0xffffffff
  for (let i = 0; i < buf.length; i++) c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8)
  return (c ^ 0xffffffff) >>> 0
}

function pngChunk(type, data) {
  const out = Buffer.alloc(12 + data.length)
  out.writeUInt32BE(data.length, 0)
  out.write(type, 4, 4, 'ascii')
  data.copy(out, 8)
  out.writeUInt32BE(crc32(out.subarray(4, 8 + data.length)), 8 + data.length)
  return out
}

function encodePng(rgba, width, height) {
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])
  const ihdr = Buffer.alloc(13)
  ihdr.writeUInt32BE(width, 0)
  ihdr.writeUInt32BE(height, 4)
  ihdr[8] = 8 // bit depth
  ihdr[9] = 6 // RGBA
  ihdr[10] = 0
  ihdr[11] = 0
  ihdr[12] = 0

  const stride = width * 4
  const raw = Buffer.alloc((stride + 1) * height)
  for (let y = 0; y < height; y++) {
    raw[y * (stride + 1)] = 0 // filter: None
    Buffer.from(rgba.buffer, rgba.byteOffset + y * stride, stride).copy(raw, y * (stride + 1) + 1)
  }
  const idat = zlib.deflateSync(raw, { level: 9 })
  return Buffer.concat([sig, pngChunk('IHDR', ihdr), pngChunk('IDAT', idat), pngChunk('IEND', Buffer.alloc(0))])
}

function buildIco(pngBySize) {
  const images = ICO_SIZES.map((size) => ({ size, buf: pngBySize.get(size) }))
  const header = Buffer.alloc(6)
  header.writeUInt16LE(0, 0)
  header.writeUInt16LE(1, 2)
  header.writeUInt16LE(images.length, 4)

  const dir = Buffer.alloc(16 * images.length)
  let offset = header.length + dir.length
  images.forEach((img, i) => {
    const o = i * 16
    const dim = img.size >= 256 ? 0 : img.size
    dir.writeUInt8(dim, o)
    dir.writeUInt8(dim, o + 1)
    dir.writeUInt8(0, o + 2)
    dir.writeUInt8(0, o + 3)
    dir.writeUInt16LE(1, o + 4)
    dir.writeUInt16LE(32, o + 6)
    dir.writeUInt32LE(img.buf.length, o + 8)
    dir.writeUInt32LE(offset, o + 12)
    offset += img.buf.length
  })

  return Buffer.concat([header, dir, ...images.map((i) => i.buf)])
}

function buildIcns(pngBySize) {
  const parts = []
  for (const [type, size] of ICNS_TYPES) {
    const data = pngBySize.get(size)
    const head = Buffer.alloc(8)
    head.write(type, 0, 4, 'ascii')
    head.writeUInt32BE(data.length + 8, 4)
    parts.push(head, data)
  }
  const body = Buffer.concat(parts)
  const fileHeader = Buffer.alloc(8)
  fileHeader.write('icns', 0, 4, 'ascii')
  fileHeader.writeUInt32BE(body.length + 8, 4)
  return Buffer.concat([fileHeader, body])
}

// --- Main -------------------------------------------------------------------

async function main() {
  const svg = await fs.readFile(svgPath, 'utf-8')
  const parsed = parseSvg(svg)
  await fs.mkdir(outDir, { recursive: true })

  console.log(`Rendering ${RENDER_SIZES.length} sizes from ${path.relative(root, svgPath)} (pure Node.js, zero dependencies) ...`)
  const pngBySize = new Map()
  for (const size of RENDER_SIZES) {
    const rgba = renderRgba(parsed, size)
    pngBySize.set(size, encodePng(rgba, size, size))
  }

  await fs.writeFile(path.join(outDir, 'icon.png'), pngBySize.get(1024))
  await fs.writeFile(path.join(outDir, 'icon.ico'), buildIco(pngBySize))
  await fs.writeFile(path.join(outDir, 'icon.icns'), buildIcns(pngBySize))

  await fs.mkdir(extIconsDir, { recursive: true })
  for (const size of EXT_ICON_SIZES) {
    await fs.writeFile(path.join(extIconsDir, `${size}.png`), pngBySize.get(size))
  }

  console.log(
    'Wrote build/icon.png (1024x1024), build/icon.ico, build/icon.icns, and browser-extension/icons/{16,32,48,128}.png'
  )
}

main().catch((err) => {
  console.error(err)
  process.exit(1)
})
