import { describe, expect, it, vi } from 'vitest'
import inlineFormatIcons from '@muyajs/core/ui/inlineFormatToolbar/config'

vi.mock('@muyajs/core/config', () => ({ isOsx: true }))

describe('macOS inline code shortcut (#3085)', () => {
  it('shows the new macOS shortcut in the floating toolbar', () => {
    expect(inlineFormatIcons.find(icon => icon.type === 'inline_code')?.shortcut).toBe('⌃+⌘+C')
  })
})
