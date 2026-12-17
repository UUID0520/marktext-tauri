// @vitest-environment node
import { createHash, randomUUID } from 'node:crypto'
import { afterEach, describe, expect, it } from 'vitest'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import {
  createDefaultLayout,
  createEmptyApplicationState
} from '../../../src/shared/applicationState/defaults'
import type {
  DocumentSnapshot,
  FileLocation,
  WindowSnapshot,
  WorkspaceDescriptor
} from '../../../src/shared/types/applicationState'

const directories: string[] = []
const temporaryDirectory = (): string => {
  const directory = mkdtempSync(join(tmpdir(), 'marktext-state-contract-'))
  directories.push(directory)
  return directory
}

const createTestLocation = (pathname: string): FileLocation => {
  const normalized = resolve(pathname)
  return {
    path: normalized,
    canonicalPath: normalized,
    key: createHash('sha256').update(normalized).digest('hex')
  }
}

const createTestWorkspace = (roots: string[]): WorkspaceDescriptor => {
  const entries = roots.map((root) => {
    const location = createTestLocation(root)
    return { id: location.key, location }
  })
  const id = createHash('sha256')
    .update(entries.map((entry) => entry.location.key).sort().join('\n'))
    .digest('hex')
  return { id, roots: entries }
}

afterEach(() => {
  for (const directory of directories.splice(0)) rmSync(directory, { recursive: true, force: true })
})

describe('window defaults and contract fixtures', () => {
  it('keeps global defaults separate from independently mutable window layouts', () => {
    const preferences = { tocPosition: 'right' as const, sourceCodeModeEnabled: true }
    const first = createDefaultLayout(preferences)
    const second = createDefaultLayout(preferences)
    first.sidebar.visible = true
    first.outline.preferredWidthPx = 400
    expect(second.sidebar.visible).toBe(false)
    expect(second.outline.preferredWidthPx).toBe(220)
    expect(second.outline.position).toBe('right')
    expect(second.modes.sourceCode).toBe(true)
    expect(preferences).toEqual({ tocPosition: 'right', sourceCodeModeEnabled: true })
  })

  it('represents two windows in one workspace without sharing document identities', () => {
    const root = temporaryDirectory()
    const workspace = createTestWorkspace([root])
    const location = createTestLocation(join(root, 'note.md'))
    const document = (id: string): DocumentSnapshot => ({
      id,
      title: 'note.md',
      resource: { kind: 'file', location, pendingCreation: true },
      content: { kind: 'empty' },
      readOnly: false,
      saveFormat: {
        encoding: { encoding: 'utf8', isBom: false },
        lineEnding: 'lf',
        adjustLineEndingOnSave: false,
        trimTrailingNewline: 2
      },
      view: null
    })
    const window = (id: string, tab: DocumentSnapshot): WindowSnapshot => ({
      id,
      updatedAtMs: 10,
      lastActivatedAtMs: 10,
      workspace,
      geometry: {
        normalBounds: { x: 0, y: 0, width: 1200, height: 800 },
        maximized: false,
        displayId: null
      },
      layout: createDefaultLayout(),
      projectView: { roots: [] },
      documents: [tab],
      activeDocumentId: tab.id
    })
    const state = createEmptyApplicationState(randomUUID(), 10)
    const first = window(randomUUID(), document(randomUUID()))
    const second = window(randomUUID(), document(randomUUID()))
    state.session.windows = [first, second]
    state.session.activeWindowId = second.id
    first.layout.sidebar.visible = true
    expect(second.layout.sidebar.visible).toBe(false)
    expect(first.documents[0].id).not.toBe(second.documents[0].id)
    expect(first.workspace?.id).toBe(second.workspace?.id)
    expect(state.session.lastWindow).toBeNull()
    expect(JSON.parse(JSON.stringify(state))).toEqual(state)
  })
})
