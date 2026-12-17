import { describe, it, expect } from 'vitest'
import { readFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const tauriConf = JSON.parse(
  readFileSync(path.resolve(__dirname, '../../../src-tauri/tauri.conf.json'), 'utf8')
) as {
  app?: { security?: { csp?: string } }
  bundle?: {
    active?: boolean
    targets?: string[] | string
    resources?: string[]
    fileAssociations?: Array<{ ext: string[]; name: string; mimeType?: string; role?: string }>
    windows?: { nsis?: { installMode?: string } }
  }
}

const EXPECTED_EXTENSIONS = ['md', 'markdown', 'mmd', 'mdown', 'mdtxt', 'mdtext', 'mdx']

describe('Tauri Windows bundle & Markdown file association (src-tauri/tauri.conf.json)', () => {
  it('enables NSIS bundling with per-user/per-machine install mode', () => {
    expect(tauriConf.bundle?.active).toBe(true)
    expect(tauriConf.bundle?.windows?.nsis?.installMode).toBe('both')
  })

  it('registers every Markdown extension in bundle.fileAssociations', () => {
    const associations = tauriConf.bundle?.fileAssociations ?? []
    const mdAssoc = associations.find((a) => a.mimeType === 'text/markdown')
    expect(mdAssoc, 'text/markdown fileAssociation is missing').toBeDefined()
    for (const ext of EXPECTED_EXTENSIONS) {
      expect(mdAssoc?.ext, `.${ext} is not associated`).toContain(ext)
    }
    expect(mdAssoc?.role).toBe('Editor')
  })

  it('does not redundantly bundle ../static/**/* (embedded at compile time in Rust)', () => {
    const resources = tauriConf.bundle?.resources ?? []
    expect(resources).not.toContain('../static/**/*')
  })

  it('allows cross-platform mtasset schemes in CSP and excludes retired mt-sync', () => {
    const csp = tauriConf.app?.security?.csp ?? ''
    expect(csp).toContain('mtasset:')
    expect(csp).toContain('http://mtasset.localhost')
    expect(csp).not.toContain('mt-sync')
  })
})
