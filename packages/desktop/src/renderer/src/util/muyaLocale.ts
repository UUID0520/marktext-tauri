import { en, zhCN, type ILocale } from '@muyajs/core'

// Maps the desktop language preference onto the engine's bundled locale
// objects. Keys must cover every tag in SUPPORTED_LANGUAGES (common/i18n.ts).
export const MUYA_LOCALES: Record<string, ILocale> = {
  en,
  'zh-CN': zhCN
}

export const getMuyaLocale = (language: string): ILocale => MUYA_LOCALES[language] ?? en
