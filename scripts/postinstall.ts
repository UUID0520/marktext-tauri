#!/usr/bin/env node
/* eslint-disable @typescript-eslint/ban-ts-comment, @typescript-eslint/no-require-imports */
// @ts-nocheck
/**
 * Cross-platform postinstall for Tauri-backed MarkText:
 * 1. Validate locale files.
 * 2. Emit @muyajs/core typings for IDE/typecheck resolution.
 */

const { execSync } = require('child_process')
const path = require('path')

const repoRoot = path.join(__dirname, '..')

function run(cmd, opts = {}) {
  const { cwd = repoRoot, env = {} } = opts
  execSync(cmd, { stdio: 'inherit', cwd, env: { ...process.env, ...env } })
}

console.log('Validating locales...')
run('pnpm tsx scripts/minify-locales.ts')

console.log('Emitting muya typings...')
run('pnpm --filter @muyajs/core build:types')
