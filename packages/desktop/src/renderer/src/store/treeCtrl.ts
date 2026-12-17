import { isSamePathSync, platformPath } from '@/platform'
import { getUniqueId } from '../util'

// Same ordering as `localeCompare(b, undefined, options)`, which builds a new
// collator on every call; sorted inserts run it for each sibling of every node.
const naturalCollator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })
const naturalCompare = (a: string, b: string): number => naturalCollator.compare(a, b)

interface TreeFolder {
  id?: string
  pathname: string
  name: string
  isCollapsed?: boolean
  isDirectory: true
  isFile: false
  isMarkdown: false
  folders: TreeFolder[]
  files: TreeFile[]
}

interface TreeFile {
  id?: string
  pathname: string
  name: string
  birthTime?: number | Date
  mtimeMs?: number
  isDirectory: false
  isFile: true
  isMarkdown: boolean
}

type AddFileInput = Omit<TreeFile, 'id'>

export interface TreeBatchContext {
  folderMaps: WeakMap<TreeFolder, Map<string, TreeFolder>>
  fileNameSets: WeakMap<TreeFolder, Set<string>>
}

export const createTreeBatchContext = (): TreeBatchContext => ({
  folderMaps: new WeakMap(),
  fileNameSets: new WeakMap()
})

const getFolderMap = (ctx: TreeBatchContext, parent: TreeFolder): Map<string, TreeFolder> => {
  let map = ctx.folderMaps.get(parent)
  if (!map) {
    map = new Map(parent.folders.map((folder) => [folder.name, folder]))
    ctx.folderMaps.set(parent, map)
  }
  return map
}

const getFileNameSet = (ctx: TreeBatchContext, parent: TreeFolder): Set<string> => {
  let set = ctx.fileNameSets.get(parent)
  if (!set) {
    set = new Set(parent.files.map((file) => file.name))
    ctx.fileNameSets.set(parent, set)
  }
  return set
}

export const findTreeNode = (
  tree: TreeFolder,
  pathname: string
): TreeFolder | TreeFile | undefined => {
  if (isSamePathSync(tree.pathname, pathname)) return tree
  const file = tree.files.find((file) => isSamePathSync(file.pathname, pathname))
  if (file) return file
  for (const folder of tree.folders) {
    const node = findTreeNode(folder, pathname)
    if (node) return node
  }
}

const safeTime = (v: number | undefined): number => (v !== undefined && isFinite(v) ? v : 0)

const makeFileComparator =
  (sortBy: string, sortOrder: string) =>
    (a: TreeFile, b: TreeFile): number => {
      let result: number
      if (sortBy === 'created') {
        const aTime =
          a.birthTime instanceof Date ? a.birthTime.getTime() : safeTime(Number(a.birthTime))
        const bTime =
          b.birthTime instanceof Date ? b.birthTime.getTime() : safeTime(Number(b.birthTime))
        result = aTime - bTime
      } else if (sortBy === 'modified') {
        result = safeTime(a.mtimeMs) - safeTime(b.mtimeMs)
      } else {
        result = naturalCompare(a.name, b.name)
      }
      const ordered = sortOrder === 'desc' ? -result : result
      if (ordered !== 0) return ordered
    // Stable tie-breaker: natural name, then full pathname
      const byName = naturalCompare(a.name, b.name)
      return byName !== 0 ? byName : a.pathname.localeCompare(b.pathname)
    }

const getSubdirectoriesFromRoot = (rootPath: string, pathname: string): string[] => {
  if (!platformPath.isAbsolute(pathname)) {
    throw new Error('Invalid path!')
  }
  const relativePath = platformPath.relative(rootPath, pathname)
  return relativePath ? relativePath.split(platformPath.sep) : []
}

const ensureChildFolder = (
  parent: TreeFolder,
  currentPath: string,
  directoryName: string,
  batch?: TreeBatchContext
): TreeFolder => {
  if (batch) {
    const map = getFolderMap(batch, parent)
    let childFolder = map.get(directoryName)
    if (!childFolder) {
      childFolder = {
        id: getUniqueId(),
        pathname: `${currentPath}${platformPath.sep}${directoryName}`,
        name: directoryName,
        isCollapsed: true,
        isDirectory: true,
        isFile: false,
        isMarkdown: false,
        folders: [],
        files: []
      }
      parent.folders.push(childFolder)
      map.set(directoryName, childFolder)
    }
    return childFolder
  }

  let childFolder = parent.folders.find((f) => f.name === directoryName)
  if (!childFolder) {
    childFolder = {
      id: getUniqueId(),
      pathname: `${currentPath}${platformPath.sep}${directoryName}`,
      name: directoryName,
      isCollapsed: true,
      isDirectory: true,
      isFile: false,
      isMarkdown: false,
      folders: [],
      files: []
    }
    const idx = parent.folders.findIndex((f) => naturalCompare(f.name, directoryName) > 0)
    if (idx !== -1) {
      parent.folders.splice(idx, 0, childFolder)
    } else {
      parent.folders.push(childFolder)
    }
  }
  return childFolder
}

export const addFile = (
  tree: TreeFolder,
  file: AddFileInput,
  sortBy: string = 'title',
  sortOrder: string = 'asc',
  batch?: TreeBatchContext
): void => {
  const { pathname, name } = file
  const dirname = platformPath.dirname(pathname)
  const subDirectories = getSubdirectoriesFromRoot(tree.pathname, dirname)

  let currentPath = tree.pathname
  let currentFolder: TreeFolder = tree
  for (const directoryName of subDirectories) {
    currentFolder = ensureChildFolder(currentFolder, currentPath, directoryName, batch)
    currentPath = `${currentPath}${platformPath.sep}${directoryName}`
  }

  if (batch) {
    const fileNames = getFileNameSet(batch, currentFolder)
    if (fileNames.has(name)) return
    fileNames.add(name)
    currentFolder.files.push({
      id: getUniqueId(),
      birthTime: file.birthTime,
      mtimeMs: file.mtimeMs,
      isDirectory: file.isDirectory,
      isFile: file.isFile,
      isMarkdown: file.isMarkdown,
      name: file.name,
      pathname: file.pathname
    })
    return
  }

  if (!currentFolder.files.find((f) => f.name === name)) {
    const fileCopy: TreeFile = {
      id: getUniqueId(),
      birthTime: file.birthTime,
      mtimeMs: file.mtimeMs,
      isDirectory: file.isDirectory,
      isFile: file.isFile,
      isMarkdown: file.isMarkdown,
      name: file.name,
      pathname: file.pathname
    }

    const comparator = makeFileComparator(sortBy, sortOrder)
    const idx = currentFolder.files.findIndex((f) => comparator(f, fileCopy) > 0)
    if (idx !== -1) {
      currentFolder.files.splice(idx, 0, fileCopy)
    } else {
      currentFolder.files.push(fileCopy)
    }
  }
}

export const addDirectory = (
  tree: TreeFolder,
  dir: { pathname: string },
  batch?: TreeBatchContext
): void => {
  const subDirectories = getSubdirectoriesFromRoot(tree.pathname, dir.pathname)

  let currentPath = tree.pathname
  let currentFolder: TreeFolder = tree
  for (const directoryName of subDirectories) {
    currentFolder = ensureChildFolder(currentFolder, currentPath, directoryName, batch)
    currentPath = `${currentPath}${platformPath.sep}${directoryName}`
  }
}

/**
 * Expands the folders leading to `pathname` (deepest last) and returns them.
 * Returns `null` when `pathname` is not part of the tree.
 */
export const expandAncestors = (tree: TreeFolder, pathname: string): TreeFolder[] | null => {
  if (!platformPath.isAbsolute(pathname)) return null

  const subDirectories = getSubdirectoriesFromRoot(tree.pathname, platformPath.dirname(pathname))

  const chain: TreeFolder[] = []
  let currentFolder: TreeFolder = tree
  let currentSubFolders: TreeFolder[] = tree.folders
  for (const directoryName of subDirectories) {
    const childFolder = currentSubFolders.find((f) => f.name === directoryName)
    if (!childFolder) return null
    chain.push(childFolder)
    currentFolder = childFolder
    currentSubFolders = childFolder.folders
  }

  const isTracked = [...currentFolder.files, ...currentFolder.folders].some((f) =>
    isSamePathSync(f.pathname, pathname)
  )
  if (!isTracked) return null

  for (const folder of chain) folder.isCollapsed = false
  return chain
}

/**
 * Update a file's mtimeMs and re-insert it at the correct sorted position.
 * Called when a file-change event arrives so modified-time sort stays live.
 */
export const updateFileMtime = (
  tree: TreeFolder,
  file: { pathname: string; mtimeMs: number },
  sortBy: string,
  sortOrder: string
): void => {
  const dirname = platformPath.dirname(file.pathname)
  const subDirectories = getSubdirectoriesFromRoot(tree.pathname, dirname)

  let currentFolder: TreeFolder = tree
  let currentSubFolders: TreeFolder[] = tree.folders
  for (const directoryName of subDirectories) {
    const childFolder = currentSubFolders.find((f) => f.name === directoryName)
    if (!childFolder) return
    currentFolder = childFolder
    currentSubFolders = childFolder.folders
  }

  const index = currentFolder.files.findIndex((f) => f.pathname === file.pathname)
  if (index === -1) return

  const entry = currentFolder.files[index]
  entry.mtimeMs = file.mtimeMs

  if (sortBy === 'modified') {
    currentFolder.files.splice(index, 1)
    const comparator = makeFileComparator(sortBy, sortOrder)
    const idx = currentFolder.files.findIndex((f) => comparator(f, entry) > 0)
    if (idx !== -1) {
      currentFolder.files.splice(idx, 0, entry)
    } else {
      currentFolder.files.push(entry)
    }
  }
}

export const resortTree = (tree: TreeFolder, sortBy: string, sortOrder: string): void => {
  tree.files.sort(makeFileComparator(sortBy, sortOrder))
  tree.folders.sort((a, b) => naturalCompare(a.name, b.name))
  for (const folder of tree.folders) {
    resortTree(folder, sortBy, sortOrder)
  }
}

export const unlinkFile = (tree: TreeFolder, file: { pathname: string }): void => {
  const { pathname } = file
  const dirname = platformPath.dirname(pathname)
  const subDirectories = getSubdirectoriesFromRoot(tree.pathname, dirname)

  let currentFolder: TreeFolder = tree
  let currentSubFolders: TreeFolder[] = tree.folders
  for (const directoryName of subDirectories) {
    const childFolder = currentSubFolders.find((f) => f.name === directoryName)
    if (!childFolder) return
    currentFolder = childFolder
    currentSubFolders = childFolder.folders
  }

  const index = currentFolder.files.findIndex((f) => f.pathname === pathname)
  if (index !== -1) {
    currentFolder.files.splice(index, 1)
  }
}

export const unlinkDirectory = (tree: TreeFolder, dir: { pathname: string }): void => {
  const { pathname } = dir
  const subDirectories = getSubdirectoriesFromRoot(tree.pathname, pathname)

  subDirectories.pop()
  let currentFolder: TreeFolder[] = tree.folders
  for (const directoryName of subDirectories) {
    const childFolder = currentFolder.find((f) => f.name === directoryName)
    if (!childFolder) return
    currentFolder = childFolder.folders
  }

  const index = currentFolder.findIndex((f) => f.pathname === pathname)
  if (index !== -1) {
    currentFolder.splice(index, 1)
  }
}
