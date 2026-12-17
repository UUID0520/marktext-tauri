import { expect, test } from '@playwright/test'
import * as fs from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import {
  E2E_DATA_DIR,
  type TauriAppHandle,
  getUnexpectedErrors,
  launchTauriApp,
  mtExecuteCommand,
  removeDirWithRetry,
  sleep
} from './tauriHelpers'

const NEEDLE = 'MARKTEXT_TAURI_NEEDLE_LINE_42'

const buildDeepMarkdown = (): string => {
  const lines: string[] = ['# Deep Search Document', '']
  for (let i = 1; i <= 16; i++) {
    lines.push(`Filler paragraph number ${i} before the target line.`)
    lines.push('')
  }
  lines.push(`Target paragraph containing ${NEEDLE} on line 35.`)
  lines.push('')
  lines.push('Trailing paragraph after the search needle.')
  lines.push('')
  return lines.join('\n')
}

test.describe('02 — File open, save, external reload without false conflict, tree & ripgrep search', () => {
  let app: TauriAppHandle | null = null
  let workspaceDir = ''

  test.beforeEach(() => {
    workspaceDir = fs.mkdtempSync(path.join(os.tmpdir(), 'mt-tauri-ws-'))
    fs.copyFileSync(path.join(E2E_DATA_DIR, 'all-blocks.md'), path.join(workspaceDir, 'doc1.md'))

    const notesDir = path.join(workspaceDir, 'notes')
    fs.mkdirSync(notesDir, { recursive: true })
    fs.writeFileSync(path.join(notesDir, 'deep.md'), buildDeepMarkdown(), 'utf8')

    const ignoredDir = path.join(workspaceDir, 'ignored')
    fs.mkdirSync(ignoredDir, { recursive: true })
    fs.writeFileSync(
      path.join(ignoredDir, 'secret.md'),
      '# Ignored Secret\n\nPrivate notes inside ignored folder.\n',
      'utf8'
    )
    fs.writeFileSync(path.join(workspaceDir, '.ignore'), 'ignored/\n', 'utf8')
  })

  test.afterEach(async() => {
    if (app) {
      await app.close()
      app = null
    }
    if (workspaceDir) {
      await removeDirWithRetry(workspaceDir)
      workspaceDir = ''
    }
  })

  test('opens workspace + file, saves edits, auto-reloads disk changes cleanly, and jumps via Find-in-Folder', async() => {
    const doc1Path = path.join(workspaceDir, 'doc1.md')
    app = await launchTauriApp({ args: [workspaceDir, doc1Path] })
    const { page } = app

    const editor = page.locator('.mu-editor')
    await expect(editor).toBeVisible()
    await expect(editor).toContainText('ATX heading level one')
    await expect(editor.locator('table')).toContainText('Ada')

    // Edit doc1.md, save to disk, and confirm the real file updated.
    const firstHeading = editor.locator('h1').first()
    await firstHeading.click()
    await page.keyboard.press('End')
    await page.keyboard.type(' TAURI_EDIT_ONE')

    await mtExecuteCommand(page, 'file.save')
    await expect
      .poll(() => fs.readFileSync(doc1Path, 'utf8'), { timeout: 10_000 })
      .toContain('TAURI_EDIT_ONE')
    await expect(page.locator('.title-bar .save-dot.show')).toHaveCount(0)

    // Wait past watcher's 1300ms self-save suppression window before modifying on disk.
    await sleep(1600)
    fs.writeFileSync(
      doc1Path,
      '# External Disk Heading\n\nUpdated outside MarkText for rawBaseline check.\n',
      'utf8'
    )

    await expect(editor).toContainText('External Disk Heading', { timeout: 15_000 })
    await expect(editor).toContainText('Updated outside MarkText for rawBaseline check.')
    await expect(page.locator('.editor-notifications')).toHaveCount(0)

    // Edit again after auto-reload and save — rawBaseline must prevent a false conflict dialog.
    await editor.locator('h1').first().click()
    await page.keyboard.press('End')
    await page.keyboard.type(' SAVED_AFTER_RELOAD')
    await mtExecuteCommand(page, 'file.save')

    await expect
      .poll(() => fs.readFileSync(doc1Path, 'utf8'), { timeout: 10_000 })
      .toContain('SAVED_AFTER_RELOAD')
    await expect(page.locator('.editor-notifications')).toHaveCount(0)

    // Verify batched sidebar tree renders workspace files and folders.
    const sideBar = page.locator('.side-bar')
    await expect(sideBar).toBeVisible()
    await expect(sideBar.locator('.side-bar-file', { hasText: 'doc1.md' })).toBeVisible()
    await expect(sideBar.locator('.side-bar-folder .folder-name', { hasText: 'notes' })).toBeVisible()

    // Run Find-in-Folder search via ripgrep for the deep needle.
    await mtExecuteCommand(page, 'edit.find-in-folder')
    const searchInput = page.locator('.side-bar-search input.search-input')
    await expect(searchInput).toBeVisible()
    await searchInput.fill(NEEDLE)
    await searchInput.press('Enter')

    const matchRow = page.locator('.search-result-item .matches li', { hasText: NEEDLE }).first()
    await expect(matchRow).toBeVisible({ timeout: 15_000 })
    await matchRow.click()

    // Clicking the match opens notes/deep.md and moves cursor/active block to the needle line.
    await expect(page.locator('.title-bar .filename')).toContainText('deep.md')
    await expect(editor).toContainText(NEEDLE)

    await expect
      .poll(
        async() =>
          await page.evaluate((needle) => {
            const sel = window.getSelection()
            const anchorEl =
              sel?.anchorNode instanceof Element
                ? sel.anchorNode
                : sel?.anchorNode?.parentElement ?? null
            const selectionBlockText = anchorEl?.closest('.mu-paragraph, p, div')?.textContent ?? ''
            const activeBlockText = document.querySelector('.mu-editor .mu-active')?.textContent ?? ''
            return selectionBlockText.includes(needle) || activeBlockText.includes(needle)
          }, NEEDLE),
        { timeout: 10_000 }
      )
      .toBe(true)

    const { consoleErrors, pageErrors } = getUnexpectedErrors(app.errors)
    expect(pageErrors).toEqual([])
    expect(consoleErrors).toEqual([])
  })
})
