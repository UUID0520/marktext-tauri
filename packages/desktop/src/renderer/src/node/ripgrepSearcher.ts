// Preserve the cancellable FileSearcher/TextSearcher surface while delegating execution to the backend via IPC.

import { isTauriRuntime, rgPath, ripgrepAPI, type EventSubscription } from '@/platform'
import { deepClone } from '../util'

export type RipgrepMode = 'text' | 'files'

export interface RipgrepSearchOptions {
  didMatch?: (payload: unknown) => void
  didSearchPaths?: (num: unknown) => void
  [key: string]: unknown
}

export interface CancellableSearch extends Promise<void> {
  cancel: () => void
}

interface StartArgs {
  mode: RipgrepMode
  directories: unknown
  pattern: unknown
  options: RipgrepSearchOptions
}

interface RipgrepPayloadEnvelope {
  searchId: string
  payload?: unknown
  result?: unknown
  results?: unknown[]
  num?: unknown
  error?: string
}

let nextId = 1
const genId = (): string => `rg-${Date.now()}-${nextId++}`

const startSearch = ({ mode, directories, pattern, options }: StartArgs): CancellableSearch => {
  const searchId = genId()
  const didMatch = options.didMatch || ((): void => {})
  const didSearchPaths = options.didSearchPaths || ((): void => {})

  let offMatch: EventSubscription | null = null
  let offProgress: EventSubscription | null = null
  let offDone: EventSubscription | null = null
  let offError: EventSubscription | null = null
  let offCancelled: EventSubscription | null = null
  let cancelled = false
  let started = false

  const cleanup = (): void => {
    offMatch?.()
    offProgress?.()
    offDone?.()
    offError?.()
    offCancelled?.()
    offMatch = offProgress = offDone = offError = offCancelled = null
  }

  const promise = new Promise<void>((resolve, reject) => {
    offMatch = ripgrepAPI.onMatch((payload: unknown) => {
      const env = payload as RipgrepPayloadEnvelope | null
      if (!env || env.searchId !== searchId) return
      try {
        if (Array.isArray(env.results)) {
          for (const item of env.results) {
            if (cancelled) break
            didMatch(item)
          }
        } else if (env.result !== undefined) {
          didMatch(env.result)
        } else if (env.payload !== undefined) {
          if (mode === 'files' && Array.isArray(env.payload)) {
            for (const item of env.payload) {
              if (cancelled) break
              didMatch(item)
            }
          } else {
            didMatch(env.payload)
          }
        }
      } catch (err) {
        console.error(err)
      }
    })
    offProgress = ripgrepAPI.onProgress((payload: unknown) => {
      const env = payload as RipgrepPayloadEnvelope | null
      if (!env || env.searchId !== searchId) return
      try {
        didSearchPaths(env.num)
      } catch (err) {
        console.error(err)
      }
    })
    offDone = ripgrepAPI.onDone((payload: unknown) => {
      const env = payload as RipgrepPayloadEnvelope | null
      if (!env || env.searchId !== searchId) return
      cleanup()
      resolve()
    })
    offError = ripgrepAPI.onError((payload: unknown) => {
      const env = payload as RipgrepPayloadEnvelope | null
      if (!env || env.searchId !== searchId) return
      cleanup()
      reject(new Error(env.error || 'Ripgrep search failed'))
    })
    offCancelled = ripgrepAPI.onCancelled((payload: unknown) => {
      const env = payload as RipgrepPayloadEnvelope | null
      if (!env || env.searchId !== searchId) return
      cleanup()
      resolve()
    })

    // Strip non-serializable callbacks and Vue reactive Proxies before shipping options across IPC.
    const { didMatch: _a, didSearchPaths: _b, ...rest } = options
    let serializable: unknown
    try {
      serializable = deepClone(rest)
    } catch {
      serializable = rest
    }
    const plainDirectories = Array.isArray(directories) ? directories.map((d) => String(d)) : []
    const request = {
      searchId,
      mode,
      directories: plainDirectories,
      pattern: typeof pattern === 'string' ? pattern : String(pattern || ''),
      options: serializable
    }

    const launch = (): void => {
      if (cancelled) {
        cleanup()
        resolve()
        return
      }
      started = true
      ripgrepAPI.start(request).catch((err) => {
        cleanup()
        reject(err)
      })
    }

    if (isTauriRuntime()) {
      void Promise.all([
        offMatch.ready,
        offProgress.ready,
        offDone.ready,
        offError.ready,
        offCancelled.ready
      ]).then(launch)
    } else {
      launch()
    }
  }) as CancellableSearch

  promise.cancel = (): void => {
    if (cancelled) return
    cancelled = true
    if (started) {
      ripgrepAPI.cancel(searchId)
    }
  }
  return promise
}

class RipgrepDirectorySearcher {
  rgPath: string

  constructor() {
    const marktext = window.marktext
    this.rgPath = marktext?.paths?.ripgrepBinaryPath || rgPath || ''
  }

  search(directories: string[], pattern: string, options: RipgrepSearchOptions): CancellableSearch {
    return startSearch({ mode: 'text', directories, pattern, options })
  }
}

export default RipgrepDirectorySearcher

export class FileSearcher {
  search(
    directories: string[],
    _pattern: string,
    options: RipgrepSearchOptions
  ): CancellableSearch {
    return startSearch({ mode: 'files', directories, pattern: '', options })
  }
}
