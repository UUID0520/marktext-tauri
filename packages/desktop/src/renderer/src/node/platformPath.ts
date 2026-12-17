import { platformPath } from '@/platform'

// Shared `common/*` helpers (e.g. `common/envPaths`) import the bare `path`
// specifier, which vite.config.ts aliases to this module so they build
// the same platform-correct paths as `platformPath` and the backend (#5683).
export default platformPath
