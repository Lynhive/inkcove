import { readdir, readFile, mkdir, writeFile } from 'node:fs/promises'
import { zipSync } from 'fflate'
import path from 'node:path'
const outputRoot = process.env.INKCOVE_CLIPPER_OUTPUT_DIR || '.'
const files = {}
async function collect(root, relative = '') {
  for (const entry of await readdir(`${root}/${relative}`, { withFileTypes: true })) {
    const name = relative + entry.name
    if (entry.isDirectory()) await collect(root, `${name}/`)
    else files[name] = new Uint8Array(await readFile(`${root}/${name}`))
  }
}
await collect(path.join(outputRoot, 'dist'))
for (const name of ['README.md', 'README.en.md']) {
  const readme = await readFile(name, 'utf8')
  const packaged = readme.replaceAll('](../', '](https://github.com/Lynhive/inkcove/blob/main/')
  files[name] = new TextEncoder().encode(packaged)
}
const { version } = JSON.parse(await readFile('package.json', 'utf8'))
const artifacts = path.join(outputRoot, 'artifacts')
await mkdir(artifacts, { recursive: true })
for (const browser of ['chrome', 'edge'])
  await writeFile(
    path.join(artifacts, `inkcove-web-clipper-${browser}-${version}.zip`),
    zipSync(files, { level: 9 })
  )
console.log(`扩展安装包 ZIP 目录 ${path.resolve(artifacts)}`)
