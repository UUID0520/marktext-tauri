import type { BootInfo } from '@shared/types/ipc'

export const isTauriRuntime = (): boolean =>
  typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window

const inferPlatform = (): NodeJS.Platform => {
  if (typeof window !== 'undefined') {
    const desktopPlatform = window.desktop?.process?.platform
    if (desktopPlatform) return desktopPlatform
  }
  if (typeof process !== 'undefined' && typeof process?.platform === 'string') {
    return process.platform
  }
  const ua = typeof navigator !== 'undefined' ? navigator.userAgent.toLowerCase() : ''
  if (ua.includes('win')) return 'win32'
  if (ua.includes('mac')) return 'darwin'
  return 'linux'
}

const rawBoot =
  typeof window !== 'undefined' ? window.__MARKTEXT_TAURI_BOOT__ : undefined

const resolvedPlatform: NodeJS.Platform = rawBoot?.platform ?? inferPlatform()

const mergedEnv: Record<string, string> = {
  NODE_ENV: import.meta.env?.DEV ? 'development' : 'production',
  MARKTEXT_VERSION: typeof MARKTEXT_VERSION !== 'undefined' ? MARKTEXT_VERSION : '',
  MARKTEXT_VERSION_STRING:
    typeof MARKTEXT_VERSION_STRING !== 'undefined' ? MARKTEXT_VERSION_STRING : '',
  ...(typeof window !== 'undefined' ? (window.desktop?.process?.env ?? {}) : {}),
  ...(rawBoot?.env ?? {})
}

export const bootInfo: BootInfo = {
  platform: resolvedPlatform,
  arch: rawBoot?.arch ?? 'x64',
  versions: rawBoot?.versions ?? { tauri: '2' },
  env: mergedEnv,
  paths: {
    resources: rawBoot?.paths?.resources ?? '',
    userData: rawBoot?.paths?.userData ?? '',
    cwd: rawBoot?.paths?.cwd ?? '',
    ripgrepBinary: rawBoot?.paths?.ripgrepBinary ?? ''
  },
  isUpdatable: Boolean(
    rawBoot?.isUpdatable ?? (typeof window !== 'undefined' ? window.desktop?.isUpdatable : false)
  ),
  MARKDOWN_INCLUSIONS: rawBoot?.MARKDOWN_INCLUSIONS ?? [],
  urlQuery: rawBoot?.urlQuery,
  windowType: rawBoot?.windowType,
  language: rawBoot?.language,
  translations: rawBoot?.translations,
  preferences: rawBoot?.preferences,
  userData: rawBoot?.userData,
  keybindings: rawBoot?.keybindings,
  keyboardInfo: rawBoot?.keyboardInfo,
  isMaximized: rawBoot?.isMaximized,
  isFullScreen: rawBoot?.isFullScreen
}

export const platform: NodeJS.Platform = bootInfo.platform
export const isOsx: boolean = platform === 'darwin'
export const isWindows: boolean = platform === 'win32'
export const isLinux: boolean = platform === 'linux'
export const paths: BootInfo['paths'] = bootInfo.paths
export const env: BootInfo['env'] = bootInfo.env
export const isUpdatable: boolean = bootInfo.isUpdatable

// Unit tests outside Tauri may stub `window.desktop` dynamically after import.
export const getRuntimePlatform = (): NodeJS.Platform => {
  if (isTauriRuntime()) return platform
  if (typeof window !== 'undefined' && window.desktop?.process?.platform) {
    return window.desktop.process.platform
  }
  return platform
}

export const getNonTauriWindow = (): Window | null =>
  !isTauriRuntime() && typeof window !== 'undefined' ? window : null

export const hasIpcBridge = (): boolean =>
  isTauriRuntime() ||
  (typeof window !== 'undefined' &&
    Boolean(window.__MT_TEST_PLATFORM__ || window.desktop?.ipcRenderer))
