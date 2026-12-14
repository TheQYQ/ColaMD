import { expect, test } from '@playwright/test'
import type { ElectronApplication, Page } from 'playwright'
import { closeApp, launchWithMarkdown } from './helpers'

// R1 (docs/PERF_HANDOFF.md §12.1): forcing the accessibility tree on for every
// launch cost every keystroke 10-45x on large documents (the browser process
// recomputes AX location changes for the whole document per key). The shipped
// default now leaves the tree to Chromium's screen-reader heuristic; the
// `alwaysEnableAccessibility` preference and the COLAMD_FORCE_ACCESSIBILITY
// env var (set by helpers.ts for the rest of the suite) restore the old
// guarantee. This spec pins both halves of the new contract:
//
//   1. default  -> the tree is NOT forced on;
//   2. flipping the preference on at runtime -> the tree IS enabled
//      (and flipping it back off does not disable it until restart, which is
//      why the settings row carries a "requires restart" note — once Electron
//      enables AX it cannot be cleared, measured in PERF_HANDOFF §3.5/§11.4).
//
// (1) holds on machines without assistive technology — CI runners and the
// maintainer's machine both qualify (a minimal Electron app with no AX calls
// reports false here, PERF_HANDOFF §11.4). On a machine where a screen reader
// IS running, Chromium's heuristic legitimately turns the tree on and (1)
// would fail; that path has never been validated and belongs in the NVDA
// manual checklist (docs/NVDA_MANUAL_CHECKLIST.md) first.

test.describe('accessibility shipped default (R1)', () => {
  let app: ElectronApplication
  let page: Page

  test.beforeAll(async () => {
    const launched = await launchWithMarkdown('# AX default probe\n', {
      forceAccessibility: false
    })
    app = launched.app
    page = launched.page
  })

  test.afterAll(async () => {
    if (app) await closeApp(app)
  })

  test('does not force the accessibility tree on', async () => {
    expect(await app.evaluate(({ app }) => app.isAccessibilitySupportEnabled())).toBe(false)
  })

  test('flipping the preference on enables the tree; off leaves it until restart', async () => {
    await page.evaluate(() => {
      window.electron.ipcRenderer.send('mt::set-user-preference', {
        alwaysEnableAccessibility: true
      })
    })
    await expect
      .poll(() => app.evaluate(({ app }) => app.isAccessibilitySupportEnabled()), { timeout: 5000 })
      .toBe(true)

    // Turning the preference back off must not claim the tree is gone: Electron
    // cannot disable AX once enabled, so the settings row documents a restart.
    await page.evaluate(() => {
      window.electron.ipcRenderer.send('mt::set-user-preference', {
        alwaysEnableAccessibility: false
      })
    })
    await page.waitForTimeout(300)
    expect(await app.evaluate(({ app }) => app.isAccessibilitySupportEnabled())).toBe(true)
  })
})
