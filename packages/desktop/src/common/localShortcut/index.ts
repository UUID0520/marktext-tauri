// Adapted from @hfelix's localshortcut 4.0.1 and its keymap helpers.
// Retain this directory's upstream MIT notices in LICENSE when redistributing.
export interface NativeInput {
  type: string
  key: string
  code: string
  control: boolean
  alt: boolean
  shift: boolean
  meta: boolean
  isComposing?: boolean
}

export interface NativeWebContents {
  on(event: 'before-input-event', listener: (event: { preventDefault: () => void }, input: NativeInput) => void): void
  once(event: 'destroyed', listener: () => void): void
  removeListener(
    event: 'before-input-event',
    listener: (event: { preventDefault: () => void }, input: NativeInput) => void
  ): void
  removeListener(event: 'destroyed', listener: () => void): void
}

export interface NativeWindow {
  webContents: NativeWebContents
  isDestroyed(): boolean
}
import { isValidAccelerator, toKeyEvent } from './accelerator'
import {
  acceleratorFromKeyEvent,
  equalKeyEvents,
  isValidKeyBinding,
  type KeyboardInput,
  type KeyboardLayout,
  type KeyboardMap,
  type KeyEvent
} from './keymap'
import { keyboardMapper as mapper } from './mapper'


export const setKeyboardLayout = (
  layout: KeyboardLayout | null,
  keymap: KeyboardMap | null
): void => mapper.setKeyboardLayout(layout, keymap)
export const isValidLocalAccelerator = (accelerator: string): boolean =>
  isValidAccelerator(accelerator, mapper.platform)
export const isCompositionEvent = (
  event: Pick<KeyboardInput, 'key' | 'isComposing' | 'keyCode'>
): boolean => !!event.isComposing || (event.keyCode === 229 && event.key !== 'Dead')
export const getAcceleratorFromKeyboardEvent = (
  event: KeyboardInput
): { accelerator: string; isValid: boolean } => {
  const normalized = mapper.normalize(event)
  return {
    accelerator: acceleratorFromKeyEvent(normalized, mapper.platform),
    isValid: isValidKeyBinding(normalized)
  }
}

interface Shortcut {
  event: KeyEvent
  callback: () => boolean | void
  enabled: boolean
}
interface WindowShortcuts {
  shortcuts: Shortcut[]
  altGr: boolean
  cleanup: () => void
}
const registry = new WeakMap<NativeWebContents, WindowShortcuts>()

function getWindowShortcuts(win: NativeWindow): WindowShortcuts {
  const wc = win.webContents
  const existing = registry.get(wc)
  if (existing) return existing
  const state: WindowShortcuts = { shortcuts: [], altGr: false, cleanup: () => {} }
  const handler = (event: { preventDefault: () => void }, input: NativeInput): void => {
    if (mapper.platform !== 'darwin' && input.key === 'AltGraph')
      state.altGr = input.type === 'keyDown'
    if (
      input.type !== 'keyDown' ||
      input.isComposing ||
      (input.key === 'Unidentified' && input.code !== 'Dead' && input.code !== 'IntlRo')
    )
      return
    const normalized = mapper.normalize({
      type: 'keydown',
      key: input.key,
      code: input.code,
      ctrlKey: input.control,
      altKey: input.alt,
      shiftKey: input.shift,
      metaKey: input.meta,
      getModifierState: (modifier) =>
        modifier === 'AltGraph' &&
        (mapper.platform === 'darwin'
          ? input.alt
          : mapper.platform === 'win32'
            ? state.altGr || (input.control && input.alt)
            : state.altGr)
    })
    if (!isValidKeyBinding(normalized)) return
    const shortcut = state.shortcuts.find(
      (entry) => entry.enabled && equalKeyEvents(entry.event, normalized)
    )
    if (shortcut?.callback()) event.preventDefault()
  }
  state.cleanup = () => {
    wc.removeListener('before-input-event', handler)
    wc.removeListener('destroyed', state.cleanup)
    registry.delete(wc)
  }
  wc.on('before-input-event', handler)
  wc.once('destroyed', state.cleanup)
  registry.set(wc, state)
  return state
}

export const localShortcut = {
  register(
    win: NativeWindow,
    accelerator: string | string[],
    callback: () => boolean | void
  ): void {
    for (const value of typeof accelerator === 'string' ? [accelerator] : accelerator) {
      const event = toKeyEvent(value, mapper.platform)
      getWindowShortcuts(win).shortcuts.push({ event, callback, enabled: true })
    }
  },
  unregister(win: NativeWindow, accelerator: string | string[]): void {
    if (win.isDestroyed()) return
    const state = registry.get(win.webContents)
    if (!state) return
    for (const value of typeof accelerator === 'string' ? [accelerator] : accelerator) {
      const event = toKeyEvent(value, mapper.platform)
      state.shortcuts = state.shortcuts.filter((entry) => !equalKeyEvents(entry.event, event))
    }
    if (!state.shortcuts.length) state.cleanup()
  },
  unregisterAll(win: NativeWindow): void {
    registry.get(win.webContents)?.cleanup()
  },
  isRegistered(win: NativeWindow, accelerator: string): boolean {
    const event = toKeyEvent(accelerator, mapper.platform)
    return (
      registry
        .get(win.webContents)
        ?.shortcuts.some((entry) => equalKeyEvents(entry.event, event)) ?? false
    )
  },
  enableAll(win: NativeWindow): void {
    for (const entry of registry.get(win.webContents)?.shortcuts ?? []) entry.enabled = true
  },
  disableAll(win: NativeWindow): void {
    for (const entry of registry.get(win.webContents)?.shortcuts ?? []) entry.enabled = false
  },
  setKeyboardLayout
}
