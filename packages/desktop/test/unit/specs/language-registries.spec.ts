import { describe, expect, it } from 'vitest'
import fs from 'fs'
import path from 'path'
import { getSupportedLanguages } from '../../../src/common/i18n'
import { getLanguageOptions } from '../../../src/renderer/src/prefComponents/general/config'
import { MUYA_LOCALES } from '../../../src/renderer/src/util/muyaLocale'

/**
 * Adding a UI language means editing several lists that nothing else ties
 * together, and they have drifted twice: `nl` reached the desktop but never the
 * engine locale map (#5499, English editor UI for Dutch users).
 *
 * Each `it` below names the file to edit when it fails.
 */

const DESKTOP_ROOT = path.join(__dirname, '../../..')
const LOCALES_DIR = path.join(DESKTOP_ROOT, 'static/locales')

const localeFileTags = (): string[] =>
  fs
    .readdirSync(LOCALES_DIR)
    .filter(f => f.endsWith('.json') && !f.endsWith('.min.json'))
    .map(f => f.replace('.json', ''))

describe('language registries agree', () => {
  const supported = getSupportedLanguages()

  it('has a non-empty set of supported languages to check', () => {
    expect(supported.length).toBeGreaterThan(0)
  })

  it('ships a locale file for every supported language (static/locales/<tag>.json)', () => {
    expect([...localeFileTags()].sort()).toEqual([...supported].sort())
  })

  it('offers every supported language in Preferences (prefComponents/general/config.ts)', () => {
    const offered = getLanguageOptions().map(option => option.value)
    expect([...offered].sort()).toEqual([...supported].sort())
  })

  it('maps every supported language to an engine locale (util/muyaLocale.ts)', () => {
    expect(Object.keys(MUYA_LOCALES).sort()).toEqual([...supported].sort())
  })

  it('matches Rust backend SUPPORTED_LANGUAGES (src-tauri/src/i18n.rs)', () => {
    const rustI18n = fs.readFileSync(path.join(DESKTOP_ROOT, 'src-tauri/src/i18n.rs'), 'utf8')
    const match = rustI18n.match(/pub const SUPPORTED_LANGUAGES:\s*&\[&str\]\s*=\s*&\[([^\]]+)\]/)
    expect(match, 'SUPPORTED_LANGUAGES not found in src-tauri/src/i18n.rs').not.toBeNull()
    const rustLangs = [...(match?.[1].matchAll(/"([^"]+)"/g) ?? [])].map((m) => m[1])
    expect(rustLangs.sort()).toEqual([...supported].sort())
  })
})
