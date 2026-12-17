import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { nextTick } from 'vue'
vi.hoisted(() => {
  Object.assign(window, {
    desktop: { ipcRenderer: { send: vi.fn(), on: vi.fn(), invoke: vi.fn(async() => {}) } },
    path: {
      sep: '/',
      dirname: (p: string) => p,
      normalize: (p: string) => p,
      basename: (p: string) => p.split('/').pop()
    }
  })
})
vi.mock('@/services/notification', () => ({ default: { notify: vi.fn() } }))
vi.mock('@/store/checkpoint', () => ({ scheduleWindowCheckpoint: vi.fn() }))
import { useLayoutStore } from '@/store/layout'
import { usePreferencesStore } from '@/store/preferences'
import { useEditorStore } from '@/store/editor'
import { useProjectStore } from '@/store/project'
import { createDefaultLayout } from '../../../src/shared/applicationState/defaults'

beforeEach(() => {
  setActivePinia(createPinia())
  localStorage.clear()
  vi.clearAllMocks()
})
describe('window-owned layout', () => {
  it('restores every layout field, keeps two instances independent and avoids global preference writes', async() => {
    const first = useLayoutStore()
    const preferred = createDefaultLayout()
    preferred.sidebar = {
      visible: true,
      activeView: 'search',
      preferredWidthPx: 410,
      openedFiles: { expanded: false, preferredHeightPx: 260 }
    }
    preferred.outline = { visible: false, position: 'right', preferredWidthPx: 390 }
    preferred.tabBar.visible = true
    preferred.modes = { sourceCode: true, focus: true, typewriter: true }
    const changed = vi.fn()
    first.INITIALIZE_WINDOW_LAYOUT(preferred, changed)
    expect(first.CAPTURE_WINDOW_LAYOUT()).toEqual(preferred)
    const second = useLayoutStore(createPinia())
    second.INITIALIZE_WINDOW_LAYOUT(createDefaultLayout())
    first.TOGGLE_LAYOUT_ENTRY('showToc')
    first.SET_SIDE_BAR_WIDTH(460)
    await nextTick()
    expect(second.CAPTURE_WINDOW_LAYOUT()).toEqual(createDefaultLayout())
    expect(first.CAPTURE_WINDOW_LAYOUT()).toMatchObject({
      outline: { visible: true },
      sidebar: { preferredWidthPx: 460 }
    })
    expect(changed).toHaveBeenCalled()
    expect(window.desktop.ipcRenderer.send).not.toHaveBeenCalledWith(
      'mt::set-user-preference',
      expect.anything()
    )
    expect(localStorage.getItem('side-bar-width')).toBeNull()
  })
  it('applies explicit outline-position changes without replacing other restored layout state', () => {
    const store = useLayoutStore()
    const preferences = usePreferencesStore()
    store.INITIALIZE_WINDOW_LAYOUT(createDefaultLayout())
    preferences.sourceCodeModeEnabled = true
    preferences.SET_USER_PREFERENCE({ tocPosition: 'right' })
    expect(store.outlinePosition).toBe('right')
    expect(store.CAPTURE_WINDOW_LAYOUT().modes.sourceCode).toBe(false)
    expect(store.showToc).toBe(true)
    store.SET_OUTLINE_WIDTH(900)
    expect(store.outlineWidth).toBe(600)
  })
  it('keeps restored placement during initialization until the user changes the preference', async() => {
    const preferences = usePreferencesStore()
    preferences.SET_USER_PREFERENCE({ tocPosition: 'right' })
    const layout = useLayoutStore()
    const restored = createDefaultLayout()
    restored.outline.position = 'left'
    const changed = vi.fn()
    layout.INITIALIZE_WINDOW_LAYOUT(restored, changed)
    await nextTick()
    expect(layout.outlinePosition).toBe('left')
    expect(changed).not.toHaveBeenCalled()
    preferences.SET_USER_PREFERENCE({ tocPosition: 'left' })
    preferences.SET_USER_PREFERENCE({ tocPosition: 'right' })
    expect(layout.CAPTURE_WINDOW_LAYOUT().outline.position).toBe('right')
    expect(changed).toHaveBeenCalledOnce()
  })
  it('does not let temporary reading mode reset the preferred source mode', async() => {
    const layout = useLayoutStore()
    layout.INITIALIZE_WINDOW_LAYOUT({
      ...createDefaultLayout(),
      modes: { sourceCode: true, focus: true, typewriter: true }
    })
    const editor = useEditorStore()
    const tab = { id: 'a', readOnly: true, isSaved: true, markdown: 'Text' }
    editor.tabs = [tab] as typeof editor.tabs
    editor.currentFile = editor.tabs[0]
    await editor.SET_READ_ONLY('a', false)
    expect(layout.CAPTURE_WINDOW_LAYOUT().modes).toEqual({
      sourceCode: true,
      focus: true,
      typewriter: true
    })
  })
  it('does not expand a hidden sidebar when a folder loads', () => {
    const layout = useLayoutStore()
    layout.INITIALIZE_WINDOW_LAYOUT(createDefaultLayout())
    useProjectStore().APPLY_ROOTS({ revision: 1, roots: [{ key: '/notes', pathname: '/notes', watchToken: 'root', status: 'loading' }], reason: 'restore' })
    expect(layout.showSideBar).toBe(false)
  })
  it('clips the visible sidebar without changing or persisting the preferred width', () => {
    const layout = useLayoutStore()
    const state = createDefaultLayout()
    state.sidebar.visible = true
    state.sidebar.preferredWidthPx = 900
    const changed = vi.fn()
    layout.INITIALIZE_WINDOW_LAYOUT(state, changed)
    const width = window.innerWidth
    Object.defineProperty(window, 'innerWidth', { value: 600, configurable: true })
    window.dispatchEvent(new Event('resize'))
    expect(layout.effectiveSideBarWidth).toBe(280)
    expect(layout.CAPTURE_WINDOW_LAYOUT().sidebar.preferredWidthPx).toBe(900)
    expect(changed).not.toHaveBeenCalled()
    Object.defineProperty(window, 'innerWidth', { value: width, configurable: true })
    window.dispatchEvent(new Event('resize'))
  })
})
