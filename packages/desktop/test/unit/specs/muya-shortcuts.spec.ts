import { describe, expect, it } from 'vitest'
import { createMuyaShortcutResolvers } from '@/util/muyaShortcuts'
import { acceleratorToLabel } from '@/util/accelerator'

const actions = [
  ['format', 'strong', 'format.strong'],
  ['format', 'em', 'format.emphasis'],
  ['format', 'u', 'format.underline'],
  ['format', 'del', 'format.strike'],
  ['format', 'mark', 'format.highlight'],
  ['format', 'inline_code', 'format.inline-code'],
  ['format', 'inline_math', 'format.inline-math'],
  ['format', 'link', 'format.hyperlink'],
  ['format', 'image', 'format.image'],
  ['format', 'clear', 'format.clear-format'],
  ['front', 'duplicate', 'edit.duplicate'],
  ['front', 'new', 'edit.create-paragraph'],
  ['front', 'delete', 'edit.delete-paragraph'],
  ['paragraph', 'paragraph', 'paragraph.paragraph'],
  ['paragraph', 'thematic-break', 'paragraph.horizontal-line'],
  ['paragraph', 'frontmatter', 'paragraph.front-matter'],
  ['paragraph', 'table', 'paragraph.table'],
  ['paragraph', 'math-block', 'paragraph.math-formula'],
  ['paragraph', 'html-block', 'paragraph.html-block'],
  ['paragraph', 'code-block', 'paragraph.code-fence'],
  ['paragraph', 'block-quote', 'paragraph.quote-block'],
  ['paragraph', 'order-list', 'paragraph.order-list'],
  ['paragraph', 'bullet-list', 'paragraph.bullet-list'],
  ['paragraph', 'task-list', 'paragraph.task-list'],
  ...[1, 2, 3, 4, 5, 6].map((level) => [
    'paragraph',
    `atx-heading ${level}`,
    `paragraph.heading-${level}`
  ])
] as Array<['format' | 'front' | 'paragraph', string, string]>

const darwinBindings = new Map<string, string>(
  actions.map(([surface, _action, command]) => [
    command,
    surface === 'format' ? 'Command+B' : 'Option+Command+P'
  ])
)
darwinBindings.set('format.inline-code', 'Control+Command+C')

const windowsBindings = new Map<string, string>(
  actions.map(([_surface, _action, command]) => [command, 'Ctrl+Shift+K'])
)
windowsBindings.set('paragraph.heading-1', '')

const linuxBindings = new Map<string, string>(
  actions.map(([_surface, _action, command]) => [command, 'Ctrl+Alt+L'])
)
linuxBindings.set('format.inline-code', 'Ctrl+Y')

describe.each([
  ['macOS', darwinBindings, true],
  ['Windows', windowsBindings, false],
  ['Linux', linuxBindings, false]
] as const)('Muya hints on %s', (_name, bindings, isMac) => {
  const resolve = createMuyaShortcutResolvers((id) => bindings.get(id), isMac)

  it.each(actions)('%s / %s follows %s', (surface, action, command) => {
    expect(resolve[surface](action)).toBe(acceleratorToLabel(bindings.get(command) ?? '', isMac))
    if (surface === 'paragraph') expect(resolve.front(action)).toBe(resolve.paragraph(action))
  })
})

it('reads live overrides and clears removed or unbound entries without a default fallback', () => {
  let bindings: Record<string, string> = { 'format.strong': 'Ctrl+Alt+F12' }
  const resolve = createMuyaShortcutResolvers((id) => bindings[id], false)
  expect(resolve.format('strong')).toBe('Ctrl+Alt+F12')
  bindings = { 'format.strong': '' }
  expect(resolve.format('strong')).toBe('')
  bindings = {}
  expect(resolve.format('strong')).toBe('')
  expect(resolve.format('color')).toBe('')
  expect(resolve.paragraph('diagram mermaid')).toBe('')
})

it('omits unbound headings while formatting Ctrl+Y directly', () => {
  expect(
    createMuyaShortcutResolvers((id) => windowsBindings.get(id), false).paragraph('atx-heading 1')
  ).toBe('')
  expect(
    createMuyaShortcutResolvers((id) => linuxBindings.get(id), false).format('inline_code')
  ).toBe('Ctrl+Y')
})
