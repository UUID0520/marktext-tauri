import { getCurrentWebview } from '@tauri-apps/api/webview'
import { getCurrentWindow } from '@tauri-apps/api/window'
import type { MenuPopupPosition, MenuTemplate } from '@shared/types/menu'
import { sendChannel } from './ipc'
import { getNonTauriWindow, isTauriRuntime } from './runtime'

const getTestWindowControl = (): Partial<DesktopWindowControlAPI> | undefined => {
  const testWin = getNonTauriWindow()
  if (!testWin) return undefined
  const bridge = testWin.__MT_TEST_PLATFORM__?.windowControl as
    | Partial<DesktopWindowControlAPI>
    | undefined
  return bridge ?? testWin.desktop?.windowControl
}

const getTestWebFrame = (): Partial<DesktopWebFrameAPI> | undefined => {
  const testWin = getNonTauriWindow()
  if (!testWin) return undefined
  const bridge = testWin.__MT_TEST_PLATFORM__?.webFrame as Partial<DesktopWebFrameAPI> | undefined
  return bridge ?? testWin.desktop?.webFrame
}

export const windowControl: DesktopWindowControlAPI = {
  minimize: () => {
    if (!isTauriRuntime()) {
      getTestWindowControl()?.minimize?.()
      return
    }
    void getCurrentWindow().minimize().catch(() => {})
  },
  maximize: () => {
    if (!isTauriRuntime()) {
      getTestWindowControl()?.maximize?.()
      return
    }
    void getCurrentWindow().maximize().catch(() => {})
  },
  unmaximize: () => {
    if (!isTauriRuntime()) {
      getTestWindowControl()?.unmaximize?.()
      return
    }
    void getCurrentWindow().unmaximize().catch(() => {})
  },
  toggleMaximize: () => {
    if (!isTauriRuntime()) {
      getTestWindowControl()?.toggleMaximize?.()
      return
    }
    void getCurrentWindow().toggleMaximize().catch(() => {})
  },
  close: () => {
    if (!isTauriRuntime()) {
      getTestWindowControl()?.close?.()
      return
    }
    void getCurrentWindow().close().catch(() => {})
  },
  setFullScreen: (flag: boolean) => {
    if (!isTauriRuntime()) {
      getTestWindowControl()?.setFullScreen?.(flag)
      return
    }
    void getCurrentWindow().setFullscreen(flag).catch(() => {})
  },
  toggleFullScreen: () => {
    if (!isTauriRuntime()) {
      getTestWindowControl()?.toggleFullScreen?.()
      return
    }
    const win = getCurrentWindow()
    void win
      .isFullscreen()
      .then((fullscreen) => win.setFullscreen(!fullscreen))
      .catch(() => {})
  },
  isMaximized: () => {
    if (!isTauriRuntime()) {
      const mock = getTestWindowControl()?.isMaximized
      return mock ? mock() : Promise.resolve(false)
    }
    return getCurrentWindow().isMaximized()
  },
  isFullScreen: () => {
    if (!isTauriRuntime()) {
      const mock = getTestWindowControl()?.isFullScreen
      return mock ? mock() : Promise.resolve(false)
    }
    return getCurrentWindow().isFullscreen()
  },
  startDragging: () => {
    if (!isTauriRuntime()) {
      getTestWindowControl()?.startDragging?.()
      return
    }
    void getCurrentWindow().startDragging().catch(() => {})
  },
  popupMenu: (template: MenuTemplate, position?: MenuPopupPosition, popupId?: string) => {
    if (!isTauriRuntime()) {
      const mock = getTestWindowControl()?.popupMenu
      if (mock) {
        mock(template, position, popupId)
        return
      }
    }
    sendChannel('mt::menu::popup', template, position, popupId)
  },
  popupApplicationMenu: (position?: MenuPopupPosition) => {
    if (!isTauriRuntime()) {
      const mock = getTestWindowControl()?.popupApplicationMenu
      if (mock) {
        mock(position)
        return
      }
    }
    sendChannel('mt::menu::popup-application', position)
  }
}

export const webFrame: DesktopWebFrameAPI = {
  setZoomFactor: (factor: number): void => {
    if (!isTauriRuntime()) {
      getTestWebFrame()?.setZoomFactor?.(factor)
      return
    }
    if (typeof factor === 'number' && factor > 0) {
      void getCurrentWebview().setZoom(factor).catch(() => {})
    }
  },
  setZoomLevel: (level: number): void => {
    if (!isTauriRuntime()) {
      getTestWebFrame()?.setZoomLevel?.(level)
      return
    }
    if (typeof level === 'number' && Number.isFinite(level)) {
      void getCurrentWebview().setZoom(Math.pow(1.2, level)).catch(() => {})
    }
  }
}
