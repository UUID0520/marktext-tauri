import pathe from 'pathe'
import { createPlatformPath, type PlatformPath } from 'common/filesystem/platformPath'
import { bootInfo, getNonTauriWindow, getRuntimePlatform, isWindows } from './runtime'

export const MARKDOWN_EXTENSIONS = [
  'markdown',
  'mdown',
  'mkdn',
  'md',
  'mkd',
  'mdwn',
  'mdtxt',
  'mdtext',
  'mdx',
  'text',
  'txt'
] as const

export const MARKDOWN_INCLUSIONS: string[] =
  bootInfo.MARKDOWN_INCLUSIONS.length > 0
    ? bootInfo.MARKDOWN_INCLUSIONS
    : MARKDOWN_EXTENSIONS.map((ext) => `*.${ext}`)

const defaultPlatformPath: PlatformPath = createPlatformPath(isWindows)

const getActivePath = (): PlatformPath => {
  const testWin = getNonTauriWindow()
  if (testWin?.path) return testWin.path
  return defaultPlatformPath
}

export const platformPath: PlatformPath = new Proxy(defaultPlatformPath, {
  get(_target, prop, receiver) {
    const active = getActivePath()
    const value = Reflect.get(active, prop, active)
    if (typeof value === 'function') {
      return value.bind(active)
    }
    if (value !== undefined) return value
    return Reflect.get(defaultPlatformPath, prop, receiver)
  }
})

export const hasMarkdownExtension = (filename: string): boolean => {
  const testWin = getNonTauriWindow()
  const mock = testWin?.fileUtils?.hasMarkdownExtension
  if (mock) return mock(filename)
  if (!filename || typeof filename !== 'string') return false
  const lower = filename.toLowerCase()
  return MARKDOWN_EXTENSIONS.some((ext) => lower.endsWith(`.${ext}`))
}

export const isChildOfDirectory = (dir: string, child: string): boolean => {
  const testWin = getNonTauriWindow()
  const mock = testWin?.fileUtils?.isChildOfDirectory
  if (mock) return mock(dir, child)
  if (!dir || !child) return false
  const caseInsensitive = getRuntimePlatform() === 'win32'
  const normDir = caseInsensitive ? pathe.normalize(dir).toLowerCase() : pathe.normalize(dir)
  const normChild = caseInsensitive ? pathe.normalize(child).toLowerCase() : pathe.normalize(child)
  const relative = pathe.relative(normDir, normChild)
  return (
    !!relative && relative !== '..' && !relative.startsWith('../') && !pathe.isAbsolute(relative)
  )
}

export const isSamePathSync = (
  pathA: string,
  pathB: string,
  isNormalized = false
): boolean => {
  const testWin = getNonTauriWindow()
  const mock = testWin?.fileUtils?.isSamePathSync
  if (mock) return mock(pathA, pathB, isNormalized)
  if (!pathA || !pathB) return false
  const a = isNormalized ? pathA : pathe.normalize(pathA)
  const b = isNormalized ? pathB : pathe.normalize(pathB)
  if (a === b) return true
  const runtimePlatform = getRuntimePlatform()
  if (runtimePlatform === 'win32' || runtimePlatform === 'darwin') {
    return a.toLowerCase() === b.toLowerCase()
  }
  return false
}
