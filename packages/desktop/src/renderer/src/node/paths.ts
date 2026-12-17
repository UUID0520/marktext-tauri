import EnvPaths from 'common/envPaths'
import { env, paths } from '@/platform'

// Allow a local override (e.g. an optimized ripgrep build). Otherwise use the
// path resolved by the Tauri backend and forwarded via boot info.
const ripgrepBinaryPath: string = env.MARKTEXT_RIPGREP_PATH || paths.ripgrepBinary || ''

class RendererPaths extends EnvPaths {
  private readonly _ripgrepBinaryPath: string

  constructor(userDataPath: string) {
    if (!userDataPath) {
      throw new Error('No user data path is given.')
    }
    super(userDataPath)
    this._ripgrepBinaryPath = ripgrepBinaryPath
  }

  get ripgrepBinaryPath(): string {
    return this._ripgrepBinaryPath
  }
}

export default RendererPaths
