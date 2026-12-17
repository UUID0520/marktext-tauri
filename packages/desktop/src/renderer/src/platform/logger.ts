import { invoke } from '@tauri-apps/api/core'
import { isTauriRuntime } from './runtime'

export type LogLevel = 'error' | 'warn' | 'info' | 'verbose' | 'debug' | 'silly'

export interface TransportConfig {
  level?: LogLevel | false
  [key: string]: unknown
}

export interface ScopedLogger {
  error: (...args: unknown[]) => void
  warn: (...args: unknown[]) => void
  info: (...args: unknown[]) => void
  verbose: (...args: unknown[]) => void
  debug: (...args: unknown[]) => void
  silly: (...args: unknown[]) => void
  log: (...args: unknown[]) => void
}

export interface PlatformLogger extends ScopedLogger {
  scope: (label: string) => ScopedLogger
  initialize: (_options?: unknown) => void
  transports: {
    file: TransportConfig
    console: TransportConfig
  }
}

const LEVEL_WEIGHT: Record<LogLevel, number> = {
  error: 0,
  warn: 1,
  info: 2,
  verbose: 3,
  debug: 4,
  silly: 5
}

const transports: PlatformLogger['transports'] = {
  file: { level: 'info' },
  console: { level: 'info' }
}

const serializeLogArg = (arg: unknown): unknown => {
  if (arg instanceof Error) {
    return {
      name: arg.name,
      message: arg.message,
      stack: arg.stack
    }
  }
  if (arg === null || typeof arg !== 'object') {
    return arg
  }
  try {
    return JSON.parse(JSON.stringify(arg)) as unknown
  } catch {
    return String(arg)
  }
}

const shouldWriteConsole = (level: LogLevel): boolean => {
  const configured = transports.console.level
  if (configured === false) return false
  const threshold = configured ?? 'info'
  return LEVEL_WEIGHT[level] <= LEVEL_WEIGHT[threshold]
}

const forwardToTauri = (level: LogLevel, args: unknown[]): void => {
  if (!isTauriRuntime()) return
  if (level !== 'error' && level !== 'warn') return
  const payload = [level, ...args.map(serializeLogArg)]
  void invoke('mt_send', { channel: 'mt::log', args: payload }).catch(() => {})
}

const emitLog = (level: LogLevel, args: unknown[]): void => {
  if (shouldWriteConsole(level)) {
    const method =
      level === 'error'
        ? console.error
        : level === 'warn'
          ? console.warn
          : level === 'debug' || level === 'silly'
            ? console.debug
            : console.info
    method(...args)
  }
  forwardToTauri(level, args)
}

// Arrow properties stay bound when callers detach handlers like `const fn = log.error`.
const error = (...args: unknown[]): void => emitLog('error', args)
const warn = (...args: unknown[]): void => emitLog('warn', args)
const info = (...args: unknown[]): void => emitLog('info', args)
const verbose = (...args: unknown[]): void => emitLog('verbose', args)
const debug = (...args: unknown[]): void => emitLog('debug', args)
const silly = (...args: unknown[]): void => emitLog('silly', args)
const writeLog = (...args: unknown[]): void => emitLog('info', args)

const scope = (label: string): ScopedLogger => {
  const prefix = `[${label}]`
  return {
    error: (...args: unknown[]) => emitLog('error', [prefix, ...args]),
    warn: (...args: unknown[]) => emitLog('warn', [prefix, ...args]),
    info: (...args: unknown[]) => emitLog('info', [prefix, ...args]),
    verbose: (...args: unknown[]) => emitLog('verbose', [prefix, ...args]),
    debug: (...args: unknown[]) => emitLog('debug', [prefix, ...args]),
    silly: (...args: unknown[]) => emitLog('silly', [prefix, ...args]),
    log: (...args: unknown[]) => emitLog('info', [prefix, ...args])
  }
}

export const log: PlatformLogger = {
  error,
  warn,
  info,
  verbose,
  debug,
  silly,
  log: writeLog,
  scope,
  initialize: () => {},
  transports
}

export default log
