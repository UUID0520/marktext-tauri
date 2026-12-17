import { toKeyEvent } from '../localShortcut/accelerator'
import { equalKeyEvents } from '../localShortcut/keymap'
import { keyboardMapper } from '../localShortcut/mapper'

const _normalizeAccelerator = (accelerator: string, isOsx: boolean): string => {
  return accelerator
    .toLowerCase()
    .replace('commandorcontrol', isOsx ? 'cmd' : 'ctrl')
    .replace('cmdorctrl', isOsx ? 'cmd' : 'ctrl')
    .replace('control', 'ctrl')
    .replace('meta', 'cmd') // meta := cmd (macOS only) or super
    .replace('command', 'cmd')
    .replace('option', 'alt')
}

export const isEqualAccelerator = (
  a: string,
  b: string,
  platform: string = keyboardMapper.platform
): boolean => {
  try {
    return equalKeyEvents(
      keyboardMapper.normalizeBinding(toKeyEvent(a, platform)),
      keyboardMapper.normalizeBinding(toKeyEvent(b, platform))
    )
  } catch {
    // Legacy callers also compare empty values and bindings from other platforms.
  }
  const isOsx = platform === 'darwin'
  a = _normalizeAccelerator(a, isOsx)
  b = _normalizeAccelerator(b, isOsx)
  const i1 = a.indexOf('+')
  const i2 = b.indexOf('+')
  if (i1 === -1 && i2 === -1) {
    return a === b
  } else if (i1 === -1 || i2 === -1) {
    return false
  }

  const partsA = a.split('+')
  const partsB = b.split('+')
  if (partsA.length !== partsB.length) {
    return false
  }

  const intersection = new Set([...partsA, ...partsB])
  return intersection.size === partsB.length
}
