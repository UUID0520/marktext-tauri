import { invoke } from '@tauri-apps/api/core'
import type { ClipboardImageWriteOptions, PlantumlFetchResult } from '@shared/types/ipc'
import { assetUrlToFileUrl } from './assets'
import { invokeChannel, parseBinaryMimeResponse } from './ipc'
import { getNonTauriWindow, isTauriRuntime } from './runtime'

const getTestClipboard = (): Partial<DesktopClipboardAPI> | undefined => {
  const testWin = getNonTauriWindow()
  if (!testWin) return undefined
  const bridge = testWin.__MT_TEST_PLATFORM__?.clipboard as
    | Partial<DesktopClipboardAPI>
    | undefined
  return bridge ?? testWin.desktop?.clipboard
}

export const clipboardAPI: DesktopClipboardAPI = {
  writeText: (text: string) => {
    const mock = getTestClipboard()?.writeText
    if (mock) return mock(text)
    return invokeChannel('mt::clipboard::write-text', text)
  },
  readText: () => {
    const mock = getTestClipboard()?.readText
    if (mock) return mock()
    return invokeChannel('mt::clipboard::read-text')
  },
  readHtml: () => {
    const mock = getTestClipboard()?.readHtml
    if (mock) return mock()
    return invokeChannel('mt::clipboard::read-html')
  },
  readImage: async(): Promise<Uint8Array | null> => {
    const mock = getTestClipboard()?.readImage
    if (mock) return mock()
    if (!isTauriRuntime()) return null
    try {
      const buf = await invoke<ArrayBuffer>('mt_clipboard_read_image')
      const bytes = new Uint8Array(buf)
      return bytes.byteLength > 0 ? bytes : null
    } catch {
      return null
    }
  },
  guessFilePath: () => {
    const mock = getTestClipboard()?.guessFilePath
    if (mock) return mock()
    return invokeChannel('mt::clipboard::guess-file-path')
  },
  writeImage: (png: Uint8Array, options?: ClipboardImageWriteOptions): Promise<boolean> => {
    const mock = getTestClipboard()?.writeImage
    if (mock) return mock(png, options)
    if (!isTauriRuntime()) {
      return invokeChannel('mt::clipboard::write-image', png, options)
    }
    return invoke<boolean>('mt_clipboard_write_image', png, {
      headers: { 'x-mt-options': encodeURIComponent(JSON.stringify(options ?? {})) }
    })
  },
  beginImageCopy: (marker?: string) => {
    const mock = getTestClipboard()?.beginImageCopy
    if (mock) return mock(marker)
    return invokeChannel('mt::clipboard::begin-image-copy', marker)
  },
  cancelImageCopy: (ticket: number) => {
    const mock = getTestClipboard()?.cancelImageCopy
    if (mock) return mock(ticket)
    return invokeChannel('mt::clipboard::cancel-image-copy', ticket)
  },
  readImageSource: async(src: string): Promise<PlantumlFetchResult> => {
    const mock = getTestClipboard()?.readImageSource
    if (mock) return mock(src)
    if (!isTauriRuntime()) {
      return invokeChannel('mt::clipboard::read-image-source', src)
    }
    try {
      const raw = await invoke<ArrayBuffer>('mt_read_image_source', {
        src: assetUrlToFileUrl(src)
      })
      return parseBinaryMimeResponse(raw)
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) }
    }
  }
}
