import { KeyboardMapper } from './keymap'

const detectPlatform = (): NodeJS.Platform => {
  if (typeof process !== 'undefined' && typeof process?.platform === 'string') {
    return process.platform
  }
  if (typeof window !== 'undefined') {
    const bootPlatform = window.__MARKTEXT_TAURI_BOOT__?.platform
    if (bootPlatform) return bootPlatform
    const desktopPlatform = window.desktop?.process?.platform
    if (desktopPlatform) return desktopPlatform
  }
  const ua = typeof navigator !== 'undefined' ? navigator.userAgent.toLowerCase() : ''
  if (ua.includes('win')) return 'win32'
  if (ua.includes('mac')) return 'darwin'
  return 'linux'
}

// Conflict checks, recording and dispatch must observe the same active layout.
export const keyboardMapper = new KeyboardMapper(detectPlatform())
