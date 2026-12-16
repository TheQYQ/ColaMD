import { expect, test } from '@playwright/test'
import type { ElectronApplication, Page } from 'playwright'
import {
  closeApp,
  ensureTocVisible,
  enterSourceMode,
  exitSourceMode,
  launchWithMarkdown,
  placeCaretInEditor,
  sendIpcToRenderer,
  waitForMenuReady
} from './helpers'

// Step 0 of the Rust plan (baseline report: packages/muya/docs/perf-baseline.md):
// the app-level metric matrix. Measurement, not a regression gate, so opt-in.
// Run with COLAMD_PERF_MATRIX=1; add COLAMD_PERF_MATRIX_FULL=1 for the 10MB tier.
//
// Every line is `[perf-matrix]` prefixed console output; the report quotes them
// as-is. Metrics are bounded and logged one by one so a slow path on the 1MB
// tier never hides the numbers that did finish.
// prettier-ignore
test.skip(process.env.COLAMD_PERF_MATRIX !== '1', 'app perf matrix benchmark — set COLAMD_PERF_MATRIX=1 to run')

const KB = 1024
const SIZES = [
  { label: '10KB', bytes: 10 * KB },
  { label: '100KB', bytes: 100 * KB },
  { label: '1MB', bytes: KB * KB },
  ...(process.env.COLAMD_PERF_MATRIX_FULL === '1' ? [{ label: '10MB', bytes: 10 * KB * KB }] : [])
]

const KEY_BATCH = 40
const RUNS = 5

// Mixed inline/block content: headings drive the TOC, lists and inline marks
// exercise the inline renderer, CJK keeps the fixture representative.
const buildDoc = (targetBytes: number): string => {
  const parts: string[] = []
  let bytes = 0
  let i = 0
  while (bytes < targetBytes) {
    const line =
      i % 50 === 0
        ? `# Heading ${i}`
        : i % 7 === 0
          ? `- item ${i} with **bold** and \`code\` 中英混排`
          : `第 ${i} 行：混合内容 filler text for the perf matrix benchmark.`
    parts.push(line, '')
    bytes += Buffer.byteLength(line, 'utf8') + 2
    i++
  }
  return `${parts.join('\n')}\n`
}

const median = (values: number[]): number => {
  const sorted = [...values].sort((a, b) => a - b)
  return sorted[Math.floor(sorted.length / 2)]
}

// Electron ProcessMetric.memory.workingSetSize is in KB.
const totalRssKb = (app: ElectronApplication): Promise<number> =>
  app.evaluate(({ app: electronApp }) =>
    electronApp.getAppMetrics().reduce((sum, metric) => sum + metric.memory.workingSetSize, 0)
  )

const timed = async <T>(
  label: string,
  fn: () => Promise<T>,
  timeoutMs = 60_000
): Promise<T | null> => {
  try {
    return await Promise.race([
      fn(),
      new Promise<never>((_resolve, reject) =>
        setTimeout(() => reject(new Error(`timeout ${timeoutMs}ms`)), timeoutMs)
      )
    ])
  } catch (error) {
    console.log(`[perf-matrix] ${label} error=${(error as Error).message}`)
    return null
  }
}

// One batch of keys typed back-to-back; wall clock / batch. Playwright awaits
// each key and the renderer handles it synchronously, so this includes the
// per-key CDP constant (~5ms) exactly like source-mode-perf.bench.spec.ts.
const typeBatch = async (page: Page): Promise<number> => {
  await placeCaretInEditor(page)
  const text = 'abcdefghij'.repeat(KEY_BATCH / 10)
  const started = Date.now()
  await page.keyboard.type(text)
  return (Date.now() - started) / KEY_BATCH
}

const scrollSample = (page: Page): Promise<{ fps: number; frames: number }> =>
  page.evaluate(async () => {
    const el = document.querySelector('.editor-component') as HTMLElement | null
    if (!el) return { fps: 0, frames: 0 }
    const started = performance.now()
    let frames = 0
    for (let i = 0; i < 30; i++) {
      el.scrollTop = i * 600
      await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()))
      frames++
    }
    return { fps: frames / ((performance.now() - started) / 1000), frames }
  })

// A single TOC jump is noisy enough to invent regressions: one run showed
// 99ms before the sweep-on-first-paint change and 157ms after, while a
// 6-sample A/B on the same machine measured a 43ms median on BOTH sides.
// Sample it a few times (resetting the viewport so every sample is a real
// jump) and report the median.
const TOC_JUMP_SAMPLES = 3

const tocJump = async (app: ElectronApplication, page: Page): Promise<number> => {
  await ensureTocVisible(app, page)
  const item = page.locator('.side-bar-toc .el-tree-node__label').last()
  const samples: number[] = []

  for (let i = 0; i < TOC_JUMP_SAMPLES; i++) {
    // Back to the top first: after a jump the container already sits at the
    // destination, so a repeated click would move nothing.
    await page.evaluate(() => {
      const el = document.querySelector('.editor-component') as HTMLElement | null
      if (el) el.scrollTop = 0
    })
    await page.waitForTimeout(500)

    const started = Date.now()
    await item.click()
    await page.waitForFunction(
      () =>
        ((document.querySelector('.editor-component') as HTMLElement | null)?.scrollTop ?? 0) > 100,
      null,
      { timeout: 30_000 }
    )
    samples.push(Date.now() - started)
  }

  return median(samples)
}

const sourceToggle = async (
  app: ElectronApplication,
  page: Page
): Promise<{ inMs: number; outMs: number }> => {
  let started = Date.now()
  await enterSourceMode(page, app)
  const inMs = Date.now() - started
  started = Date.now()
  await exitSourceMode(page, app)
  return { inMs, outMs: Date.now() - started }
}

const saveLatency = async (app: ElectronApplication, page: Page): Promise<number> => {
  await placeCaretInEditor(page)
  await page.keyboard.type('x')
  const started = Date.now()
  await sendIpcToRenderer(app, 'mt::editor-ask-file-save')
  await expect
    .poll(() => page.evaluate(() => !document.querySelector('.editor-tabs li.unsaved')), {
      timeout: 30_000
    })
    .toBe(true)
  return Date.now() - started
}

test('startup (empty document)', async () => {
  const started = Date.now()
  const { app } = await launchWithMarkdown('', { forceAccessibility: false })
  try {
    await waitForMenuReady(app)
    // launchWithMarkdown() waits for the editor and the menu; the 500ms fixed
    // settle inside launchElectron() is included. Compare runs, not absolutes.
    console.log(`[perf-matrix] startup ms=${Date.now() - started} rssKB=${await totalRssKb(app)}`)
  } finally {
    await closeApp(app)
  }
})

for (const size of SIZES) {
  test(`open and interact: ${size.label}`, async () => {
    test.setTimeout(600_000)
    const doc = buildDoc(size.bytes)
    const started = Date.now()
    const { app, page } = await launchWithMarkdown(doc, { forceAccessibility: false })
    const openMs = Date.now() - started
    try {
      console.log(`[perf-matrix] ${size.label} openMs=${openMs} rssKB=${await totalRssKb(app)}`)

      const keySamples: number[] = []
      for (let i = 0; i < RUNS; i++) {
        const sample = await timed(`${size.label} keystroke#${i}`, () => typeBatch(page))
        if (sample !== null) keySamples.push(sample)
      }
      if (keySamples.length > 0) {
        console.log(
          `[perf-matrix] ${size.label} keyP50=${median(keySamples).toFixed(2)} ` +
            `keySamples=${keySamples.map((v) => v.toFixed(2)).join(',')}`
        )
      }

      const scroll = await timed(`${size.label} scroll`, () => scrollSample(page), 120_000)
      if (scroll) {
        console.log(
          `[perf-matrix] ${size.label} fps=${scroll.fps.toFixed(1)} frames=${scroll.frames}`
        )
      }

      const tocMs = await timed(`${size.label} tocJump`, () => tocJump(app, page), 60_000)
      if (tocMs !== null) console.log(`[perf-matrix] ${size.label} tocJumpMs=${tocMs}`)

      const toggle = await timed(
        `${size.label} sourceToggle`,
        () => sourceToggle(app, page),
        180_000
      )
      if (toggle) {
        console.log(
          `[perf-matrix] ${size.label} sourceInMs=${toggle.inMs} sourceOutMs=${toggle.outMs}`
        )
      }

      const saveMs = await timed(`${size.label} save`, () => saveLatency(app, page), 60_000)
      if (saveMs !== null) console.log(`[perf-matrix] ${size.label} saveMs=${saveMs}`)
    } finally {
      await closeApp(app)
    }
  })
}
