import { describe, it, expect, beforeEach, afterEach, vi, type Mock } from 'vitest'
import { matchSupportedLanguage } from '../../../src/common/i18n'

interface MockI18nUtils {
  loadTranslations: Mock
}

const win = window as unknown as { i18nUtils?: MockI18nUtils }

describe('common/i18n matchSupportedLanguage (en & zh-CN)', () => {
  it('returns the locale itself when exactly supported', () => {
    expect(matchSupportedLanguage('zh-CN')).toBe('zh-CN')
    expect(matchSupportedLanguage('en')).toBe('en')
  })

  it('returns null for an empty locale', () => {
    expect(matchSupportedLanguage('')).toBeNull()
  })

  it('falls back to the primary subtag for English regions', () => {
    expect(matchSupportedLanguage('en-GB')).toBe('en')
    expect(matchSupportedLanguage('en-US')).toBe('en')
  })

  it('maps every Chinese variant to zh-CN', () => {
    expect(matchSupportedLanguage('zh')).toBe('zh-CN')
    expect(matchSupportedLanguage('zh-SG')).toBe('zh-CN')
    expect(matchSupportedLanguage('zh-Hans')).toBe('zh-CN')
    expect(matchSupportedLanguage('zh-TW')).toBe('zh-CN')
    expect(matchSupportedLanguage('zh-HK')).toBe('zh-CN')
    expect(matchSupportedLanguage('zh-MO')).toBe('zh-CN')
    expect(matchSupportedLanguage('zh-Hant')).toBe('zh-CN')
    expect(matchSupportedLanguage('zh-Hant-TW')).toBe('zh-CN')
  })

  it('returns null for languages outside en and zh-CN', () => {
    expect(matchSupportedLanguage('de-AT')).toBeNull()
    expect(matchSupportedLanguage('ja-JP')).toBeNull()
    expect(matchSupportedLanguage('pt-PT')).toBeNull()
    expect(matchSupportedLanguage('sv-SE')).toBeNull()
    expect(matchSupportedLanguage('xx-YY')).toBeNull()
  })
})

describe('renderer i18n language loading', () => {
  beforeEach(() => {
    vi.resetModules()
    win.i18nUtils = {
      loadTranslations: vi.fn((locale: string) => ({
        locale,
        menu: {
          file: {
            file: 'File'
          }
        }
      }))
    }
  })

  afterEach(() => {
    delete win.i18nUtils
  })

  it('does not reload the default English locale', async() => {
    const { setLanguage, getCurrentLanguage } = await import('../../../src/renderer/src/i18n')

    await setLanguage('en')

    expect(win.i18nUtils!.loadTranslations).not.toHaveBeenCalled()
    expect(getCurrentLanguage()).to.equal('en')
  })

  it('loads an unavailable locale only once', async() => {
    const { setLanguage } = await import('../../../src/renderer/src/i18n')

    await setLanguage('zh-CN')
    await setLanguage('zh-CN')

    expect(win.i18nUtils!.loadTranslations).toHaveBeenCalledTimes(1)
    expect(win.i18nUtils!.loadTranslations).toHaveBeenCalledWith('zh-CN')
  })
})

// Issue #4046: malformed translation with nested placeholders must degrade to
// raw text, never throw a vue-i18n SyntaxError.
describe('renderer i18n malformed-message resilience (issue #4046)', () => {
  beforeEach(() => {
    vi.resetModules()
    win.i18nUtils = { loadTranslations: vi.fn() }
  })

  afterEach(() => {
    delete win.i18nUtils
  })

  interface TestComposer {
    setLocaleMessage: (locale: string, message: Record<string, unknown>) => void
    locale: { value: string }
    t: (key: string, named?: Record<string, unknown>) => string
  }

  it('does not throw when a registered message contains a nested placeholder', async() => {
    const { i18n } = await import('../../../src/renderer/src/i18n')
    const composer = i18n.global as unknown as TestComposer

    composer.setLocaleMessage('xx', { export: { failed: 'Failed {{type}} export' } })
    composer.locale.value = 'xx'

    expect(() => composer.t('export.failed', { type: 'PDF' })).not.toThrow()
    expect(composer.t('export.failed', { type: 'PDF' })).toBe('Failed {{type}} export')
  })

  it('still interpolates well-formed messages', async() => {
    const { i18n } = await import('../../../src/renderer/src/i18n')
    const composer = i18n.global as unknown as TestComposer

    composer.setLocaleMessage('xx', { greeting: 'Hello {name}' })
    composer.locale.value = 'xx'

    expect(composer.t('greeting', { name: 'World' })).toBe('Hello World')
  })
})

describe('language notification after lazy translation loading', () => {
  const originalDesktop = Object.getOwnPropertyDescriptor(window, 'desktop')

  afterEach(() => {
    delete win.i18nUtils
    if (originalDesktop) Object.defineProperty(window, 'desktop', originalDesktop)
    else Reflect.deleteProperty(window, 'desktop')
    vi.restoreAllMocks()
  })

  it.each(['language-changed', 'mt::current-language'])(
    'waits for translations before broadcasting %s',
    async(channel) => {
      vi.resetModules()
      let finish!: (translation: Record<string, unknown>) => void
      win.i18nUtils = {
        loadTranslations: vi.fn(
          () =>
            new Promise((resolve) => {
              finish = resolve
            })
        )
      }
      const handlers = new Map<string, (_event: unknown, locale: string) => unknown>()
      Object.defineProperty(window, 'desktop', {
        configurable: true,
        value: {
          ipcRenderer: {
            on: (name: string, handler: (_event: unknown, locale: string) => unknown) =>
              handlers.set(name, handler),
            send: vi.fn(),
            invoke: vi.fn(async() => 'en')
          }
        }
      })
      const { getCurrentLanguage, t } = await import('../../../src/renderer/src/i18n')
      const { default: bus } = await import('../../../src/renderer/src/bus')
      const notify = vi.spyOn(bus, 'emit')
      const pending = handlers.get(channel)!(undefined, 'zh-CN')
      expect(getCurrentLanguage()).toBe('en')
      expect(notify).not.toHaveBeenCalled()
      finish({ commands: { file: { quickOpen: '快速打开' } } })
      await pending
      expect(t('commands.file.quickOpen')).toBe('快速打开')
      expect(notify).toHaveBeenCalledWith('language-changed', 'zh-CN')
    }
  )
})
