import { build } from 'esbuild'
import { mkdir, copyFile, readdir, readFile, writeFile, stat, rm } from 'node:fs/promises'
import path from 'node:path'
const outputRoot = process.env.INKCOVE_CLIPPER_OUTPUT_DIR
const dist = path.join(outputRoot || '.', 'dist')
if (outputRoot) {
  // A release build writes into a fresh directory and preserves earlier packages.
  await mkdir(outputRoot, { recursive: true })
  await mkdir(dist)
} else {
  await rm(dist, { recursive: true, force: true })
  await mkdir(dist)
}
await build({
  entryPoints: ['src/background.ts', 'src/popup.ts', 'src/options.ts', 'src/print.ts'],
  outdir: dist,
  bundle: true,
  format: 'esm',
  target: 'chrome125',
  minify: true,
})
await build({
  entryPoints: ['src/extract.ts'],
  outfile: path.join(dist, 'extract.js'),
  bundle: true,
  format: 'iife',
  target: 'chrome125',
  minify: true,
})
await copyFile('manifest.json', path.join(dist, 'manifest.json'))
await copyFile('../LICENSE', path.join(dist, 'LICENSE'))
for (const file of await readdir('public')) await copyFile(`public/${file}`, path.join(dist, file))
for (const locale of await readdir('_locales')) {
  const localeDir = path.join(dist, '_locales', locale)
  await mkdir(localeDir, { recursive: true })
  await copyFile(`_locales/${locale}/messages.json`, path.join(localeDir, 'messages.json'))
}
await mkdir(path.join(dist, 'icons'), { recursive: true })
for (const size of [16, 32, 48, 128]) await copyFile(`icons/${size}.png`, path.join(dist, 'icons', `${size}.png`))
const seen = new Set()
const notices = []
async function license(name, from = process.cwd()) {
  let dir
  let current = from
  while (true) {
    const candidate = path.join(current, 'node_modules', name)
    if (await stat(path.join(candidate, 'package.json')).catch(() => false)) {
      dir = candidate
      break
    }
    const next = path.dirname(current)
    if (next === current) throw new Error(`缺少依赖 ${name}`)
    current = next
  }
  const pkg = JSON.parse(await readFile(path.join(dir, 'package.json'), 'utf8'))
  const key = `${pkg.name}@${pkg.version}`
  if (seen.has(key)) return
  seen.add(key)
  const output = path.join(dist, 'licenses', key.replaceAll('/', '__'))
  await mkdir(output, { recursive: true })
  const names = (await readdir(dir)).filter(name => /^(licen[cs]e|copying|notice)/i.test(name))
  for (const file of names)
    if ((await stat(path.join(dir, file))).isFile())
      await copyFile(path.join(dir, file), path.join(output, file))
  notices.push({ name: pkg.name, version: pkg.version, license: pkg.license, files: names })
  for (const child of Object.keys(pkg.dependencies || {})) await license(child, dir)
}
for (const name of Object.keys(JSON.parse(await readFile('package.json', 'utf8')).dependencies))
  await license(name)
await writeFile(path.join(dist, 'licenses', 'index.json'), JSON.stringify(notices, null, 2))
console.log(`Chrome / Edge 扩展目录 ${path.resolve(dist)}`)
