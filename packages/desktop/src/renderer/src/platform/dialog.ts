import type { SaveDialogRequest } from '@shared/types/ipc'
import { invokeChannel } from './ipc'
import { getNonTauriWindow } from './runtime'

const getTestDialog = (): Partial<DesktopDialogAPI> | undefined => {
  const testWin = getNonTauriWindow()
  if (!testWin) return undefined
  const bridge = testWin.__MT_TEST_PLATFORM__?.dialog as Partial<DesktopDialogAPI> | undefined
  return bridge ?? testWin.desktop?.dialog
}

export const dialogAPI: DesktopDialogAPI = {
  showSave: (request: SaveDialogRequest) => {
    const mock = getTestDialog()?.showSave
    if (mock) return mock(request)
    return invokeChannel('mt::dialog::show-save', request)
  }
}
