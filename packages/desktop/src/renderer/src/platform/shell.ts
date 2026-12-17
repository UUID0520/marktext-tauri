import { invokeChannel, sendChannel } from './ipc'
import { getNonTauriWindow } from './runtime'

const getTestShell = (): Partial<DesktopShellAPI> | undefined => {
  const testWin = getNonTauriWindow()
  if (!testWin) return undefined
  const bridge = testWin.__MT_TEST_PLATFORM__?.shell as Partial<DesktopShellAPI> | undefined
  return bridge ?? testWin.desktop?.shell
}

export const shellAPI: DesktopShellAPI = {
  openExternal: (url: string) => {
    const mock = getTestShell()?.openExternal
    if (mock) return mock(url)
    return invokeChannel('mt::shell::open-external', url)
  },
  showItemInFolder: (fullPath: string) => {
    const mock = getTestShell()?.showItemInFolder
    if (mock) {
      mock(fullPath)
      return
    }
    sendChannel('mt::shell::show-item', fullPath)
  },
  openPath: (fullPath: string) => {
    const mock = getTestShell()?.openPath
    if (mock) return mock(fullPath)
    return invokeChannel('mt::shell::open-path', fullPath)
  }
}
