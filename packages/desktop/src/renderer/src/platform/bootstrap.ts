import { toKeyEvent } from 'common/localShortcut/accelerator'
import { equalKeyEvents, isValidKeyBinding, type KeyEvent } from 'common/localShortcut/keymap'
import { installAssetHook } from './assets'
import { fileUtils } from './fs'
import {
  executeCommand,
  invokeChannel,
  onEvent,
  onKeybindingsSaved,
  popupContextMenu,
  sendChannel
} from './ipc'
import { bootInfo, isTauriRuntime, platform } from './runtime'
import { windowControl } from './window'

interface CompiledShortcut {
  commandId: string
  keyEvent: KeyEvent
}

type NativeImageDropHandler = (paths: string[]) => Promise<void>

const NATIVE_CLIPBOARD_COMMANDS = new Set(['edit.cut', 'edit.copy', 'edit.paste'])
const TEXT_INPUT_LOCAL_COMMANDS = new Set([
  'edit.undo',
  'edit.redo',
  'edit.select-all',
  'edit.cut',
  'edit.copy',
  'edit.paste'
])

const NO_DRAG_SELECTOR =
  '[data-tauri-no-drag], .title-no-drag, button, a, input, select, textarea, [role="button"], .filename.isOsx'

const MUYA_OBJECT_SELECTION_SELECTOR =
  '.mu-image-selected, .ag-image-selected, .ag-image-marked-text, .mu-image-container.mu-active'

let runtimeInstalled = false
let nativeImageDropHandler: NativeImageDropHandler | null = null

export const registerNativeImageDropHandler = (
  handler: NativeImageDropHandler | null
): (() => void) => {
  nativeImageDropHandler = handler
  return () => {
    if (nativeImageDropHandler === handler) {
      nativeImageDropHandler = null
    }
  }
}

const isSettingsWindow = (): boolean =>
  window.location.hash.startsWith('#/preference') ||
  bootInfo.windowType === 'settings' ||
  (typeof window.marktext?.env?.type === 'string' &&
    window.marktext.env.type.startsWith('settings'))

const isPlainInputElement = (target: EventTarget | null): boolean => {
  if (!(target instanceof Element)) return false
  if (target.closest('.CodeMirror')) return false
  const tag = target.tagName
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return true
  const editable = target.closest('[contenteditable]')
  if (!editable) return false
  const attr = editable.getAttribute('contenteditable')
  return attr !== 'false' && !editable.closest('.mu-editor')
}

const getWordUnderCursor = (x: number, y: number): string | undefined => {
  let node: Node | null = null
  let offset = 0
  if (typeof document.caretPositionFromPoint === 'function') {
    const pos = document.caretPositionFromPoint(x, y)
    if (pos) {
      node = pos.offsetNode
      offset = pos.offset
    }
  } else if (typeof document.caretRangeFromPoint === 'function') {
    const range = document.caretRangeFromPoint(x, y)
    if (range) {
      node = range.startContainer
      offset = range.startOffset
    }
  }
  if (!node || node.nodeType !== Node.TEXT_NODE) return undefined
  const text = node.textContent ?? ''
  if (!text) return undefined
  const idx = Math.max(0, Math.min(offset, text.length))
  const wordCharRe = /[\p{L}\p{N}'\u2019_-]/u
  let start = idx
  while (start > 0 && wordCharRe.test(text[start - 1])) start--
  let end = idx
  while (end < text.length && wordCharRe.test(text[end])) end++
  const word = text.slice(start, end).trim()
  return word || undefined
}

const setupKeyboardShortcuts = async(): Promise<void> => {
  const [{ isCompositionEvent, setKeyboardLayout }, { keyboardMapper }] = await Promise.all([
    import('common/localShortcut'),
    import('common/localShortcut/mapper')
  ])

  let compiledShortcuts: CompiledShortcut[] = []

  const applyKeybindings = (bindings: Readonly<Record<string, string>> | null | undefined): void => {
    if (!bindings || typeof bindings !== 'object') return
    const next: CompiledShortcut[] = []
    for (const [commandId, accelerator] of Object.entries(bindings)) {
      if (!accelerator || accelerator.length === 0) continue
      try {
        next.push({
          commandId,
          keyEvent: toKeyEvent(accelerator, platform)
        })
      } catch {
        // Ignore bindings targeting another OS or malformed user entries.
      }
    }
    compiledShortcuts = next
  }

  if (bootInfo.keyboardInfo) {
    setKeyboardLayout(bootInfo.keyboardInfo.layout, bootInfo.keyboardInfo.keymap)
  }
  if (bootInfo.keybindings) {
    applyKeybindings(bootInfo.keybindings)
  }

  const refreshKeybindings = async(): Promise<void> => {
    try {
      const allKeys = await invokeChannel('mt::keybinding-get-all-keys')
      if (allKeys && typeof allKeys === 'object') {
        applyKeybindings(allKeys)
        return
      }
    } catch {
      // Fall back to the legacy request-keybindings push channel.
    }
    sendChannel('mt::request-keybindings')
  }

  onKeybindingsSaved(() => {
    void refreshKeybindings()
  })

  onEvent('mt::keybindings-response', (_e, map) => {
    applyKeybindings(map)
  })
  onEvent('mt::keybinding-updated', (_e, map) => {
    if (map && typeof map === 'object') {
      applyKeybindings(map)
    } else {
      void refreshKeybindings()
    }
  })

  if (!bootInfo.keyboardInfo) {
    void invokeChannel('mt::keybinding-get-keyboard-info')
      .then((info) => {
        if (info) setKeyboardLayout(info.layout, info.keymap)
      })
      .catch(() => {})
  }
  if (!bootInfo.keybindings) {
    void refreshKeybindings()
  }

  window.addEventListener(
    'keydown',
    (event: KeyboardEvent) => {
      if (isSettingsWindow()) return
      if (event.isComposing || isCompositionEvent(event)) return
      if (event.key === 'Unidentified' && event.code !== 'Dead' && event.code !== 'IntlRo') {
        return
      }

      const targetEl = event.target instanceof Element ? event.target : null
      if (targetEl?.closest('.shortcut-recorder')) return

      // Block every editor shortcut while the media viewer modal is visible.
      const viewer = document.querySelector<HTMLElement>('.image-viewer')
      if (viewer && viewer.style.display !== 'none') {
        return
      }

      const normalized = keyboardMapper.normalize(event)
      if (!isValidKeyBinding(normalized)) return

      const matched = compiledShortcuts.find((entry) => equalKeyEvents(entry.keyEvent, normalized))
      if (!matched) return

      const { commandId } = matched
      if (NATIVE_CLIPBOARD_COMMANDS.has(commandId)) return
      if (isPlainInputElement(event.target) && TEXT_INPUT_LOCAL_COMMANDS.has(commandId)) return

      event.preventDefault()
      event.stopPropagation()
      void executeCommand(commandId).catch(() => {})
    },
    { capture: true }
  )
}

interface CodeMirrorDomElement extends Element {
  CodeMirror?: {
    getSelection?: () => string
    getOption?: (option: string) => unknown
  }
}

const setupEditorContextMenu = (): void => {
  window.addEventListener('contextmenu', (event: MouseEvent) => {
    if (event.defaultPrevented) return
    const target = event.target instanceof Element ? event.target : null
    if (!target) return

    const cmEditor = target.closest('.CodeMirror') as CodeMirrorDomElement | null
    if (cmEditor) {
      const cmInstance = cmEditor.CodeMirror
      const cmSelection = cmInstance?.getSelection?.() ?? ''
      const domSelection = window.getSelection()?.toString() ?? ''
      const selectionText = cmSelection || domSelection
      const hasSelection =
        selectionText.length > 0 || cmEditor.querySelector('.CodeMirror-selected') !== null
      const isEditable = !cmInstance?.getOption?.('readOnly')
      const wordUnderCursor = hasSelection
        ? undefined
        : getWordUnderCursor(event.clientX, event.clientY)

      event.preventDefault()
      void popupContextMenu({
        isEditable,
        hasImageContents: false,
        selectionText,
        wordUnderCursor,
        inputFieldType: undefined,
        editFlags: {
          canCut: isEditable && hasSelection,
          canCopy: hasSelection,
          canPaste: isEditable,
          canEditRichly: false
        },
        x: event.clientX,
        y: event.clientY
      }).catch(() => {})
      return
    }

    const muEditor = target.closest('.mu-editor')
    if (!muEditor || muEditor.getAttribute('contenteditable') !== 'true') return
    if (target.closest('input, textarea, select')) return

    const hasImageTarget =
      target.tagName === 'IMG' ||
      Boolean(target.closest('.mu-image-container, .mu-image-selected, .ag-image-marked-text'))
    const hasObjectSelection =
      hasImageTarget || Boolean(muEditor.querySelector(MUYA_OBJECT_SELECTION_SELECTOR))
    const selectionText = window.getSelection()?.toString() ?? ''
    const hasSelection = selectionText.trim().length > 0 || hasObjectSelection
    const wordUnderCursor = hasSelection
      ? undefined
      : getWordUnderCursor(event.clientX, event.clientY)

    event.preventDefault()
    void popupContextMenu({
      isEditable: true,
      hasImageContents: hasImageTarget,
      selectionText,
      wordUnderCursor,
      inputFieldType: undefined,
      editFlags: {
        canCut: hasSelection,
        canCopy: hasSelection,
        canPaste: true,
        canEditRichly: true
      },
      x: event.clientX,
      y: event.clientY
    }).catch(() => {})
  })
}

const isDragRegionTarget = (target: EventTarget | null): boolean => {
  const el = target instanceof Element ? target : null
  if (!el) return false
  if (!el.closest('[data-tauri-drag-region]')) return false
  return !el.closest(NO_DRAG_SELECTOR)
}

const setupFramelessDragging = (): void => {
  window.addEventListener('mousedown', (event: MouseEvent) => {
    if (event.button !== 0 || event.detail !== 1) return
    if (!isDragRegionTarget(event.target)) return
    windowControl.startDragging()
  })

  window.addEventListener('dblclick', (event: MouseEvent) => {
    if (event.button !== 0) return
    if (!isDragRegionTarget(event.target)) return
    windowControl.toggleMaximize()
  })
}

const setupNativeFileDrop = (): void => {
  onEvent('mt::tauri-file-drop', (_e, payload) => {
    const drop = payload as { paths?: unknown; x?: unknown; y?: unknown } | null
    const rawPaths = Array.isArray(drop?.paths) ? drop.paths : []
    const paths = rawPaths.filter((p): p is string => typeof p === 'string' && p.length > 0)
    if (paths.length === 0) return

    const x = typeof drop?.x === 'number' ? drop.x : -1
    const y = typeof drop?.y === 'number' ? drop.y : -1
    const targetEl = x >= 0 && y >= 0 ? document.elementFromPoint(x, y) : null
    const muEditor = targetEl?.closest('.mu-editor')
    const inEditableMuyaEditor =
      Boolean(muEditor) &&
      muEditor?.getAttribute('contenteditable') === 'true' &&
      !targetEl?.closest('.el-overlay, .import-dialog')

    void (async() => {
      const handler = nativeImageDropHandler
      if (inEditableMuyaEditor && handler) {
        const imageChecks = await Promise.all(paths.map((p) => fileUtils.isImageFile(p)))
        const allImages = imageChecks.length > 0 && imageChecks.every(Boolean)
        if (allImages) {
          await handler(paths)
          return
        }
      }
      sendChannel('mt::window::drop', paths)
    })().catch((err) => {
      console.error('Failed to handle native file drop:', err)
    })
  })
}

export const installPlatformRuntime = (): void => {
  if (runtimeInstalled || !isTauriRuntime()) return
  runtimeInstalled = true

  installAssetHook()
  void setupKeyboardShortcuts()
  setupEditorContextMenu()
  setupFramelessDragging()
  setupNativeFileDrop()
}
