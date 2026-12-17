import { bootInfo, env, isTauriRuntime, log, sendChannel } from '@/platform'
import { logger as muyaLogger } from '@muyajs/core'
import RendererPaths from './node/paths'

let exceptionLogger: (s: unknown) => void = (s) => console.error(s)

const configureLogger = (): void => {
  const runtimeNodeEnv =
    !isTauriRuntime() && typeof process !== 'undefined' && process.env?.NODE_ENV
      ? process.env.NODE_ENV
      : env.NODE_ENV
  const isDev = runtimeNodeEnv === 'development'
  log.transports.console.level = isDev ? 'info' : false
  exceptionLogger = log.error
  muyaLogger.setSink((level, ...args) => {
    if (level === 'warn' || level === 'error') {
      log[level]('[muya]', ...args)
    }
  })
}

interface UrlArgs {
  type: string | null
  debug: boolean
  userDataPath: string | null
  windowId: number
  initialState: {
    codeFontFamily: string | null
    codeFontSize: string | null
    hideScrollbar: boolean
    theme: string | null
    titleBarStyle: string | null
  }
}

const parseUrlArgs = (): UrlArgs => {
  const bootQuery = bootInfo.urlQuery
  const params = new URLSearchParams(window.location.search || (bootQuery ? `?${bootQuery}` : ''))
  const codeFontFamily = params.get('cff')
  const codeFontSize = params.get('cfs')
  const debug = params.get('debug') === '1'
  const hideScrollbar = params.get('hsb') === '1'
  const theme = params.get('theme')
  const titleBarStyle = params.get('tbs')
  const userDataPath = params.get('udp')
  const widRaw = params.get('wid')
  const windowId = widRaw === null || widRaw === '' ? Number.NaN : Number(widRaw)
  const type = params.get('type')

  if (Number.isNaN(windowId)) {
    throw new Error('Error while parsing URL arguments: windowId!')
  }

  return {
    type,
    debug,
    userDataPath,
    windowId,
    initialState: {
      codeFontFamily,
      codeFontSize,
      hideScrollbar,
      theme,
      titleBarStyle
    }
  }
}

/** Ignore known CodeMirror measurement races during transient document/display updates. */
const isCodeMirrorRaceCondition = (error: Error | null | undefined): boolean => {
  if (!error || !error.stack) return false

  // CodeMirror internal error when line measurement data is unavailable during mouse click
  // This happens when the document state is out of sync with the display during rapid changes
  const isMapOnUndefined = error.message === "Cannot read properties of undefined (reading 'map')"
  const isInPrepareMeasure = error.stack.includes('prepareMeasureForLine')
  const isInCoordsChar = error.stack.includes('coordsChar') || error.stack.includes('posFromMouse')

  return isMapOnUndefined && isInPrepareMeasure && isInCoordsChar
}

const handleRendererError = (event: ErrorEvent | PromiseRejectionEvent | Event): void => {
  const errorEvent = event as ErrorEvent
  if (errorEvent.error) {
    if (isCodeMirrorRaceCondition(errorEvent.error)) {
      console.warn('Suppressed non-fatal CodeMirror race condition:', errorEvent.error.message)
      return
    }

    const { message, name, stack } = errorEvent.error
    const copy = {
      message,
      name,
      stack
    }

    exceptionLogger(errorEvent.error)

    sendChannel('mt::handle-renderer-error', copy)
  } else {
    console.error(event)
  }
}

const bootstrapRenderer = (): void => {
  window.addEventListener('error', handleRendererError)
  window.addEventListener('unhandledrejection', handleRendererError)

  const { debug, initialState, userDataPath, windowId, type } = parseUrlArgs()
  // RendererPaths throws when userDataPath is missing; preserve that runtime check.
  const rendererPaths = new RendererPaths(userDataPath as string)
  const marktext = {
    initialState,
    env: {
      debug,
      paths: rendererPaths,
      windowId,
      type
    },
    paths: rendererPaths
  }
  window.marktext = marktext as unknown as Window['marktext']

  configureLogger()
}

export default bootstrapRenderer
