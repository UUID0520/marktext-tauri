// Serialize menu descriptors for backend popup and route returned IDs to renderer callbacks.

import type { MenuTemplate, MenuTemplateItem, MenuPopupPosition } from '@shared/types/menu'
import { isTauriRuntime, onEvent, windowControl, type EventSubscription } from '@/platform'

// Renderer-side click handler. Receives the optional payload supplied when the
// popup was opened (e.g. a tab id).
export type MenuClickHandler = (payload: unknown) => void

export interface ContextMenuItem {
  id?: string
  label?: string
  // Loose `string` here lets the menu factories emit plain `'separator'`
  // literals without `as const`. The serializer only special-cases 'separator'.
  type?: string
  accelerator?: string
  enabled?: boolean
  checked?: boolean
  submenu?: ContextMenuItem[]
  click?: (...args: unknown[]) => void
}

let nextId = 1
let nextPopupId = 1
const nextItemId = (): string => `mi-${nextId++}`

const serialize = (
  items: Array<ContextMenuItem | null | undefined>,
  handlers: Map<string, MenuClickHandler | undefined>
): MenuTemplate => {
  const out: MenuTemplateItem[] = []
  for (const item of items) {
    if (!item) continue
    if (item.type === 'separator') {
      out.push({ type: 'separator' })
      continue
    }
    const id = item.id ? `${item.id}-${nextItemId()}` : nextItemId()
    handlers.set(id, item.click as MenuClickHandler | undefined)
    out.push({
      id,
      label: item.label,
      type: item.type as MenuTemplateItem['type'],
      accelerator: item.accelerator,
      enabled: item.enabled !== false,
      checked: !!item.checked,
      submenu: item.submenu ? serialize(item.submenu, handlers) : undefined
    })
  }
  return out
}

export const popupContextMenu = (
  items: Array<ContextMenuItem | null | undefined>,
  position: MenuPopupPosition,
  payload: unknown = {}
): void => {
  const popupId = `pm-${nextPopupId++}`
  const handlers = new Map<string, MenuClickHandler | undefined>()
  const template = serialize(items, handlers)

  let clickSub: EventSubscription | null = null
  let closedSub: EventSubscription | null = null
  let cleanedUp = false

  const cleanup = (): void => {
    cleanedUp = true
    clickSub?.()
    closedSub?.()
    clickSub = null
    closedSub = null
    handlers.clear()
  }

  clickSub = onEvent('mt::menu::click', (_e, message) => {
    const msg = message as { id?: string; popupId?: string } | string | undefined
    if (typeof msg === 'object' && msg !== null && msg.popupId && msg.popupId !== popupId) {
      return
    }
    const id = typeof msg === 'string' ? msg : (msg?.id ?? '')
    const handler = handlers.get(id)
    if (typeof handler === 'function') {
      try {
        handler(payload)
      } catch (err) {
        console.error(err)
      }
    }
  })

  closedSub = onEvent('mt::menu::closed', (_e, message) => {
    const msg = message as { popupId?: string } | undefined
    if (msg?.popupId && msg.popupId !== popupId) return
    cleanup()
  })

  if (isTauriRuntime()) {
    void Promise.all([clickSub.ready, closedSub.ready]).then(() => {
      if (!cleanedUp) {
        windowControl.popupMenu(template, position, popupId)
      }
    })
  } else {
    windowControl.popupMenu(template, position, popupId)
  }
}
