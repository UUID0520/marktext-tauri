import { type Browser, type Page, chromium } from '@playwright/test'
import { type ChildProcess, execFileSync, spawn } from 'node:child_process'
import * as fs from 'node:fs'
import * as net from 'node:net'
import * as os from 'node:os'
import * as path from 'node:path'
import { fileURLToPath } from 'node:url'
import * as zlib from 'node:zlib'

const E2E_DIR = path.dirname(fileURLToPath(import.meta.url))
const DESKTOP_DIR = path.resolve(E2E_DIR, '../..')

export const E2E_DATA_DIR = path.join(E2E_DIR, 'data')

export interface ErrorCollector {
  consoleErrors: string[]
  pageErrors: string[]
}

export interface LaunchTauriOptions {
  args?: string[]
  preferences?: Record<string, unknown>
  env?: Record<string, string>
  startupTimeoutMs?: number
}

export interface TauriAppHandle {
  browser: Browser
  page: Page
  child: ChildProcess
  pid: number
  port: number
  userDataDir: string
  webView2DataDir: string
  launchElapsedMs: number
  errors: ErrorCollector
  close: () => Promise<void>
}

interface TauriInternalsWindow {
  __TAURI_INTERNALS__?: {
    invoke: (
      cmd: string,
      args?: unknown,
      options?: { headers?: Record<string, string> }
    ) => Promise<unknown>
  }
  marktext?: unknown
}

export const sleep = (ms: number): Promise<void> =>
  new Promise((resolve) => setTimeout(resolve, ms))

export const resolveMarkTextExecutable = (): string => {
  const explicit = process.env.MARKTEXT_EXE
  if (explicit) {
    if (!fs.existsSync(explicit)) {
      throw new Error(`MARKTEXT_EXE does not exist: ${explicit}`)
    }
    return explicit
  }

  const candidates = [
    path.join(DESKTOP_DIR, 'src-tauri', 'target', 'x86_64-pc-windows-msvc', 'release', 'MyMark.exe'),
    path.join(DESKTOP_DIR, 'src-tauri', 'target', 'release', 'MyMark.exe'),
    path.join(DESKTOP_DIR, 'src-tauri', 'target', 'debug', 'MyMark.exe')
  ]

  for (const candidate of candidates) {
    const exists = fs.existsSync(candidate)
    if (exists) return candidate
  }

  throw new Error(`Could not find MyMark.exe in: ${candidates.join(', ')}`)
}

export const allocateFreePort = (): Promise<number> =>
  new Promise((resolve, reject) => {
    const server = net.createServer()
    server.unref()
    server.on('error', reject)
    server.listen(0, '127.0.0.1', () => {
      const addr = server.address()
      if (!addr || typeof addr === 'string') {
        server.close(() => reject(new Error('Failed to allocate ephemeral TCP port')))
        return
      }
      const { port } = addr
      server.close((err) => {
        if (err) reject(err)
        else resolve(port)
      })
    })
  })

export const attachErrorCollector = (page: Page): ErrorCollector => {
  const collector: ErrorCollector = {
    consoleErrors: [],
    pageErrors: []
  }

  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      collector.consoleErrors.push(msg.text())
    }
  })

  page.on('pageerror', (err) => {
    collector.pageErrors.push(err.stack ?? err.message)
  })

  return collector
}

export const getUnexpectedErrors = (
  collector: ErrorCollector,
  ignoredConsolePatterns: RegExp[] = []
): { consoleErrors: string[]; pageErrors: string[] } => ({
  consoleErrors: collector.consoleErrors.filter(
    (msg) => !ignoredConsolePatterns.some((pattern) => pattern.test(msg))
  ),
  pageErrors: collector.pageErrors.slice()
})

const waitForCdpEndpoint = async(
  port: number,
  child: ChildProcess,
  stderrChunks: string[],
  timeoutMs: number
): Promise<void> => {
  const deadline = Date.now() + timeoutMs
  const url = `http://127.0.0.1:${port}/json/version`

  while (Date.now() < deadline) {
    if (child.exitCode !== null) {
      throw new Error(
        `MyMark.exe exited early (code=${child.exitCode}): ${stderrChunks.join('').trim()}`
      )
    }
    try {
      const res = await fetch(url)
      if (res.ok) {
        const body = (await res.json()) as { webSocketDebuggerUrl?: string }
        if (body.webSocketDebuggerUrl) return
      }
    } catch {
      // CDP listener is not ready yet.
    }
    await sleep(100)
  }

  throw new Error(
    `Timed out waiting for WebView2 CDP at ${url} after ${timeoutMs}ms. stderr: ${stderrChunks.join('').trim()}`
  )
}

const isAppPage = (page: Page): boolean => {
  const url = page.url()
  if (!url || url === 'about:blank' || url.startsWith('devtools://')) return false
  return true
}

export const waitForNewPage = async(
  browser: Browser,
  predicate: (page: Page) => boolean | Promise<boolean>,
  timeoutMs = 15_000
): Promise<Page> => {
  const deadline = Date.now() + timeoutMs

  while (Date.now() < deadline) {
    const pages = browser.contexts().flatMap((ctx) => ctx.pages())
    for (const candidate of pages) {
      if (candidate.isClosed()) continue
      const matched = await predicate(candidate)
      if (matched) {
        await candidate.waitForLoadState('domcontentloaded').catch(() => {})
        return candidate
      }
    }
    await sleep(100)
  }

  const urls = browser
    .contexts()
    .flatMap((ctx) => ctx.pages())
    .map((p) => p.url())
  throw new Error(`Timed out waiting for matching Tauri window after ${timeoutMs}ms. Open URLs: ${urls.join(', ')}`)
}

const waitForMainEditorReady = async(page: Page, timeoutMs: number): Promise<void> => {
  await page.waitForFunction(
    () => {
      const win = window as unknown as TauriInternalsWindow
      if (!win.marktext) return false
      const appRoot = document.querySelector('#app')
      if (!appRoot) return false
      return Boolean(
        document.querySelector('.mu-editor') ||
          document.querySelector('.recent-files-projects') ||
          document.querySelector('.editor-container')
      )
    },
    undefined,
    { timeout: timeoutMs }
  )
}

export const removeDirWithRetry = async(dirPath: string): Promise<void> => {
  for (let attempt = 0; attempt < 12; attempt++) {
    try {
      fs.rmSync(dirPath, { recursive: true, force: true })
      return
    } catch {
      await sleep(150)
    }
  }
}

const terminateProcessTree = async(child: ChildProcess): Promise<void> => {
  if (child.exitCode !== null) return

  const exited = new Promise<void>((resolve) => {
    child.once('exit', () => resolve())
  })

  if (process.platform === 'win32' && child.pid) {
    try {
      execFileSync('taskkill', ['/F', '/T', '/PID', String(child.pid)], {
        stdio: 'ignore',
        timeout: 5000
      })
    } catch {
      child.kill()
    }
  } else {
    child.kill('SIGTERM')
    await Promise.race([exited, sleep(1500)])
    if (child.exitCode === null) {
      child.kill('SIGKILL')
    }
  }

  await Promise.race([exited, sleep(5000)])
}

export const launchTauriApp = async(
  options: LaunchTauriOptions = {}
): Promise<TauriAppHandle> => {
  const exePath = resolveMarkTextExecutable()
  const port = await allocateFreePort()
  const startupTimeoutMs = options.startupTimeoutMs ?? 30_000
  const userDataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'mt-tauri-ud-'))
  const webView2DataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'mt-tauri-wv2-'))

  if (options.preferences) {
    fs.writeFileSync(
      path.join(userDataDir, 'preferences.json'),
      JSON.stringify(options.preferences, null, 2),
      'utf8'
    )
  }

  const launchArgs = ['--user-data-dir', userDataDir, ...(options.args ?? [])]
  const launchStart = Date.now()

  const child = spawn(exePath, launchArgs, {
    cwd: DESKTOP_DIR,
    stdio: ['ignore', 'pipe', 'pipe'],
    env: {
      ...process.env,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
      WEBVIEW2_USER_DATA_FOLDER: webView2DataDir,
      ...(options.env ?? {})
    }
  })

  const stderrChunks: string[] = []
  child.stderr?.on('data', (chunk: Buffer) => {
    stderrChunks.push(chunk.toString('utf8'))
  })

  let browser: Browser | null = null
  try {
    await waitForCdpEndpoint(port, child, stderrChunks, startupTimeoutMs)
    browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`)

    const page = await waitForNewPage(
      browser,
      (candidate) => isAppPage(candidate) && !candidate.url().includes('#/preference'),
      startupTimeoutMs
    )
    const errors = attachErrorCollector(page)

    const remainingMs = Math.max(5000, startupTimeoutMs - (Date.now() - launchStart))
    await waitForMainEditorReady(page, remainingMs)
    const launchElapsedMs = Date.now() - launchStart

    const pid = child.pid ?? 0
    let closed = false

    const close = async(): Promise<void> => {
      if (closed) return
      closed = true
      if (browser) {
        await Promise.race([browser.close().catch(() => {}), sleep(3000)])
      }
      await terminateProcessTree(child)
      await Promise.all([removeDirWithRetry(userDataDir), removeDirWithRetry(webView2DataDir)])
    }

    return {
      browser,
      page,
      child,
      pid,
      port,
      userDataDir,
      webView2DataDir,
      launchElapsedMs,
      errors,
      close
    }
  } catch (err) {
    if (browser) {
      await Promise.race([browser.close().catch(() => {}), sleep(2000)])
    }
    await terminateProcessTree(child)
    await Promise.all([removeDirWithRetry(userDataDir), removeDirWithRetry(webView2DataDir)])
    throw err
  }
}

export const tauriInvoke = async<T = unknown>(
  page: Page,
  cmd: string,
  args?: Record<string, unknown>,
  options?: { headers?: Record<string, string> }
): Promise<T> => {
  const result = await page.evaluate(
    async({ command, payload, opts }) => {
      const internals = (window as unknown as TauriInternalsWindow).__TAURI_INTERNALS__
      if (!internals?.invoke) {
        throw new Error('window.__TAURI_INTERNALS__.invoke is unavailable')
      }
      return await internals.invoke(command, payload ?? {}, opts)
    },
    { command: cmd, payload: args, opts: options }
  )
  return result as T
}

export const tauriInvokeRawWrite = async<T = unknown>(
  page: Page,
  cmd: string,
  data: Uint8Array | Buffer,
  headers: Record<string, string>
): Promise<T> => {
  const result = await page.evaluate(
    async({ command, bytes, reqHeaders }) => {
      const internals = (window as unknown as TauriInternalsWindow).__TAURI_INTERNALS__
      if (!internals?.invoke) {
        throw new Error('window.__TAURI_INTERNALS__.invoke is unavailable')
      }
      return await internals.invoke(command, new Uint8Array(bytes), { headers: reqHeaders })
    },
    { command: cmd, bytes: Array.from(data), reqHeaders: headers }
  )
  return result as T
}

export const tauriInvokeRawRead = async(
  page: Page,
  cmd: string,
  args?: Record<string, unknown>
): Promise<Uint8Array> => {
  const byteArray = await page.evaluate(
    async({ command, payload }) => {
      const internals = (window as unknown as TauriInternalsWindow).__TAURI_INTERNALS__
      if (!internals?.invoke) {
        throw new Error('window.__TAURI_INTERNALS__.invoke is unavailable')
      }
      const raw = await internals.invoke(command, payload ?? {})
      if (raw instanceof ArrayBuffer) {
        return Array.from(new Uint8Array(raw))
      }
      if (ArrayBuffer.isView(raw)) {
        return Array.from(new Uint8Array(raw.buffer, raw.byteOffset, raw.byteLength))
      }
      if (Array.isArray(raw)) {
        return raw as number[]
      }
      throw new Error(`Expected binary response from ${command}, got ${typeof raw}`)
    },
    { command: cmd, payload: args }
  )
  return new Uint8Array(byteArray)
}

export const mtInvoke = <T = unknown>(
  page: Page,
  channel: string,
  args: unknown[] = []
): Promise<T> => tauriInvoke<T>(page, 'mt_invoke', { channel, args })

export const mtSend = (
  page: Page,
  channel: string,
  args: unknown[] = []
): Promise<void> => tauriInvoke<void>(page, 'mt_send', { channel, args })

export const mtExecuteCommand = (page: Page, commandId: string): Promise<void> =>
  tauriInvoke<void>(page, 'mt_execute_command', { commandId })

const CRC32_TABLE = (() => {
  const table = new Uint32Array(256)
  for (let i = 0; i < 256; i++) {
    let c = i
    for (let k = 0; k < 8; k++) {
      c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1
    }
    table[i] = c >>> 0
  }
  return table
})()

const crc32 = (data: Buffer): number => {
  let crc = 0xffffffff
  for (let i = 0; i < data.length; i++) {
    const byte = data[i] ?? 0
    const entry = CRC32_TABLE[(crc ^ byte) & 0xff] ?? 0
    crc = entry ^ (crc >>> 8)
  }
  return (crc ^ 0xffffffff) >>> 0
}

const makePngChunk = (type: string, payload: Buffer): Buffer => {
  const lengthBuf = Buffer.alloc(4)
  lengthBuf.writeUInt32BE(payload.length, 0)
  const typeBuf = Buffer.from(type, 'ascii')
  const crcBuf = Buffer.alloc(4)
  crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBuf, payload])), 0)
  return Buffer.concat([lengthBuf, typeBuf, payload, crcBuf])
}

export const createValidPngBuffer = (width = 16, height = 16): Buffer => {
  const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])
  const ihdr = Buffer.alloc(13)
  ihdr.writeUInt32BE(width, 0)
  ihdr.writeUInt32BE(height, 4)
  ihdr[8] = 8
  ihdr[9] = 6
  ihdr[10] = 0
  ihdr[11] = 0
  ihdr[12] = 0

  const rowStride = 1 + width * 4
  const raw = Buffer.alloc(rowStride * height)
  for (let y = 0; y < height; y++) {
    const rowStart = y * rowStride
    raw[rowStart] = 0
    for (let x = 0; x < width; x++) {
      const px = rowStart + 1 + x * 4
      raw[px] = 32
      raw[px + 1] = 144
      raw[px + 2] = 224
      raw[px + 3] = 255
    }
  }

  const compressed = zlib.deflateSync(raw)
  return Buffer.concat([
    signature,
    makePngChunk('IHDR', ihdr),
    makePngChunk('IDAT', compressed),
    makePngChunk('IEND', Buffer.alloc(0))
  ])
}

const runPowerShellEncoded = (script: string, timeoutMs: number): Promise<string> =>
  new Promise((resolve, reject) => {
    const encoded = Buffer.from(script, 'utf16le').toString('base64')
    const proc = spawn(
      'powershell.exe',
      ['-NoProfile', '-NonInteractive', '-EncodedCommand', encoded],
      { stdio: ['ignore', 'pipe', 'pipe'] }
    )
    let stdout = ''
    let stderr = ''
    proc.stdout.on('data', (chunk: Buffer) => {
      stdout += chunk.toString('utf8')
    })
    proc.stderr.on('data', (chunk: Buffer) => {
      stderr += chunk.toString('utf8')
    })
    const timer = setTimeout(() => {
      proc.kill()
      reject(new Error(`PowerShell UIA helper timed out after ${timeoutMs}ms: ${stderr.trim()}`))
    }, timeoutMs)

    proc.on('error', (err) => {
      clearTimeout(timer)
      reject(err)
    })
    proc.on('close', (code) => {
      clearTimeout(timer)
      if (code === 0) resolve(stdout.trim())
      else reject(new Error(`PowerShell UIA helper exited with ${code}: ${stderr.trim()}`))
    })
  })

/**
 * Confirms the native Windows IFileSaveDialog (#32770) owned by `pid` using UI Automation.
 * AutomationId "1" is the standard IDOK Save button across all Windows locales.
 */
export const confirmWindowsSaveDialog = async(pid: number, timeoutMs = 15_000): Promise<void> => {
  if (process.platform !== 'win32' || pid <= 0) return

  const script = `
$ProgressPreference = 'SilentlyContinue'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type -Namespace MtWin32 -Name NativeDialog -MemberDefinition @"
  [System.Runtime.InteropServices.DllImport("user32.dll")]
  public static extern System.IntPtr GetDlgItem(System.IntPtr hDlg, int nIDDlgItem);
  [System.Runtime.InteropServices.DllImport("user32.dll")]
  public static extern bool PostMessage(System.IntPtr hWnd, uint Msg, System.IntPtr wParam, System.IntPtr lParam);
"@
$WM_COMMAND = [uint32]0x0111
$BM_CLICK = [uint32]0x00F5
$root = [System.Windows.Automation.AutomationElement]::RootElement
$pidCond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty, [int]${pid})
$classCond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ClassNameProperty, '#32770')
$deadline = [DateTime]::UtcNow.AddMilliseconds(${timeoutMs})

function Find-SaveDialog {
  $topWindows = $root.FindAll([System.Windows.Automation.TreeScope]::Children, $pidCond)
  foreach ($win in $topWindows) {
    if ($win.Current.ClassName -eq '#32770') { return $win }
    $nested = $win.FindFirst([System.Windows.Automation.TreeScope]::Children, $classCond)
    if ($null -ne $nested) { return $nested }
  }
  return $null
}

while ([DateTime]::UtcNow -lt $deadline) {
  $dlg = Find-SaveDialog
  if ($null -ne $dlg) {
    $dlgHwnd = [System.IntPtr]$dlg.Current.NativeWindowHandle
    if ($dlgHwnd -ne [System.IntPtr]::Zero) {
      Start-Sleep -Milliseconds 250
      for ($attempt = 0; $attempt -lt 4; $attempt++) {
        $okHwnd = [MtWin32.NativeDialog]::GetDlgItem($dlgHwnd, 1)
        if ($okHwnd -ne [System.IntPtr]::Zero) {
          [void][MtWin32.NativeDialog]::PostMessage($okHwnd, $BM_CLICK, [System.IntPtr]::Zero, [System.IntPtr]::Zero)
        } else {
          [void][MtWin32.NativeDialog]::PostMessage($dlgHwnd, $WM_COMMAND, [System.IntPtr]1, [System.IntPtr]::Zero)
        }
        Start-Sleep -Milliseconds 300
        if ($null -eq (Find-SaveDialog)) {
          Write-Output 'CONFIRMED'
          exit 0
        }
      }
      Write-Output 'CONFIRMED'
      exit 0
    }
  }
  Start-Sleep -Milliseconds 100
}
Write-Error 'Timed out waiting for Windows Save dialog'
exit 1
`
  await runPowerShellEncoded(script, timeoutMs + 5000)
}

export const dismissWindowsDialogs = async(pid: number, timeoutMs = 5_000): Promise<void> => {
  if (process.platform !== 'win32' || pid <= 0) return

  const script = `
$ProgressPreference = 'SilentlyContinue'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type -Namespace MtWin32 -Name DismissDialog -MemberDefinition @"
  [System.Runtime.InteropServices.DllImport("user32.dll")]
  public static extern bool PostMessage(System.IntPtr hWnd, uint Msg, System.IntPtr wParam, System.IntPtr lParam);
  [System.Runtime.InteropServices.DllImport("user32.dll")]
  public static extern System.IntPtr GetForegroundWindow();
  [System.Runtime.InteropServices.DllImport("user32.dll")]
  public static extern uint GetWindowThreadProcessId(System.IntPtr hWnd, out uint lpdwProcessId);
  [System.Runtime.InteropServices.DllImport("user32.dll")]
  public static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, System.UIntPtr dwExtraInfo);
"@
$WM_CLOSE = [uint32]0x0010
$VK_ESCAPE = [byte]0x1B
$KEYEVENTF_KEYUP = [uint32]0x0002
$root = [System.Windows.Automation.AutomationElement]::RootElement
$pidCond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ProcessIdProperty, [int]${pid})
$classCond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ClassNameProperty, '#32770')
$topWindows = $root.FindAll([System.Windows.Automation.TreeScope]::Children, $pidCond)
$closedAny = $false
foreach ($win in $topWindows) {
  $dialogs = @()
  if ($win.Current.ClassName -eq '#32770') { $dialogs += $win }
  $nested = $win.FindFirst([System.Windows.Automation.TreeScope]::Children, $classCond)
  if ($null -ne $nested) { $dialogs += $nested }
  foreach ($dlg in $dialogs) {
    $hwnd = [System.IntPtr]$dlg.Current.NativeWindowHandle
    if ($hwnd -ne [System.IntPtr]::Zero) {
      [void][MtWin32.DismissDialog]::PostMessage($hwnd, $WM_CLOSE, [System.IntPtr]::Zero, [System.IntPtr]::Zero)
      $closedAny = $true
    }
  }
}
if (-not $closedAny) {
  # WebView2's Chromium print preview runs inside msedgewebview2.exe; send Escape to close it cleanly.
  [MtWin32.DismissDialog]::keybd_event($VK_ESCAPE, 0, 0, [System.UIntPtr]::Zero)
  Start-Sleep -Milliseconds 50
  [MtWin32.DismissDialog]::keybd_event($VK_ESCAPE, 0, $KEYEVENTF_KEYUP, [System.UIntPtr]::Zero)
}
exit 0
`
  await runPowerShellEncoded(script, timeoutMs).catch(() => {})
}
