import { invokeChannel, onEvent, sendChannel, toSubscription, type EventSubscription } from './ipc'
import { bootInfo, getNonTauriWindow } from './runtime'

const getTestRipgrep = (): Partial<RipgrepAPI> | undefined => {
  const testWin = getNonTauriWindow()
  if (!testWin) return undefined
  const bridge = testWin.__MT_TEST_PLATFORM__?.ripgrep as Partial<RipgrepAPI> | undefined
  return bridge ?? testWin.ripgrep
}

const wrapMockSub = (res: unknown): EventSubscription =>
  typeof res === 'function' && 'ready' in res ? (res as EventSubscription) : toSubscription(res)

export const rgPath: string = bootInfo.paths.ripgrepBinary

export const ripgrepAPI: RipgrepAPI = {
  start: (req: unknown) => {
    const mock = getTestRipgrep()?.start
    if (mock) return mock(req)
    return invokeChannel('mt::rg::start', req)
  },
  cancel: (searchId: string) => {
    const mock = getTestRipgrep()?.cancel
    if (mock) {
      mock(searchId)
      return
    }
    sendChannel('mt::rg::cancel', searchId)
  },
  onMatch: (handler: (payload: unknown) => void): EventSubscription => {
    const mock = getTestRipgrep()?.onMatch
    if (mock) return wrapMockSub(mock(handler))
    return onEvent('mt::rg::match', (_e, payload) => handler(payload))
  },
  onProgress: (handler: (payload: unknown) => void): EventSubscription => {
    const mock = getTestRipgrep()?.onProgress
    if (mock) return wrapMockSub(mock(handler))
    return onEvent('mt::rg::progress', (_e, payload) => handler(payload))
  },
  onDone: (handler: (payload: unknown) => void): EventSubscription => {
    const mock = getTestRipgrep()?.onDone
    if (mock) return wrapMockSub(mock(handler))
    return onEvent('mt::rg::done', (_e, payload) => handler(payload))
  },
  onError: (handler: (payload: unknown) => void): EventSubscription => {
    const mock = getTestRipgrep()?.onError
    if (mock) return wrapMockSub(mock(handler))
    return onEvent('mt::rg::error', (_e, payload) => handler(payload))
  },
  onCancelled: (handler: (payload: unknown) => void): EventSubscription => {
    const mock = getTestRipgrep()?.onCancelled
    if (mock) return wrapMockSub(mock(handler))
    return onEvent('mt::rg::cancelled', (_e, payload) => handler(payload))
  }
}
