// Shims for third-party libraries without declarations; refine opaque types as needed.

declare module 'dom-autoscroller'
declare module 'flowchart.js'
declare module 'snapsvg-cjs'
declare module 'iso-639-1'
declare module 'fuzzaldrin'
declare module 'underscore' {
  export function debounce<T extends (...args: never[]) => unknown>(
    fn: T,
    wait?: number,
    immediate?: boolean
  ): T & { cancel: () => void }
}
declare module 'snabbdom-to-html'
declare module 'prismjs/themes/*'
declare module 'element-plus/es/components/*/style/css'
// `codemirror` (the bare module) is typed by `@types/codemirror`; only the
// submodules below ship no declarations and are shimmed as `any`.
declare module 'codemirror/keymap/*'
declare module 'codemirror/lib/*'
declare module 'codemirror/mode/*'
declare module 'codemirror/addon/*'
declare module 'webfontloader'
