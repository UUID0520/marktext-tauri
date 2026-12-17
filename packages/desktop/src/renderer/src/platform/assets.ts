import { convertFileSrc } from '@tauri-apps/api/core'
import { isTauriRuntime } from './runtime'

const RAW_SRC_ATTR = 'data-mt-raw-src'
const EXPORT_CONTAINER_SELECTOR = '.mu-render-container'
const MTASSET_RE = /^(?:https?:\/\/mtasset\.localhost|mtasset:\/\/localhost)(?:\/|$)/i
const FILE_URL_RE = /^file:\/\//i
const IMG_SRC_ATTR_RE = /(<img\b[^>]*?\bsrc\s*=\s*)(["'])(file:\/\/[^"']*)\2/gi

let hookInstalled = false

const getAssetBaseOrigin = (): string => {
  try {
    const sample = convertFileSrc('x', 'mtasset')
    const base = sample.replace(/\/x$/, '')
    if (base) return base
  } catch {
    // Fall back to Windows WebView2's custom scheme origin.
  }
  return 'http://mtasset.localhost'
}

// Percent-encode characters that would otherwise truncate or break `Url::parse` in Rust.
const encodeFileUrlPath = (normalized: string): string =>
  normalized.replace(
    /[%#? \t\r\n]/g,
    (ch) => `%${ch.charCodeAt(0).toString(16).toUpperCase().padStart(2, '0')}`
  )

export const isFileUrl = (src: string): boolean => FILE_URL_RE.test(src)

export const isMtAssetUrl = (src: string): boolean => MTASSET_RE.test(src)

export const fileUrlToAssetUrl = (rawSrc: string): string => {
  if (!rawSrc || !isFileUrl(rawSrc)) return rawSrc
  try {
    const url = new URL(rawSrc)
    if (url.protocol !== 'file:') return rawSrc
    let pathname = decodeURIComponent(url.pathname)
    const host = url.hostname && url.hostname.toLowerCase() !== 'localhost' ? url.hostname : ''
    if (host) {
      pathname = `//${host}${pathname}`
    } else if (/^\/[a-zA-Z]:(?:\/|$)/.test(pathname)) {
      pathname = pathname.slice(1)
    }
    const query = url.search ? `&${url.search.slice(1)}` : ''
    return `${getAssetBaseOrigin()}/file?path=${encodeURIComponent(pathname)}${query}${url.hash}`
  } catch {
    return rawSrc
  }
}

export const assetUrlToFileUrl = (src: string): string => {
  if (!src || !isMtAssetUrl(src)) return src
  try {
    const url = new URL(src)
    const rawPath = url.searchParams.get('path')
    if (!rawPath) return src
    const normalized = rawPath.replace(/\\/g, '/')
    if (/^\/\/[^/]+\/[^/]+/.test(normalized)) {
      return `file://${encodeFileUrlPath(normalized.slice(2))}`
    }
    if (/^[a-zA-Z]:\//.test(normalized)) {
      return `file:///${encodeFileUrlPath(normalized)}`
    }
    return `file://${encodeFileUrlPath(normalized)}`
  } catch {
    return src
  }
}

const decodeHtmlAttr = (value: string): string =>
  value
    .replace(/&amp;/g, '&')
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')

const encodeHtmlAttr = (value: string): string => value.replace(/&/g, '&amp;')

export const rewriteHtmlAssetUrls = (html: string): string => {
  if (!html || !html.includes('file://')) return html
  return html.replace(IMG_SRC_ATTR_RE, (_match, prefix: string, quote: string, rawUrl: string) => {
    const rewritten = fileUrlToAssetUrl(decodeHtmlAttr(rawUrl))
    return `${prefix}${quote}${encodeHtmlAttr(rewritten)}${quote}`
  })
}

export const installAssetHook = (): void => {
  if (hookInstalled || !isTauriRuntime()) return
  hookInstalled = true

  const origSrcDesc = Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, 'src')
  const origInnerHtmlDesc = Object.getOwnPropertyDescriptor(Element.prototype, 'innerHTML')
  const origSetAttribute = HTMLImageElement.prototype.setAttribute
  const origRemoveAttribute = Element.prototype.removeAttribute

  const prepareImgSrc = (img: HTMLImageElement, value: string): string => {
    if (isMtAssetUrl(value)) {
      return value
    }
    if (isFileUrl(value)) {
      const rewritten = fileUrlToAssetUrl(value)
      if (rewritten !== value) {
        origSetAttribute.call(img, RAW_SRC_ATTR, value)
      }
      return rewritten
    }
    if (img.hasAttribute(RAW_SRC_ATTR)) {
      origRemoveAttribute.call(img, RAW_SRC_ATTR)
    }
    return value
  }

  // Export rendering mounts a temporary `.mu-render-container` in `document.body`
  // to rasterize diagrams before reading `innerHTML`; leave its `file://` URLs raw.
  const isInsideExportContainer = (el: Element): boolean =>
    typeof el.closest === 'function' && el.closest(EXPORT_CONTAINER_SELECTOR) !== null

  // Muya re-renders inline blocks via `domNode.innerHTML = html`; rewrite `file://`
  // image URLs before HTML parsing so Chromium never logs blocked local-resource errors.
  if (origInnerHtmlDesc?.set) {
    const origInnerHtmlSet = origInnerHtmlDesc.set
    Object.defineProperty(Element.prototype, 'innerHTML', {
      configurable: true,
      enumerable: origInnerHtmlDesc.enumerable,
      get: origInnerHtmlDesc.get,
      set(this: Element, value: string) {
        if (
          typeof value === 'string' &&
          value.includes('file://') &&
          !isInsideExportContainer(this)
        ) {
          origInnerHtmlSet.call(this, rewriteHtmlAssetUrls(value))
          return
        }
        origInnerHtmlSet.call(this, value)
      }
    })
  }

  if (origSrcDesc?.set) {
    const origSet = origSrcDesc.set
    Object.defineProperty(HTMLImageElement.prototype, 'src', {
      configurable: true,
      enumerable: origSrcDesc.enumerable,
      get: origSrcDesc.get,
      set(this: HTMLImageElement, value: string) {
        const nextValue =
          typeof value === 'string' && !isInsideExportContainer(this)
            ? prepareImgSrc(this, value)
            : value
        origSet.call(this, nextValue)
      }
    })
  }

  HTMLImageElement.prototype.setAttribute = function(name: string, value: string): void {
    if (
      name.toLowerCase() === 'src' &&
      typeof value === 'string' &&
      !isInsideExportContainer(this)
    ) {
      const nextValue = prepareImgSrc(this, value)
      origSetAttribute.call(this, name, nextValue)
      return
    }
    origSetAttribute.call(this, name, value)
  }

  document.querySelectorAll('img').forEach((img) => {
    if (isInsideExportContainer(img)) return
    const attrSrc = img.getAttribute('src')
    if (!attrSrc || !isFileUrl(attrSrc)) return
    const nextValue = prepareImgSrc(img, attrSrc)
    if (nextValue !== attrSrc) {
      origSetAttribute.call(img, 'src', nextValue)
    }
  })
}
