import { fileUtils, isSamePathSync, platformPath, uploaderAPI } from '@/platform'

export type FileCreateType = 'file' | 'directory'
export type PasteType = 'cut' | 'copy'
export type HashType = 'sha1' | 'sha256' | 'sha512'

export const create = async(pathname: string, type: FileCreateType): Promise<void> => {
  return type === 'directory'
    ? fileUtils.ensureDir(pathname)
    : fileUtils.outputFile(pathname, '')
}

export interface PasteOptions {
  src: string
  dest: string
  type: PasteType
}

export const paste = async({ src, dest, type }: PasteOptions): Promise<void> => {
  return type === 'cut' ? fileUtils.move(src, dest) : fileUtils.copy(src, dest)
}

export const rename = async(src: string, dest: string): Promise<void> => {
  return fileUtils.move(src, dest)
}

const toHex = (buf: ArrayBuffer | Uint8Array): string => {
  const bytes = buf instanceof Uint8Array ? buf : new Uint8Array(buf)
  let out = ''
  for (let i = 0; i < bytes.length; i++) out += bytes[i].toString(16).padStart(2, '0')
  return out
}

export const getHash = async(
  content: string | Uint8Array | ArrayBuffer,
  encoding?: string,
  type?: HashType
): Promise<string> => {
  const algo = type === 'sha1' ? 'SHA-1' : type === 'sha256' ? 'SHA-256' : 'SHA-512'
  let data: Uint8Array
  if (encoding === 'utf8' || encoding == null) {
    data = new TextEncoder().encode(typeof content === 'string' ? content : String(content))
  } else if (content instanceof Uint8Array) {
    data = content
  } else if (content instanceof ArrayBuffer) {
    data = new Uint8Array(content)
  } else if (typeof content === 'string') {
    data = new TextEncoder().encode(content)
  } else {
    data = new TextEncoder().encode(String(content))
  }
  // TS lib's Uint8Array<ArrayBufferLike> doesn't satisfy BufferSource's
  // strict ArrayBuffer expectation in newer @types/node; cast through unknown.
  const digest = await window.crypto.subtle.digest(algo, data as unknown as BufferSource)
  return toHex(digest)
}

export const moveImageToFolder = async(
  pathname: string,
  image: string | File,
  outputDir: string,
  isRelative = false,
  currentPathname: string | null = null
): Promise<string> => {
  await fileUtils.ensureDir(outputDir)
  const toResult = (absolutePath: string) =>
    isRelative && currentPathname
      ? platformPath.relative(platformPath.dirname(currentPathname), absolutePath)
      : absolutePath
  const isPath = typeof image === 'string'
  if (isPath) {
    const dir = platformPath.dirname(pathname)
    const imagePath = platformPath.resolve(dir, image as string)
    const isImage = await fileUtils.isImageFile(imagePath)
    if (isImage) {
      const filename = platformPath.basename(imagePath)
      const noHashPath = platformPath.join(outputDir, filename)
      if (isSamePathSync(noHashPath, imagePath)) {
        return toResult(noHashPath)
      }
      return toResult(await fileUtils.copyWithContentHash(imagePath, outputDir))
    } else {
      return image as string
    }
  } else {
    const file = image as File
    const buffer = new Uint8Array(await file.arrayBuffer())
    // Name the persisted file by the SHA-1 hash of its bytes (same dedup scheme
    // as the string-path branch above) so pasting the same bitmap twice reuses
    // one file instead of accumulating timestamped copies.
    const ext = platformPath.extname(file.name)
    const hash = await getHash(buffer, 'binary', 'sha1')
    const hashFilePath = platformPath.join(outputDir, `${hash}${ext}`)
    await fileUtils.writeFile(hashFilePath, buffer)

    return toResult(hashFilePath)
  }
}

export interface UploadImagePreferences {
  currentUploader: string
  cliScript?: string
}

export const uploadImage = async(
  pathname: string,
  image: string | File,
  preferences: UploadImagePreferences
): Promise<unknown> => {
  // Pass only a plain serializable object — the full Pinia $state is a Vue
  // Proxy which IPC serialization cannot clone directly.
  const ipcPrefs = {
    currentUploader: preferences.currentUploader,
    cliScript: preferences.cliScript ?? ''
  }
  const isPath = typeof image === 'string'
  if (isPath) {
    return uploaderAPI.uploadImage({ pathname, image, isPath: true, preferences: ipcPrefs })
  }
  const file = image as File
  const arrayBuffer = await file.arrayBuffer()
  const payload = {
    pathname,
    image: {
      data: new Uint8Array(arrayBuffer),
      name: file.name
    },
    isPath: false,
    preferences: ipcPrefs
  }
  return uploaderAPI.uploadImage(payload)
}

export const isFileExecutable = (filepath: string): Promise<boolean> =>
  fileUtils.isExecutable(filepath)
