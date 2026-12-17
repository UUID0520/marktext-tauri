import { describe, it, expect, vi } from 'vitest'

// `@/store/editor` transitively imports `@/config`, which reads
// `window.path.sep` at module load (normally injected by the preload bridge).
// Stub it before the hoisted imports run so the store graph can load.
vi.hoisted(() => {
  const w = globalThis as unknown as { window?: { path?: { sep: string } } }
  w.window ??= {}
  w.window.path ??= { sep: '/' }
})

import { createSelectionFormatState } from '@/store/editor'

describe('createSelectionFormatState', () => {
  it('keys html_tag tokens by their tag (u/sup/sub/mark), not "html_tag"', () => {
    const state = createSelectionFormatState([
      { type: 'html_tag', tag: 'u' },
      { type: 'html_tag', tag: 'sup' },
      { type: 'html_tag', tag: 'sub' },
      { type: 'html_tag', tag: 'mark' },
      { type: 'strong' }
    ])

    expect(state).toEqual({ u: true, sup: true, sub: true, mark: true, strong: true })
    expect(state.html_tag).toBeUndefined()
  })
})
