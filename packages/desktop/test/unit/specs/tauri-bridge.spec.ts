import { afterEach, describe, expect, it, vi } from 'vitest'
import log from '@/platform/logger'
import {
  assetUrlToFileUrl,
  fileUrlToAssetUrl,
  installAssetHook,
  rewriteHtmlAssetUrls
} from '@/platform/assets'
import { parseBinaryMimeResponse } from '@/platform/ipc'
import { isSamePathSync } from '@/platform/path'
import { isTauriRuntime } from '@/platform/runtime'

afterEach(() => {
  log.transports.console.level = 'info'
  Reflect.deleteProperty(window, '__TAURI_INTERNALS__')
  vi.restoreAllMocks()
})

describe('isTauriRuntime', () => {
  it('returns false cleanly in non-Tauri jsdom', () => {
    expect(isTauriRuntime()).toBe(false)
    expect('desktop' in window).toBe(false)
  })
})

describe('platform/logger', () => {
  it('forwards error, warn and info to console methods', () => {
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {})
    const infoSpy = vi.spyOn(console, 'info').mockImplementation(() => {})

    log.error('err-msg', 1)
    log.warn('warn-msg', 2)
    log.info('info-msg', 3)

    expect(errorSpy).toHaveBeenCalledWith('err-msg', 1)
    expect(warnSpy).toHaveBeenCalledWith('warn-msg', 2)
    expect(infoSpy).toHaveBeenCalledWith('info-msg', 3)
  })

  it('prefixes messages with the scope label', () => {
    const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {})
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    const scoped = log.scope('editor')

    scoped.warn('warn-detail')
    scoped.error('error-detail')

    expect(warnSpy).toHaveBeenCalledWith('[editor]', 'warn-detail')
    expect(errorSpy).toHaveBeenCalledWith('[editor]', 'error-detail')
  })

  it('keeps working when log.error is detached from logger', () => {
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    const err = log.error

    err('detached-failure', { code: 500 })

    expect(errorSpy).toHaveBeenCalledWith('detached-failure', { code: 500 })
  })

  it('handles Error and circular payloads safely outside Tauri', () => {
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    const boom = new Error('boom')
    const circular: Record<string, unknown> = { label: 'loop' }
    circular.self = circular

    expect(() => log.error(boom, circular)).not.toThrow()
    expect(errorSpy).toHaveBeenCalledWith(boom, circular)
  })

  it('serializes Error and unserializable args safely when forwarding to Tauri', () => {
    vi.spyOn(console, 'error').mockImplementation(() => {})
    vi.spyOn(console, 'info').mockImplementation(() => {})
    const invoke = vi.fn(async() => undefined)
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      configurable: true,
      value: { invoke }
    })

    const boom = new Error('broken')
    const circular: Record<string, unknown> = {}
    circular.self = circular

    log.error(boom, circular)
    log.info('ignored-by-backend')

    expect(invoke).toHaveBeenCalledTimes(1)
    expect(invoke).toHaveBeenCalledWith(
      'mt_send',
      {
        channel: 'mt::log',
        args: [
          'error',
          { name: 'Error', message: 'broken', stack: boom.stack },
          '[object Object]'
        ]
      },
      undefined
    )
  })
})

describe('platform/assets', () => {
  it('converts mtasset URLs back to percent-encoded file URLs cleanly', () => {
    expect(
      assetUrlToFileUrl('http://mtasset.localhost/file?path=C%3A%2FUsers%2Fa%20b%2Fimg.png')
    ).toBe('file:///C:/Users/a%20b/img.png')
    expect(
      assetUrlToFileUrl('http://mtasset.localhost/file?path=C%3A%5Cnotes%5Cpic%231%3Fv%3D2%25.png')
    ).toBe('file:///C:/notes/pic%231%3Fv=2%25.png')
    expect(
      assetUrlToFileUrl('mtasset://localhost/file?path=%2Ftmp%2Fmy%20pic.png')
    ).toBe('file:///tmp/my%20pic.png')
    expect(
      assetUrlToFileUrl('http://mtasset.localhost/file?path=%2F%2Fserver%2Fshare%2Fimg.png')
    ).toBe('file://server/share/img.png')
    expect(assetUrlToFileUrl('http://mtasset.localhost/file')).toBe('http://mtasset.localhost/file')
    expect(assetUrlToFileUrl('https://example.com/a.png')).toBe('https://example.com/a.png')
  })

  it('converts file URLs to the fallback mtasset origin outside Tauri', () => {
    expect(fileUrlToAssetUrl('file:///C:/notes/a%20b.png')).toBe(
      'http://mtasset.localhost/file?path=C%3A%2Fnotes%2Fa%20b.png'
    )
    expect(fileUrlToAssetUrl('file:///tmp/a.png')).toBe(
      'http://mtasset.localhost/file?path=%2Ftmp%2Fa.png'
    )
  })

  it('rewrites file:// image sources synchronously for print/export HTML', () => {
    const html = '<p><img src="file:///C:/notes/a%20b.png" alt="pic"><img src="https://example.com/x.png"></p>'
    const rewritten = rewriteHtmlAssetUrls(html)
    expect(rewritten).toContain('http://mtasset.localhost/file?path=C%3A%2Fnotes%2Fa%20b.png')
    expect(rewritten).toContain('https://example.com/x.png')
  })

  it('does not patch HTMLImageElement when installAssetHook runs outside Tauri', () => {
    const srcDescriptor = Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, 'src')
    const origSetAttribute = HTMLImageElement.prototype.setAttribute

    expect(() => installAssetHook()).not.toThrow()
    expect(Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, 'src')).toEqual(srcDescriptor)
    expect(HTMLImageElement.prototype.setAttribute).toBe(origSetAttribute)
  })
})

describe('platform/ipc binary response framing', () => {
  it('parses NUL-delimited mime + raw bytes payloads', () => {
    const mime = new TextEncoder().encode('image/png')
    const body = new Uint8Array([0x89, 0x50, 0x4e, 0x47])
    const combined = new Uint8Array(mime.length + 1 + body.length)
    combined.set(mime, 0)
    combined[mime.length] = 0
    combined.set(body, mime.length + 1)

    const parsed = parseBinaryMimeResponse(combined.buffer)
    expect(parsed.ok).toBe(true)
    if (parsed.ok) {
      expect(parsed.mime).toBe('image/png')
      expect(Array.from(parsed.data)).toEqual([0x89, 0x50, 0x4e, 0x47])
    }
  })
})

describe('platform/path isSamePathSync', () => {
  it('compares normalized paths lexically without sync XHR', () => {
    expect(isSamePathSync('/tmp/a/../b.md', '/tmp/b.md')).toBe(true)
    expect(isSamePathSync('/tmp/a.md', '/tmp/b.md')).toBe(false)
    expect(isSamePathSync('', '/tmp/a.md')).toBe(false)
  })
})
