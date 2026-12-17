import { readFileSync } from 'fs'
import { resolve, dirname } from 'path'
import { fileURLToPath } from 'url'
import { defineConfig, type Plugin, type PluginOption } from 'vite'
import vue from '@vitejs/plugin-vue'
import svgLoader from 'vite-svg-loader'
import postcssPresetEnv from 'postcss-preset-env'
import packageJson from './package.json' with { type: 'json' }

const __filename = fileURLToPath(import.meta.url)
const __dirname = dirname(__filename)

/** Prevent Oxc minifier from unquoting newer Unicode JSON keys (e.g. U+1C89) that WebView2 131 rejects. */
const safeUnicodeJsonPlugin = (): Plugin => ({
  name: 'safe-unicode-json',
  enforce: 'pre',
  load(id) {
    const cleanId = id.split('?')[0] ?? id
    if (!cleanId.endsWith('.json') || /[?&](?:raw|url|inline)\b/.test(id)) return null
    const raw = readFileSync(cleanId, 'utf8')
    if (Buffer.from(raw, 'utf8').every((b) => b <= 0x7f)) return null
    const encoded = encodeURIComponent(JSON.stringify(JSON.parse(raw)))
    return {
      code: `export default JSON.parse(decodeURIComponent(${JSON.stringify(encoded)}))`,
      moduleType: 'js'
    }
  }
})

export default defineConfig({
  root: resolve(__dirname, 'src/renderer'),
  base: './',
  assetsInclude: ['**/*.md'],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true
  },
  define: {
    global: 'globalThis',
    MARKTEXT_VERSION: JSON.stringify(packageJson.version),
    MARKTEXT_VERSION_STRING: JSON.stringify(`v${packageJson.version}`)
  },
  resolve: {
    alias: {
      '@': resolve(__dirname, 'src/renderer/src'),
      common: resolve(__dirname, 'src/common'),
      '@shared': resolve(__dirname, 'src/shared'),
      path: resolve(__dirname, 'src/renderer/src/node/platformPath.ts')
    },
    extensions: ['.mjs', '.ts', '.js', '.json', '.vue']
  },
  optimizeDeps: {
    include: ['pathe']
  },
  build: {
    outDir: resolve(__dirname, 'out/renderer'),
    emptyOutDir: true,
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            {
              name: 'vue-vendor',
              test: /[\\/]node_modules[\\/](?:vue|@vue|pinia|vue-router|vue-i18n|@intlify)[\\/]/
            },
            {
              name: 'element-plus',
              test: /[\\/]node_modules[\\/](?:element-plus|@element-plus)[\\/]/
            },
            {
              name: 'codemirror-core',
              test: /[\\/]node_modules[\\/]codemirror[\\/]lib[\\/]/
            }
          ]
        }
      }
    }
  },
  plugins: [safeUnicodeJsonPlugin(), vue(), svgLoader()] as PluginOption[],
  css: {
    postcss: {
      plugins: [
        postcssPresetEnv({
          stage: 0,
          features: {
            'nesting-rules': true,
            'logical-properties-and-values': false
          }
        })
      ]
    }
  }
})
