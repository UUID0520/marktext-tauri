import { computed } from 'vue'
import { createI18n } from 'vue-i18n'
import { compile, type MessageCompiler } from '@intlify/core-base'
import enEl from 'element-plus/es/locale/lang/en'
import zhCnEl from 'element-plus/es/locale/lang/zh-cn'
import { bootInfo, hasIpcBridge, i18nAPI, invokeChannel, onEvent } from '@/platform'
import bus from '../bus'
import enTranslations from '../../../../static/locales/en.json'

// vue-i18n compiles each translation lazily on first use, and its compiler
// throws a SyntaxError on any value it can't parse — e.g. a literal `{{x}}`
// (nested placeholder) or stray linked-message syntax. Degrade malformed
// translations to raw text instead of crashing the renderer (#4046).
const safeMessageCompiler: MessageCompiler = (message, context) => {
  try {
    return compile(message, context)
  } catch (err) {
    if (typeof message === 'string') {
      return () => message
    }
    throw err
  }
}

const initialLanguage =
  typeof bootInfo.language === 'string' && bootInfo.language ? bootInfo.language : 'en'
const initialMessages: Record<string, Record<string, unknown>> = {
  en: enTranslations as Record<string, unknown>
}
const hasBootTranslations =
  initialLanguage === 'en' ||
  (Boolean(bootInfo.translations) && typeof bootInfo.translations === 'object')

if (initialLanguage !== 'en' && bootInfo.translations && typeof bootInfo.translations === 'object') {
  initialMessages[initialLanguage] = bootInfo.translations
}

// vue-i18n's options type intersection between Composition + Legacy modes is
// notoriously difficult to satisfy with mixed shapes; cast once at creation.
const i18n = createI18n({
  legacy: false,
  locale: hasBootTranslations ? initialLanguage : 'en',
  fallbackLocale: 'en',
  messages: initialMessages,
  modifiers: {
    '@': () => '@'
  },
  pluralRules: {},
  messageCompiler: safeMessageCompiler
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
} as any)

export const elementPlusLocale = computed(() =>
  i18n.global.locale.value.startsWith('zh') ? zhCnEl : enEl
)

export const t = (key: string, ...args: unknown[]): string => {
  if (!i18n || !i18n.global) {
    return key
  }

  try {
    return (i18n.global.t as (key: string, ...args: unknown[]) => string)(key, ...args)
  } catch (error) {
    console.error('Translation lookup failed:', error)
    return key
  }
}

// Cache in-flight translation loads so concurrent setLanguage() calls share one IPC.
const inflightLoads = new Map<string, Promise<Record<string, unknown> | undefined>>()

export const setLanguage = async(locale: string): Promise<void> => {
  if (!locale) return
  const globalI18n = i18n.global
  if (!globalI18n.availableLocales.includes(locale)) {
    let pending = inflightLoads.get(locale)
    if (!pending) {
      pending = Promise.resolve(i18nAPI.loadTranslations(locale)).finally(() =>
        inflightLoads.delete(locale)
      )
      inflightLoads.set(locale, pending)
    }
    const translation = await pending
    if (!translation) return

    if (!globalI18n.availableLocales.includes(locale)) {
      globalI18n.setLocaleMessage(locale, translation)
    }
  }
  globalI18n.locale.value = locale
}

export const getCurrentLanguage = (): string => {
  return i18n.global.locale.value
}

export { i18n }
export default i18n

if (hasIpcBridge()) {
  const applyRemoteLanguage = async(_event: unknown, newLocale: string): Promise<void> => {
    await setLanguage(newLocale)
    bus.emit('language-changed', newLocale)
  }

  onEvent('language-changed', applyRemoteLanguage)
  onEvent('mt::current-language', applyRemoteLanguage)

  if (!bootInfo.language || !hasBootTranslations) {
    void invokeChannel('mt::get-current-language')
      .then(async(language) => {
        if (typeof language === 'string' && language) {
          await setLanguage(language)
          bus.emit('language-changed', language)
        }
      })
      .catch(() => {})
  }
}
