import { defineConfig } from '@playwright/test'

// Keep this config at the package root, where Playwright is invoked and auto-loads it.
export default defineConfig({
  testDir: './test/e2e',
  testMatch: '**/*.spec.ts',
  workers: 1,
  fullyParallel: false,
  timeout: 60_000,
  expect: {
    timeout: 15_000
  },
  reporter: 'list'
})
