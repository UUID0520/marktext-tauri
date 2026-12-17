import { invoke } from '@tauri-apps/api/core'
import type { PlantumlFetchResult } from '@shared/types/ipc'
import { invokeChannel, parseBinaryMimeResponse } from './ipc'
import { getNonTauriWindow, isTauriRuntime } from './runtime'

export const commandExists: CommandExistsAPI = {
  exists: (name: string) => {
    const testWin = getNonTauriWindow()
    const mock =
      (testWin?.__MT_TEST_PLATFORM__?.commandExists as CommandExistsAPI | undefined)?.exists ??
      testWin?.commandExists?.exists
    if (mock) return mock(name)
    return invokeChannel('mt::cmd::exists', name)
  }
}

export const i18nAPI: I18nUtilsAPI = {
  loadTranslations: (language: string) => {
    const testWin = getNonTauriWindow()
    const mock =
      (testWin?.__MT_TEST_PLATFORM__?.i18nAPI as I18nUtilsAPI | undefined)?.loadTranslations ??
      testWin?.i18nUtils?.loadTranslations
    if (mock) return mock(language)
    return invokeChannel('mt::i18n::load', language)
  }
}

export const uploaderAPI: UploaderAPI = {
  uploadImage: (req: unknown) => {
    const testWin = getNonTauriWindow()
    const mock =
      (testWin?.__MT_TEST_PLATFORM__?.uploaderAPI as UploaderAPI | undefined)?.uploadImage ??
      testWin?.uploader?.uploadImage
    if (mock) return mock(req)
    return invokeChannel('mt::uploader::upload', req)
  }
}

export const fontsAPI: FontsAPI = {
  list: () => {
    const testWin = getNonTauriWindow()
    const mock =
      (testWin?.__MT_TEST_PLATFORM__?.fontsAPI as FontsAPI | undefined)?.list ??
      testWin?.fonts?.list
    if (mock) return mock()
    return invokeChannel('mt::fonts::list')
  }
}

export const diagramAPI: DiagramAPI = {
  fetchPlantuml: async(
    server: string,
    encoded: string,
    format: 'svg' | 'png'
  ): Promise<PlantumlFetchResult> => {
    const testWin = getNonTauriWindow()
    const mock =
      (testWin?.__MT_TEST_PLATFORM__?.diagramAPI as DiagramAPI | undefined)?.fetchPlantuml ??
      testWin?.diagram?.fetchPlantuml
    if (mock) return mock(server, encoded, format)
    if (!isTauriRuntime()) {
      return invokeChannel('mt::diagram::fetch-plantuml', server, encoded, format)
    }
    try {
      const raw = await invoke<ArrayBuffer>('mt_fetch_plantuml', {
        server,
        encoded,
        format
      })
      return parseBinaryMimeResponse(raw)
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) }
    }
  }
}

export const fetchLinkHtml = (url: string): Promise<string> => {
  const testWin = getNonTauriWindow()
  const mock =
    (testWin?.__MT_TEST_PLATFORM__?.fetchLinkHtml as ((u: string) => Promise<string>) | undefined) ??
    testWin?.desktop?.fetchLinkHtml
  if (mock) return mock(url)
  return invokeChannel('mt::link::fetch-html', url)
}
