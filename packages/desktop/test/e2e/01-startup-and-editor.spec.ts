import { expect, test } from '@playwright/test'
import {
  type TauriAppHandle,
  getUnexpectedErrors,
  launchTauriApp,
  mtExecuteCommand
} from './tauriHelpers'

interface TauriBootPayload {
  preferences?: Record<string, unknown>
  language?: unknown
  keybindings?: Record<string, unknown>
}

interface BootInfoProbe {
  hasTauriInternals: boolean
  hasElectron: boolean
  hasDesktop: boolean
  hasProcess: boolean
  hasPreferences: boolean
  language: string
  keybindingCount: number
}

interface CodeMirrorHostElement extends HTMLElement {
  CodeMirror?: {
    getValue: () => string
    lastLine: () => number
    getLine: (line: number) => string
    setCursor: (line: number, ch: number) => void
    focus: () => void
  }
}

test.describe('01 — Startup, runtime isolation, editor modes, and lazy modals', () => {
  let app: TauriAppHandle | null = null

  test.afterEach(async() => {
    if (app) {
      await app.close()
      app = null
    }
  })

  test('cold starts cleanly with native Tauri runtime, WYSIWYG/Source/Reading modes, and lazy dialogs', async() => {
    app = await launchTauriApp({
      preferences: { language: 'en', autoPairMarkdownSyntax: false }
    })
    const { page } = app

    console.log(`[01-startup] Cold startup latency: ${app.launchElapsedMs}ms`)
    expect(app.launchElapsedMs).toBeLessThan(15_000)

    const runtime = await page.evaluate((): BootInfoProbe => {
      const win = window as unknown as Record<string, unknown>
      const boot = win.__MARKTEXT_TAURI_BOOT__ as TauriBootPayload | undefined
      return {
        hasTauriInternals: '__TAURI_INTERNALS__' in window,
        hasElectron: 'electron' in window,
        hasDesktop: 'desktop' in window,
        hasProcess: 'process' in window,
        hasPreferences: Boolean(boot?.preferences && typeof boot.preferences === 'object'),
        language: typeof boot?.language === 'string' ? boot.language : '',
        keybindingCount:
          boot?.keybindings && typeof boot.keybindings === 'object'
            ? Object.keys(boot.keybindings).length
            : 0
      }
    })

    expect(runtime.hasTauriInternals).toBe(true)
    expect(runtime.hasElectron).toBe(false)
    expect(runtime.hasDesktop).toBe(false)
    expect(runtime.hasProcess).toBe(false)
    expect(runtime.hasPreferences).toBe(true)
    expect(runtime.language.length).toBeGreaterThan(0)
    expect(runtime.keybindingCount).toBeGreaterThan(0)

    await expect(page.locator('.title-bar[data-tauri-drag-region]')).toBeVisible()

    const editor = page.locator('.mu-editor')
    await expect(editor).toBeVisible()
    await editor.click()

    await page.keyboard.type('# Hello Tauri')
    await page.keyboard.press('Enter')
    await page.keyboard.type('Paragraph with **bold text** here.')
    await page.keyboard.press('Enter')
    await page.keyboard.type('- First bullet')
    await page.keyboard.press('Enter')
    await page.keyboard.type('Second bullet')
    await page.keyboard.press('Enter')
    await page.keyboard.press('Enter')

    await expect(editor.locator('h1')).toContainText('Hello Tauri')
    await expect(editor.locator('strong')).toContainText('bold text')
    await expect(editor.locator('ul.mu-bullet-list > li')).toHaveCount(2)

    await mtExecuteCommand(page, 'paragraph.table')
    const tableDialog = page.locator('.ag-insert-table-dialog')
    await expect(tableDialog).toBeVisible()
    await tableDialog.locator('.el-button--primary').click()
    await expect(tableDialog).toBeHidden()
    await expect(editor.locator('table')).toBeVisible()

    await mtExecuteCommand(page, 'edit.create-paragraph')
    await page.keyboard.type('```js')
    await page.keyboard.press('Enter')
    await page.keyboard.type('const tauriReady = true')
    await expect(editor.locator('pre')).toContainText('const tauriReady = true')

    // Toggle into lazy-loaded CodeMirror Source-Code mode and edit there.
    await mtExecuteCommand(page, 'view.source-code-mode')
    const cmRoot = page.locator('.CodeMirror')
    await expect(cmRoot).toBeVisible()

    const sourceBefore = await page.evaluate(() => {
      const host = document.querySelector<CodeMirrorHostElement>('.CodeMirror')
      return host?.CodeMirror?.getValue() ?? ''
    })
    expect(sourceBefore).toContain('# Hello Tauri')
    expect(sourceBefore).toContain('**bold text**')
    expect(sourceBefore).toContain('const tauriReady = true')
    expect(sourceBefore).toContain('|')

    await page.evaluate(() => {
      const host = document.querySelector<CodeMirrorHostElement>('.CodeMirror')
      const cm = host?.CodeMirror
      if (!cm) throw new Error('CodeMirror instance missing')
      const last = cm.lastLine()
      const lineText = cm.getLine(last) ?? ''
      cm.focus()
      cm.setCursor(last, lineText.length)
    })
    await page.keyboard.press('Enter')
    await page.keyboard.press('Enter')
    await page.keyboard.type('Synced from CodeMirror')

    // Toggle back to WYSIWYG and verify the source edit round-tripped.
    await mtExecuteCommand(page, 'view.source-code-mode')
    await expect(cmRoot).toHaveCount(0)
    await expect(editor).toBeVisible()
    await expect(editor).toContainText('Synced from CodeMirror')

    // Toggle Reading mode on and back off.
    await expect(editor).toHaveAttribute('contenteditable', 'true')
    await mtExecuteCommand(page, 'view.read-only-mode')
    await expect(editor).toHaveAttribute('contenteditable', 'false')
    await expect(editor).toHaveClass(/mu-read-only/)

    await mtExecuteCommand(page, 'view.read-only-mode')
    await expect(editor).toHaveAttribute('contenteditable', 'true')
    await expect(editor).not.toHaveClass(/mu-read-only/)

    // Lazy-loaded Command Palette modal.
    await mtExecuteCommand(page, 'view.command-palette')
    const paletteInput = page.locator('.command-palette input.search')
    await expect(paletteInput).toBeVisible()
    await paletteInput.click()
    await paletteInput.pressSequentially('Source Code')
    const paletteItems = page.locator('.command-palette .command-item')
    await expect(paletteItems.first()).toBeVisible()
    await expect(paletteItems.first()).toContainText(/source code/i)
    await page.keyboard.press('Escape')
    await expect(paletteInput).toBeHidden()

    // Lazy-loaded About dialog.
    await mtExecuteCommand(page, 'help.about')
    const aboutDialog = page.locator('.about-dialog .el-dialog')
    await expect(aboutDialog).toBeVisible()
    await expect(aboutDialog.locator('.title')).toHaveText('MyMark')
    await expect(aboutDialog.locator('.text').first()).toContainText(/\d+\.\d+\.\d+/)
    await page.keyboard.press('Escape')
    await expect(aboutDialog).toBeHidden()

    const { consoleErrors, pageErrors } = getUnexpectedErrors(app.errors)
    expect(pageErrors).toEqual([])
    expect(consoleErrors).toEqual([])
  })
})
