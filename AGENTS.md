# Development Rules

This file provides guidance to AI agents when working with code in this repository.

## Project Overview

MarkText is a WYSIWYG markdown editor built on Tauri 2 + Vue 3. It supports CommonMark, GitHub Flavored Markdown, math (KaTeX), Mermaid diagrams, PlantUML, and multiple editing modes (focus, typewriter, source-code).

- **Version**: see `package.json`
- **License**: MIT
- **Repository**: <https://github.com/marktext/marktext>

## Tech Stack

| Layer              | Technology                                                 |
| ------------------ | ---------------------------------------------------------- |
| Frontend language  | TypeScript 6.0 (strict mode)                               |
| Backend language   | Rust (Tauri 2)                                             |
| Desktop shell      | Tauri 2 (`@tauri-apps/api`, `@tauri-apps/cli`)             |
| Build system       | Vite 8 + Cargo / `tauri build`                             |
| Frontend framework | Vue 3                                                      |
| State management   | Pinia 4                                                    |
| Routing            | Vue Router 5                                               |
| UI library         | Element Plus                                               |
| Unit tests         | Vitest 5                                                   |
| E2E tests          | Playwright                                                 |
| Package manager    | pnpm >=10 workspace (`packageManager: pnpm@10.33.4`)       |
| Repo layout        | pnpm monorepo — see Directory Structure                    |
| Node.js minimum    | >=22.12.0 (PR CI: Node 22.21.1 · release CI: Node 24.14.1) |

## Directory Structure

This is a pnpm workspace. Three packages live under `packages/`, and the
root holds only shared tooling and CI-facing scripts.

```
<repo-root>/
  package.json              Workspace orchestrator — desktop commands proxy to
                            packages/desktop via `pnpm --filter marktext`;
                            lint, formatting and maintenance run at root.
  pnpm-workspace.yaml       Workspace packages, including Muya examples/E2E,
                            dependency overrides and allowBuilds.
  pnpm-lock.yaml            Single lockfile, shared across all packages.
  eslint.config.js          Root ESLint 10 flat config (desktop and shared
                            tooling; Muya and website self-lint with their
                            own flat configs and are ignored here).
  scripts/                  Workspace-level scripts. postinstall.ts,
                            minify-locales.ts, generateThirdPartyLicense.ts,
                            validateLicenses.ts, thirdPartyChecker.ts all
                            target packages/desktop internally.
  docs/                     README translations and repository assets.
  packages/
    desktop/                The Tauri 2 desktop app (name: "marktext").
      package.json          Holds all Tauri / Vue / build-time deps and
                            the dev/build/test/typecheck scripts. Depends on
                            @muyajs/core via workspace:*.
      vite.config.ts        Vite 8 config for the renderer frontend.
      tsconfig.json / tsconfig.base.json
      vitest.config.ts
      playwright.config.ts  Must stay here, not in test/e2e/ — Playwright only
                            auto-loads a config from the directory it runs in.
      build/                App icons referenced by tauri.conf.json and
                            THIRD-PARTY-LICENSES.txt.
      static/               Static assets embedded/bundled into the app
                            (preference.json, locales/{en,zh-CN}.json).
      out/                  Vite frontend build output (`out/renderer/`, git-ignored).
      test/
        unit/               Vitest specs → pnpm test / pnpm test:unit
        e2e/                Playwright specs → pnpm test:e2e
      src-tauri/            Tauri 2 Rust backend.
        Cargo.toml / Cargo.lock
        tauri.conf.json     App metadata, CSP, bundle config, icons, file associations.
        capabilities/       Tauri 2 permission capabilities.
        resources/          Bundled backend resources.
        src/                Rust commands, window/menu management, filesystem I/O,
                            watchers, preferences, session, i18n, printing, search.
      src/
        common/             Shared TypeScript utilities (filesystem paths, keybinding
                            parsing, i18n helpers).
        renderer/           Vue 3 application (editor UI, Pinia stores, Tauri bridge).
          src/
            components/     Vue single-file components.
            store/          Pinia stores (editor.ts, preferences.ts,
                            layout.ts, …).
            pages/          Top-level Vue pages / routes.
            router/         Vue Router configuration.
            tauriBridge/    Frontend bridge mapping IPC calls to Tauri invoke/events.
        shared/             Cross-layer types (`shared/types/`) and the
                            IPC contract (`shared/types/ipc.ts`).
        types/              Ambient .d.ts declarations.
    muya/                   TypeScript rewrite of muya
                            (name: "@muyajs/core"; upstream:
                            https://github.com/marktext/muya). Built on
                            ot-json1 + ot-text-unicode + snabbdom + marked
                            + rxjs. Self-contained: own eslint config
                            (antfu), own stylelint, own madge, own vitest
                            spec suites (CommonMark + GFM). The editor
                            engine the desktop renderer consumes. See
                            packages/muya/AGENTS.md for layout and commands.
      src/                  TS source. Public entrypoint src/index.ts.
      test/spec/            CommonMark 0.31 + GFM 0.29-gfm conformance.
      examples/             muya-examples — vite vanilla-TS dev demo
                            (listed in pnpm-workspace.yaml).
      e2e/                  muya-e2e — Playwright suite. CI runs Chromium
                            only via muya-e2e.yml; Firefox + WebKit are
                            available locally with exclusions documented
                            in e2e/README.md and playwright.config.ts.
    website/                marktext-website (Next.js 15 + React 19).
                            Own lint/typecheck scripts and website-deploy CI;
                            OpenNext + Cloudflare Workers hosting.
      content/docs/         User and developer Markdown documentation.
      public/docs/          Documentation images and theme screenshots.
      src/ / scripts/ / next.config.mjs / wrangler.toml / tsconfig.json
```

The root has no `src/`, `test/`, `static/`, or `build/` of its own anymore — they all live in `packages/desktop/`.

## Development Workflow

All commands run from the repo root. The root `package.json` proxies every
desktop-specific script to `packages/desktop` via `pnpm --filter marktext`,
so the names and behavior are unchanged from the pre-monorepo layout.

```bash
# Install dependencies (runs scripts/postinstall.ts automatically — validates
# locale files and emits @muyajs/core typings)
pnpm install

# Run in development mode (launches Vite dev server + Tauri Rust backend)
# Renderer hot-reloads via Vite HMR; changes under src-tauri/ trigger a Cargo
# rebuild and restart automatically.
pnpm run dev

# Alias for `tauri dev`
pnpm run start

# Build the renderer frontend bundle only
pnpm run build

# Build without packaging installers — fast path for verifying Rust + frontend
pnpm run build:unpack

# Auto-format the repo with Prettier (separate from `lint`, which only checks)
pnpm run format

# Validate locale key parity and references (`en.json` and `zh-CN.json`)
pnpm run minify-locales

# Website (validated and deployed by website-deploy.yml)
pnpm --filter marktext-website dev      # Next.js dev server
pnpm --filter marktext-website build    # Next.js build → packages/website/.next/
```

If you need to invoke a script directly inside a package, use
`pnpm --filter <name> <script>` or `pnpm -C packages/<name> <script>`.

## Build Commands

```bash
pnpm run build:win        # Windows x64 — NSIS installer
pnpm run build:win:x64    # Windows x64 explicit target
pnpm run build:win:arm64  # Windows arm64 explicit target
pnpm run build:mac        # macOS host architecture
pnpm run build:mac:x64    # macOS x64 explicit target
pnpm run build:mac:arm64  # macOS arm64 explicit target
pnpm run build:linux      # Linux host architecture
```

All platform build scripts validate locales via `scripts/minify-locales.ts` and invoke `tauri build` (which runs `pnpm run build:frontend` via `beforeBuildCommand` in `tauri.conf.json`). Bundled installers are written under `packages/desktop/src-tauri/target/**/release/bundle/`.

## Testing

```bash
pnpm run test          # Desktop unit tests (Vitest)
pnpm run test:unit     # Desktop unit tests only
pnpm run test:e2e      # End-to-end tests (Playwright)
pnpm run lint          # ESLint (run before committing; CI enforces)
pnpm run typecheck     # vue-tsc --noEmit (CI enforces)

# Rust backend checks (from packages/desktop/src-tauri)
cargo check
cargo test

# Run a single spec — paths are relative to packages/desktop. Use `-C` so
# pnpm resolves the spec path inside the desktop package's vitest config.
pnpm -C packages/desktop exec vitest run test/unit/specs/markdown-basic.spec.ts
pnpm -C packages/desktop exec vitest run -t 'partial test name'

# Single Playwright spec (playwright.config.ts sits at packages/desktop/, so it
# is picked up automatically — run these from that package, not the repo root)
pnpm -C packages/desktop exec playwright test test/e2e/launch.spec.ts
pnpm -C packages/desktop exec playwright test -g 'partial test name'
```

Root test commands cover desktop only. Muya checks use
`pnpm --filter @muyajs/core test` and `pnpm --filter @muyajs/core test:spec`;
its browser suite uses `pnpm --filter muya-e2e e2e:chromium`. Website checks use
`pnpm --filter marktext-website lint` and `pnpm --filter marktext-website type-check`.

## Code Style

Enforced by ESLint + Prettier. Run `pnpm run lint` and `pnpm run typecheck` before committing.

- 2-space indentation
- No semicolons
- Single quotes
- TypeScript with `strict: true`; see `packages/website/content/docs/dev/TYPESCRIPT.md`
- Cross-layer types live in `packages/desktop/src/shared/types/`; ambient declarations in `packages/desktop/src/types/`
- IPC channels are typed via the contract in `packages/desktop/src/shared/types/ipc.ts`
- The renderer has no Node.js runtime — all native OS/filesystem operations go through Tauri commands/events via the bridge in `packages/desktop/src/renderer/src/tauriBridge/` (typed in `packages/desktop/src/types/global.d.ts`)

### Conditions and operation handlers

- Keep conditions and logical expressions free of state-changing operations. Determine whether an operation applies with a pure query or prepared data, then execute it explicitly in the corresponding branch.
- Do not combine mutation and dispatch in a helper that returns a boolean meaning "handled" or "not handled". Operation handlers should return `void` / `Promise<void>`; keep their applicability checks separate.
- Avoid patterns such as `if (writeSelectedImage(...))`, `if (await tryPasteImage(...))`, or `condition && performOperation()`. Put the operation in the branch body instead.
- External APIs may report success or failure. Capture that result in a variable before checking it; do not hide the API call inside the condition.

### Comments

Follow `.github/COMMENTING-GUIDELINES.md` for every comment you write. The core rule: a comment must describe what isn't obvious from the code — rationale, units, invariants, ownership, the abstraction a caller needs — never restate the code or echo the words already in the name. Before finishing any change, review the comments you added or touched against that document, and delete any that only repeat the code. Prefer self-explanatory names over comments; when a comment is genuinely needed, keep it short and complete and place it next to the code it describes.

## Architecture: Rust Backend, Renderer, and Muya

Desktop application code lives in `packages/desktop/`. Native OS integration
runs in the Rust Tauri 2 backend (`src-tauri/`), while the UI runs in the
system webview (`src/renderer/`). Muya is a separate workspace package that
the renderer (and tests) consume as `@muyajs/core`.

```
Tauri Rust backend  (packages/desktop/src-tauri/)
  ├── Native filesystem I/O, dialogs, menus, window management, watchers
  ├── Preferences, session persistence, embedded locales (en, zh-CN), ripgrep search
  ├── Custom asset & sync protocols configured via tauri.conf.json
  └── Exposes typed commands and events to webview windows

renderer  (packages/desktop/src/renderer/)
  ├── Vue 3 + Pinia — all UI state and editor interaction
  ├── src/renderer/src/tauriBridge/ adapts Tauri invoke/events to app IPC channels
  ├── Hosts both Muya (WYSIWYG) and CodeMirror (source-code mode)
  └── Built as ES Modules by Vite 8 into packages/desktop/out/renderer/

Muya  (packages/muya/)              ← workspace package @muyajs/core
  ├── Self-contained editor backend, TypeScript
  ├── Pure browser/DOM engine (no desktop runtime APIs)
  └── Handles markdown parsing, block data structure, document export, rendering
```

## IPC Conventions

Most IPC channels between the Rust backend and renderer use the `mt::` prefix (e.g. `mt::open-new-tab`, `mt::file-saved`). Some internal channels do not follow this convention (e.g. `language-changed`).

See `packages/website/content/docs/dev/IPC.md` for conventions and examples.

## Further Reading

`packages/website/content/docs/dev/` contains the deeper developer documentation referenced by this guide. Same files are published as the developer docs section on <https://marktext.me/docs/dev/overview>:

- `ARCHITECTURE.md` — process/module layering beyond the summary above
- `BUILD.md` — full platform build prerequisites
- `DEBUGGING.md` — debugging workflows
- `INTERFACE.md` — Muya and renderer public interfaces
- `IPC.md` — full IPC channel catalog and `mt::` conventions
- `LINUX_DEV.md` — Linux-specific dev environment setup
- `RELEASE.md` / `RELEASE_HOTFIX.md` — release process

## Important Build Notes

- **ESM-only renderer**: The renderer compiles as ES Modules via Vite 8. Do not use `require()` in renderer code.
- **Locale validation**: `pnpm run minify-locales` validates `packages/desktop/static/locales/{en,zh-CN}.json` for key parity and references. Tauri embeds the `.json` files directly at compile time (`include_str!`), so no `.min.json` artifacts are generated.
- **Hot reload**: The renderer hot-reloads via Vite HMR (`http://localhost:5173`). Changes under `packages/desktop/src-tauri/` automatically rebuild and restart the Tauri app during `pnpm run dev`.
- **Tauri output**: Vite emits the frontend bundle to `packages/desktop/out/renderer/`. Cargo / `tauri build` emits native binaries and installers under `packages/desktop/src-tauri/target/`.
- **Path aliases** (defined in `packages/desktop/vite.config.ts`, mirrored in `vitest.config.ts` and `tsconfig.base.json`):
  - `@` → `packages/desktop/src/renderer/src`
  - `common` → `packages/desktop/src/common`
  - `@shared` → `packages/desktop/src/shared`
- **`@muyajs/core` resolution**: not a path alias — Vite and Vitest resolve it through the package's `exports` map, which points at `packages/muya/src/index.ts`. TypeScript would then pull the whole muya tree into the desktop's program, so `tsconfig.base.json` redirects the types to `../muya/lib/types/index.d.ts`; `pnpm typecheck` and `postinstall` both run `pnpm --filter @muyajs/core build:types` to emit that (git-ignored) directory.

## Contribution

- Submit PRs to the **`develop`** branch (not `main`).
- Do not commit screenshots or recordings created as PR evidence to the repository. Keep these artifacts outside the checkout and upload them directly to the PR when needed; do not add them under `docs/assets/` or other tracked directories.
- Reference the related issue in the PR description.
- Run `pnpm run lint` before submitting.
- All PRs must pass CI before merge.
- See `.github/CONTRIBUTING.md` for the full contributing guide.
