// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'

const html = readFileSync(resolve('public/popup.html'), 'utf8')
const detectedOrigins = ['https://images.example/*', 'https://cdn.example/*']
const popupMocks = vi.hoisted(() => ({
  rpc: vi.fn(),
  native: vi.fn(),
  directoryTree: vi.fn(),
}))

vi.mock('../src/ui', () => ({
  rpc: popupMocks.rpc,
  native: popupMocks.native,
  directoryTree: popupMocks.directoryTree,
  element: (tag: string, text?: string, className?: string) => {
    const node = document.createElement(tag)
    if (text) node.textContent = text
    if (className) node.className = className
    return node
  },
}))

let permissionRequest: ReturnType<typeof vi.fn>

function saveRequests() {
  return popupMocks.rpc.mock.calls
    .map(([message]) => message as { type?: string; request?: Record<string, unknown> })
    .filter(message => message.type === 'save')
}

async function mountPopup() {
  await import('../src/popup')
  await vi.waitFor(() =>
    expect(document.querySelector<HTMLButtonElement>('#inbox')?.disabled).toBe(false)
  )
}

beforeEach(() => {
  vi.resetModules()
  document.documentElement.innerHTML = html
  popupMocks.rpc.mockReset().mockImplementation(async ({ type }: { type: string }) =>
    type === 'jobs' ? [] : {}
  )
  popupMocks.native.mockReset().mockResolvedValue({
    name: 'Workspace',
    workspace: 'workspace-token',
    libraries: [],
    defaults: { directory: 'Knowledge/Clips' },
  })
  popupMocks.directoryTree.mockReset()

  permissionRequest = vi.fn().mockResolvedValue(true)
  vi.stubGlobal('setInterval', vi.fn())
  vi.stubGlobal('chrome', {
    storage: {
      local: {
        get: vi.fn(async () => ({ format: 'markdown' })),
        set: vi.fn(async () => undefined),
      },
    },
    tabs: {
      query: vi.fn(async () => [
        { id: 42, url: 'https://article.example/story', title: 'Example article' },
      ]),
    },
    scripting: {
      executeScript: vi.fn(async () => [
        { result: { selection: true, origins: detectedOrigins } },
      ]),
    },
    permissions: { request: permissionRequest },
    runtime: { openOptionsPage: vi.fn() },
  })
})

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('waits for approval and requests only the detected image origins', async () => {
  let resolvePermission!: (granted: boolean) => void
  permissionRequest.mockReturnValueOnce(
    new Promise<boolean>(resolve => {
      resolvePermission = resolve
    })
  )
  await mountPopup()

  document.querySelector<HTMLButtonElement>('#inbox')!.click()
  await vi.waitFor(() => expect(permissionRequest).toHaveBeenCalledTimes(1))

  expect(permissionRequest).toHaveBeenCalledWith({ origins: detectedOrigins })
  expect(saveRequests()).toHaveLength(0)

  resolvePermission(true)
  await vi.waitFor(() => expect(saveRequests()).toHaveLength(1))
  expect(saveRequests()[0].request?.downloadImages).toBe(true)
})

it('saves with image downloads disabled when origin permission is denied', async () => {
  permissionRequest.mockResolvedValue(false)
  await mountPopup()

  document.querySelector<HTMLButtonElement>('#inbox')!.click()
  await vi.waitFor(() => expect(saveRequests()).toHaveLength(1))

  expect(permissionRequest).toHaveBeenCalledWith({ origins: detectedOrigins })
  expect(saveRequests()[0].request?.downloadImages).toBe(false)
})

it('does not ask for image origins when offline images are unchecked', async () => {
  await mountPopup()
  document.querySelector<HTMLInputElement>('#images')!.checked = false

  document.querySelector<HTMLButtonElement>('#inbox')!.click()
  await vi.waitFor(() => expect(saveRequests()).toHaveLength(1))

  expect(permissionRequest).not.toHaveBeenCalled()
  expect(saveRequests()[0].request?.downloadImages).toBe(false)
})

it('aborts PDF saving when debugger permission is denied', async () => {
  permissionRequest.mockResolvedValue(false)
  await mountPopup()
  const format = document.querySelector<HTMLSelectElement>('#format')!
  format.value = 'pdf'
  format.dispatchEvent(new Event('change'))

  document.querySelector<HTMLButtonElement>('#inbox')!.click()
  await vi.waitFor(() =>
    expect(document.querySelector('#message')?.textContent).toContain('PDF 需要调试权限')
  )

  expect(permissionRequest).toHaveBeenCalledWith({ permissions: ['debugger'] })
  expect(saveRequests()).toHaveLength(0)
})

it('saves screenshots without requesting image origins', async () => {
  await mountPopup()
  vi.spyOn(window, 'close').mockImplementation(() => undefined)
  const mode = document.querySelector<HTMLSelectElement>('#mode')!
  mode.value = 'screenshot'
  mode.dispatchEvent(new Event('change'))

  document.querySelector<HTMLButtonElement>('#inbox')!.click()
  await vi.waitFor(() => expect(saveRequests()).toHaveLength(1))

  expect(permissionRequest).not.toHaveBeenCalled()
  expect(saveRequests()[0].request?.mode).toBe('screenshot')
})
