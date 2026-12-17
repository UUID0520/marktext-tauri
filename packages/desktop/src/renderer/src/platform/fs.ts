import { invoke } from '@tauri-apps/api/core'
import { invokeChannel } from './ipc'
import {
  MARKDOWN_INCLUSIONS,
  hasMarkdownExtension,
  isChildOfDirectory,
  isSamePathSync
} from './path'
import { getNonTauriWindow, isTauriRuntime } from './runtime'

const getTestFileUtils = (): Partial<FileUtilsAPI> | undefined => {
  const testWin = getNonTauriWindow()
  if (!testWin) return undefined
  const bridge = testWin.__MT_TEST_PLATFORM__?.fileUtils as Partial<FileUtilsAPI> | undefined
  return bridge ?? testWin.fileUtils
}

export const fileUtils: FileUtilsAPI = {
  isFile: (p: string) => {
    const mock = getTestFileUtils()?.isFile
    if (mock) return mock(p)
    return invokeChannel('mt::fs::is-file', p)
  },
  isDirectory: (p: string) => {
    const mock = getTestFileUtils()?.isDirectory
    if (mock) return mock(p)
    return invokeChannel('mt::fs::is-directory', p)
  },
  emptyDir: (p: string) => {
    const mock = getTestFileUtils()?.emptyDir
    if (mock) return mock(p)
    return invokeChannel('mt::fs::empty-dir', p)
  },
  copy: (src: string, dest: string) => {
    const mock = getTestFileUtils()?.copy
    if (mock) return mock(src, dest)
    return invokeChannel('mt::fs::copy', src, dest)
  },
  copyWithContentHash: (src: string, outputDir: string) => {
    const mock = getTestFileUtils()?.copyWithContentHash
    if (mock) return mock(src, outputDir)
    return invokeChannel('mt::fs::copy-with-content-hash', src, outputDir)
  },
  ensureDir: (p: string) => {
    const mock = getTestFileUtils()?.ensureDir
    if (mock) return mock(p)
    return invokeChannel('mt::fs::ensure-dir', p)
  },
  outputFile: async(p: string, data: string | Uint8Array): Promise<void> => {
    const mock = getTestFileUtils()?.outputFile
    if (mock) return mock(p, data)
    if (isTauriRuntime() && data instanceof Uint8Array) {
      await invoke<void>('mt_write_file_bytes', data, {
        headers: {
          'x-mt-path': encodeURIComponent(p),
          'x-mt-ensure-dir': '1'
        }
      })
      return
    }
    await invokeChannel('mt::fs::output-file', p, data)
  },
  move: (src: string, dest: string) => {
    const mock = getTestFileUtils()?.move
    if (mock) return mock(src, dest)
    return invokeChannel('mt::fs::move', src, dest)
  },
  stat: (p: string) => {
    const mock = getTestFileUtils()?.stat
    if (mock) return mock(p)
    return invokeChannel('mt::fs::stat', p)
  },
  writeFile: async(p: string, data: string | Uint8Array): Promise<void> => {
    const mock = getTestFileUtils()?.writeFile
    if (mock) return mock(p, data)
    if (isTauriRuntime() && data instanceof Uint8Array) {
      await invoke<void>('mt_write_file_bytes', data, {
        headers: {
          'x-mt-path': encodeURIComponent(p),
          'x-mt-ensure-dir': '0'
        }
      })
      return
    }
    await invokeChannel('mt::fs::write-file', p, data)
  },
  readFile: async(p: string, encoding?: string): Promise<string | Uint8Array> => {
    const mock = getTestFileUtils()?.readFile
    if (mock) return mock(p, encoding)
    if (isTauriRuntime() && encoding === undefined) {
      const buf = await invoke<ArrayBuffer>('mt_read_file_bytes', { path: p })
      return new Uint8Array(buf)
    }
    return invokeChannel('mt::fs::read-file', p, encoding)
  },
  pathExists: (p: string) => {
    const mock = getTestFileUtils()?.pathExists
    if (mock) return mock(p)
    return invokeChannel('mt::fs::path-exists', p)
  },
  unlink: (p: string) => {
    const mock = getTestFileUtils()?.unlink
    if (mock) return mock(p)
    return invokeChannel('mt::fs::unlink', p)
  },
  readdir: (p: string) => {
    const mock = getTestFileUtils()?.readdir
    if (mock) return mock(p)
    return invokeChannel('mt::fs::readdir', p)
  },
  isExecutable: (p: string) => {
    const mock = getTestFileUtils()?.isExecutable
    if (mock) return mock(p)
    return invokeChannel('mt::fs::is-executable', p)
  },
  isChildOfDirectory,
  hasMarkdownExtension,
  isSamePathSync,
  isImageFile: (p: string) => {
    const mock = getTestFileUtils()?.isImageFile
    if (mock) return mock(p)
    return invokeChannel('mt::paths::is-image', p)
  },
  MARKDOWN_INCLUSIONS
}
