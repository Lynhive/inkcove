const ALLOWED_MIMES = new Set([
  'image/png',
  'image/jpeg',
  'image/webp',
  'image/gif',
  'image/avif',
])

/**
 * 识别真实图片 MIME 类型：兼容部分站点返回的非标准类型（如 `image/jpg`、`image/wxpic`
 * 或 `application/octet-stream`），必要时通过文件头魔数兜底识别。
 */
export function detectImageMime(headerContentType: string | null | undefined, head: Uint8Array): string | null {
  const raw = (headerContentType || '').split(';')[0].trim().toLowerCase()
  const normalized = raw === 'image/jpg' || raw === 'image/pjpeg' ? 'image/jpeg' : raw
  if (ALLOWED_MIMES.has(normalized)) return normalized

  if (
    head.length >= 8 &&
    head[0] === 0x89 &&
    head[1] === 0x50 &&
    head[2] === 0x4e &&
    head[3] === 0x47 &&
    head[4] === 0x0d &&
    head[5] === 0x0a &&
    head[6] === 0x1a &&
    head[7] === 0x0a
  ) {
    return 'image/png'
  }
  if (head.length >= 3 && head[0] === 0xff && head[1] === 0xd8 && head[2] === 0xff) {
    return 'image/jpeg'
  }
  if (
    head.length >= 6 &&
    head[0] === 0x47 &&
    head[1] === 0x49 &&
    head[2] === 0x46 &&
    head[3] === 0x38 &&
    (head[4] === 0x37 || head[4] === 0x39) &&
    head[5] === 0x61
  ) {
    return 'image/gif'
  }
  if (
    head.length >= 12 &&
    head[0] === 0x52 &&
    head[1] === 0x49 &&
    head[2] === 0x46 &&
    head[3] === 0x46 &&
    head[8] === 0x57 &&
    head[9] === 0x45 &&
    head[10] === 0x42 &&
    head[11] === 0x50
  ) {
    return 'image/webp'
  }
  if (
    head.length >= 12 &&
    head[4] === 0x66 &&
    head[5] === 0x74 &&
    head[6] === 0x79 &&
    head[7] === 0x70 &&
    head[8] === 0x61 &&
    head[9] === 0x76 &&
    head[10] === 0x69 &&
    (head[11] === 0x66 || head[11] === 0x73)
  ) {
    return 'image/avif'
  }
  return null
}

export const IMAGE_MIME_EXT: Record<string, string> = {
  'image/png': 'png',
  'image/jpeg': 'jpg',
  'image/gif': 'gif',
  'image/webp': 'webp',
  'image/avif': 'avif',
}
