import { assetUrlToFileUrl, clipboardAPI, getRuntimePlatform } from '@/platform'
import { isLinux } from './index'

interface ImageClipboardFallback {
  text: string
  html: string
  marker: string
}

const MAX_PIXELS = 40_000_000

export const readImagePng = async(src: string): Promise<Uint8Array> => {
  const result = await clipboardAPI.readImageSource(src)
  if (!result.ok) throw new Error(result.error)
  const bytes = new Uint8Array(result.data)
  let binary = ''
  for (let offset = 0; offset < bytes.length; offset += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(offset, offset + 0x8000))
  }
  const image = new Image()
  await new Promise<void>((resolve, reject) => {
    const timer = window.setTimeout(() => reject(new Error('Image decoding timed out')), 15_000)
    image.onload = () => {
      window.clearTimeout(timer)
      resolve()
    }
    image.onerror = () => {
      window.clearTimeout(timer)
      reject(new Error('Image could not be decoded'))
    }
    image.src = `data:${result.mime};base64,${btoa(binary)}`
  })
  const { naturalWidth: width, naturalHeight: height } = image
  if (!width || !height || width * height > MAX_PIXELS)
    throw new Error('Image dimensions are too large')
  const canvas = document.createElement('canvas')
  canvas.width = width
  canvas.height = height
  try {
    const context = canvas.getContext('2d')
    if (!context) throw new Error('Image could not be copied')
    context.drawImage(image, 0, 0)
    const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/png'))
    if (!blob) throw new Error('Image could not be copied')
    return new Uint8Array(await blob.arrayBuffer())
  } finally {
    canvas.width = canvas.height = 0
  }
}

export const copyImageToClipboard = async(
  load: () => Promise<Uint8Array>,
  data?: ImageClipboardFallback,
  isCurrent: () => boolean = () => true
): Promise<boolean> => {
  const ticket = await clipboardAPI.beginImageCopy(data?.marker)
  if (ticket === null) return false
  try {
    const png = await load()
    if (!isCurrent()) return false
    return await clipboardAPI.writeImage(png, { ticket, text: data?.text, html: data?.html })
  } finally {
    await clipboardAPI.cancelImageCopy(ticket)
  }
}

/**
 * Cross-document imageAction expects an absolute filesystem path for local images.
 * Decode `mtasset` and `file:` URL escapes and omit query/hash suffixes used by the
 * editor's cache; non-file and malformed URLs pass through unchanged.
 */
export const clipboardImagePath = (src: string): string => {
  if (!src) return src
  const resolved = assetUrlToFileUrl(src)
  let url: URL
  try {
    url = new URL(resolved)
  } catch {
    return src
  }
  if (url.protocol !== 'file:') return src
  let pathname = url.pathname
  try {
    pathname = decodeURIComponent(pathname)
  } catch {
    // Preserve raw pathname if percent-encoding is malformed.
  }
  if (url.hostname && url.hostname.toLowerCase() !== 'localhost') {
    pathname = `//${url.hostname}${pathname}`
  }
  // File URLs prefix Windows drive letters with '/', which filesystem paths omit.
  if (getRuntimePlatform() === 'win32' && /^\/[a-z]:/i.test(pathname)) {
    pathname = pathname.slice(1)
  }
  return pathname
}

export const guessClipboardFilePath = async(): Promise<string> => {
  if (isLinux) return ''
  try {
    const result = await clipboardAPI.guessFilePath()
    return typeof result === 'string' ? result : ''
  } catch {
    return ''
  }
}
