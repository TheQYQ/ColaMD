import path from 'path'
import fsPromises from 'fs/promises'
import log from 'electron-log'
import chokidar, { type FSWatcher } from 'chokidar'
import { exists } from 'common/filesystem'
import { hasMarkdownExtension, checkPathExcludePattern } from 'common/filesystem/paths'
import { getUniqueId } from '../utils'
import { loadMarkdownFile } from '../filesystem/markdown'
import { isLinux, isOsx } from '../config'
import type { BrowserWindow } from 'electron'
import type { LineEnding } from '@shared/types/files'
import type Preference from '../preferences'
import { typedSend } from '../ipc/typedSend'

// TODO(refactor): Please see GH#1035.

export const WATCHER_STABILITY_THRESHOLD = 1000
export const WATCHER_STABILITY_POLL_INTERVAL = 150

const EVENT_NAME = {
  dir: 'mt::update-object-tree' as const,
  file: 'mt::update-file' as const
}

// Both channels carry the same FileChangeDetail payload, so the union key
// stays checkable under typedSend — no runtime-built channel name needed.
type WatchType = 'dir' | 'file'

export const isUncPath = (pathname: string): boolean =>
  /^(?:\\\\|\/\/)[^\\/]+[\\/][^\\/]+/.test(pathname)

// Cheap basename check: `.git`, `.env`, `.DS_Store`, etc.
const isHiddenName = (pathname: string): boolean => {
  const name = path.basename(pathname)
  return name.startsWith('.') && name !== '.' && name !== '..'
}

/**
 * Decide whether a path should be excluded from the sidebar project tree.
 * Pure so unit tests can lock the preference matrix without a chokidar instance.
 */
export const shouldIgnoreTreePath = (
  pathname: string,
  fileInfo: { isDirectory: () => boolean } | undefined,
  prefs: {
    treePathExcludePatterns?: readonly string[]
    treeShowNonMarkdownFiles?: boolean
    treeShowHiddenFiles?: boolean
  },
  // Single-file content watchers must not inherit sidebar visibility rules —
  // e.g. an open `.notes.md` must stay watched even when hidden files are off.
  scope: 'dir' | 'file' = 'dir'
): boolean => {
  if (!fileInfo) {
    return /(?:^|[/\\])(?:node_modules|(?:.+\.asar))/.test(pathname)
  }

  if (/(?:^|[/\\])(?:node_modules|(?:.+\.asar))/.test(pathname)) {
    return true
  }

  if (checkPathExcludePattern(pathname, prefs.treePathExcludePatterns ?? [])) {
    return true
  }

  if (scope === 'dir' && !prefs.treeShowHiddenFiles && isHiddenName(pathname)) {
    return true
  }

  if (fileInfo.isDirectory()) {
    return false
  }

  if (scope === 'file' || prefs.treeShowNonMarkdownFiles) {
    return false
  }
  return !hasMarkdownExtension(pathname)
}

interface IgnoreEntry {
  windowId: number
  pathname: string
  duration: number
  start: Date
}

interface WatcherEntry {
  win: BrowserWindow
  watcher: FSWatcher
  pathname: string
  type: WatchType
  close: () => void
}

/**
 * Per-path serialization for the watcher work that reads file CONTENT.
 *
 * chokidar never awaits its async `add` / `change` handlers, and this file does
 * not await `add()` / `change()` either, so two events for the same file ran as
 * two concurrent async functions. `change()` awaits
 * `Promise.all([loadMarkdownFile(...), stat(...)])`, so whichever read finished
 * last won the push. When the earlier event's read finished last, a stale body
 * reached the renderer last, and `handleDiskChange` (contentEvents.ts) only
 * de-duplicates byte-identical content — it has no order guard — so a saved tab
 * was rewritten back to older bytes with no later event to correct it.
 *
 * Keyed by pathname, never globally: two different files must stay concurrent,
 * otherwise one large file's read would stall every unrelated change.
 *
 * Same shape as `editorBufferStore`'s `bufferWriteQueues` (a per-key never-reject
 * chain), including the property that one failure must not poison later work.
 */
const watcherWorkQueues = new Map<string, Promise<void>>()

const enqueueWatcherWork = (pathname: string, work: () => Promise<void>): Promise<void> => {
  const prev = watcherWorkQueues.get(pathname) ?? Promise.resolve()
  const next = prev.then(work)
  // The queue link must never reject, or one failure would stall every later
  // unit of work for this path. The returned promise is this link, not `next`:
  // `add` / `change` already own their error handling, so handing back a
  // never-rejecting promise keeps a rejection from surfacing as an unhandled
  // rejection at the un-awaited call site.
  const link = next.then(
    () => {},
    () => {}
  )
  watcherWorkQueues.set(pathname, link)
  // Drop the key once this chain drains and nothing newer was queued, so a long
  // session that watches many paths does not accumulate Map entries.
  void link.then(() => {
    if (watcherWorkQueues.get(pathname) === link) {
      watcherWorkQueues.delete(pathname)
    }
  })
  return link
}

const pushAdd = async (
  win: BrowserWindow,
  pathname: string,
  type: WatchType,
  endOfLine: LineEnding,
  autoGuessEncoding: boolean,
  trimTrailingNewline: number,
  autoNormalizeLineEndings: boolean
): Promise<void> => {
  const stats = await fsPromises.stat(pathname)
  const birthTime = stats.birthtime
  const mtimeMs = stats.mtimeMs
  const isMarkdown = hasMarkdownExtension(pathname)
  const file: {
    pathname: string
    name: string
    isFile: boolean
    isDirectory: boolean
    birthTime: Date
    mtimeMs: number
    isMarkdown: boolean
    data?: Awaited<ReturnType<typeof loadMarkdownFile>>
  } = {
    pathname,
    name: path.basename(pathname),
    isFile: true,
    isDirectory: false,
    birthTime,
    mtimeMs,
    isMarkdown
  }
  if (isMarkdown) {
    // HACK: But this should be removed completely in #1034/#1035.
    try {
      const data = await loadMarkdownFile(
        pathname,
        endOfLine,
        autoGuessEncoding,
        trimTrailingNewline,
        autoNormalizeLineEndings
      )
      file.data = data
    } catch (err) {
      // Only notify user about opened files.
      if (type === 'file') {
        typedSend(win.webContents, 'mt::show-notification', {
          title: 'Watcher I/O error',
          type: 'error',
          message: err instanceof Error ? err.message : String(err)
        })
        return
      }
    }
  }

  // Dir watchers may list non-markdown files when the tree filter allows it.
  // The single-file watcher stays markdown-only so mt::update-file only ever
  // carries openable documents.
  if (isMarkdown || type === 'dir') {
    typedSend(win.webContents, EVENT_NAME[type], {
      type: 'add',
      change: file
    })
  }
}

const unlink = (win: BrowserWindow, pathname: string, type: WatchType): void => {
  const file = { pathname }
  typedSend(win.webContents, EVENT_NAME[type], {
    type: 'unlink',
    change: file
  })
}

const pushChange = async (
  win: BrowserWindow,
  pathname: string,
  type: WatchType,
  endOfLine: LineEnding,
  autoGuessEncoding: boolean,
  trimTrailingNewline: number,
  autoNormalizeLineEndings: boolean
): Promise<void> => {
  if (type === 'dir') {
    // Only send mtimeMs so the sidebar can re-sort; skip loading file content.
    try {
      const stats = await fsPromises.stat(pathname)
      typedSend(win.webContents, 'mt::update-object-tree', {
        type: 'change',
        change: { pathname, mtimeMs: stats.mtimeMs }
      })
    } catch {
      // File may have been deleted between the event and the stat; ignore.
    }
    return
  }

  const isMarkdown = hasMarkdownExtension(pathname)
  if (isMarkdown) {
    try {
      const [data, stats] = await Promise.all([
        loadMarkdownFile(
          pathname,
          endOfLine,
          autoGuessEncoding,
          trimTrailingNewline,
          autoNormalizeLineEndings
        ),
        fsPromises.stat(pathname)
      ])
      const file = { pathname, data, mtimeMs: stats.mtimeMs }
      typedSend(win.webContents, 'mt::update-file', {
        type: 'change',
        change: file
      })
    } catch (err) {
      if (type === 'file') {
        typedSend(win.webContents, 'mt::show-notification', {
          title: 'Watcher I/O error',
          type: 'error',
          message: err instanceof Error ? err.message : String(err)
        })
      }
    }
  }
}

// Serialized entry points. Only the CONTENT-reading paths go through the queue:
// `add` reads the body for markdown files (the single-file watcher re-opens the
// document this way) and `change` reads it for markdown files. The directory
// watcher's `change` returns early above after a bare `stat`, so it is queued
// too — same mechanism, and it keeps a sidebar re-sort from seeing an older
// mtime after a newer one.
const add = (
  win: BrowserWindow,
  pathname: string,
  type: WatchType,
  endOfLine: LineEnding,
  autoGuessEncoding: boolean,
  trimTrailingNewline: number,
  autoNormalizeLineEndings: boolean
): Promise<void> =>
  enqueueWatcherWork(pathname, () =>
    pushAdd(
      win,
      pathname,
      type,
      endOfLine,
      autoGuessEncoding,
      trimTrailingNewline,
      autoNormalizeLineEndings
    )
  )

const change = (
  win: BrowserWindow,
  pathname: string,
  type: WatchType,
  endOfLine: LineEnding,
  autoGuessEncoding: boolean,
  trimTrailingNewline: number,
  autoNormalizeLineEndings: boolean
): Promise<void> =>
  enqueueWatcherWork(pathname, () =>
    pushChange(
      win,
      pathname,
      type,
      endOfLine,
      autoGuessEncoding,
      trimTrailingNewline,
      autoNormalizeLineEndings
    )
  )

const addDir = (win: BrowserWindow, pathname: string, type: WatchType): void => {
  if (type === 'file') return

  const directory = {
    pathname,
    name: path.basename(pathname),
    isCollapsed: true,
    isDirectory: true,
    isFile: false,
    isMarkdown: false,
    folders: [],
    files: []
  }

  typedSend(win.webContents, 'mt::update-object-tree', {
    type: 'addDir',
    change: directory
  })
}

const unlinkDir = (win: BrowserWindow, pathname: string, type: WatchType): void => {
  if (type === 'file') return

  const directory = { pathname }
  typedSend(win.webContents, 'mt::update-object-tree', {
    type: 'unlinkDir',
    change: directory
  })
}

class Watcher {
  private _preferences: Preference
  private _ignoreChangeEvents: IgnoreEntry[]
  watchers: Record<string, WatcherEntry>

  constructor(preferences: Preference) {
    this._preferences = preferences
    this._ignoreChangeEvents = []
    this.watchers = {}
  }

  watch(win: BrowserWindow, watchPath: string, type: WatchType = 'dir'): () => void {
    const usePolling =
      isOsx || isUncPath(watchPath) ? true : this._preferences.getItem<boolean>('watcherUsePolling')

    // chokidar consults `ignored` for EVERY path it considers — thousands of times
    // during a directory scan — and Preference.getItem reads preferences.json from
    // disk each call (conf has no read cache), so reading these per path turned the
    // startup scan into a multi-second sync-IO storm (5-12k reads, docs/PERF_HANDOFF
    // §11.6/§14). Snapshot once per watch instead: all three keys restart every
    // watcher when they change (the TREE_FILTER_KEYS rescan in windowManager's
    // broadcast handler), so a per-watch snapshot can never go stale.
    const treePathExcludePatterns =
      this._preferences.getItem<readonly string[]>('treePathExcludePatterns')
    const treeShowNonMarkdownFiles = this._preferences.getItem<boolean>('treeShowNonMarkdownFiles')
    const treeShowHiddenFiles = this._preferences.getItem<boolean>('treeShowHiddenFiles')

    const id = getUniqueId()

    const watcher = chokidar.watch(watchPath, {
      ignored: (pathname: string, fileInfo?: { isDirectory: () => boolean }) =>
        shouldIgnoreTreePath(
          pathname,
          fileInfo,
          {
            treePathExcludePatterns,
            treeShowNonMarkdownFiles,
            treeShowHiddenFiles
          },
          type
        ),
      ignoreInitial: type === 'file',
      persistent: true,
      ignorePermissionErrors: true,

      depth: type === 'file' ? (isOsx ? 1 : 0) : undefined,

      // Defer events until writes settle only for the file watcher, which
      // reloads file CONTENT on change and would otherwise read a partial file
      // (GH#1043). The directory watcher just lists nodes and re-sorts by mtime,
      // so deferring its `add` events only made new files appear in the sidebar
      // ~1s late (GH#3955).
      ...(type === 'file'
        ? {
          awaitWriteFinish: {
            stabilityThreshold: WATCHER_STABILITY_THRESHOLD,
            pollInterval: WATCHER_STABILITY_POLL_INTERVAL
          }
        }
        : {}),

      usePolling
      // chokidar's `ignored` callback signature varies between versions; this options
      // bag works at runtime but defies the bundled type.
    } as unknown as Parameters<typeof chokidar.watch>[1])

    let disposed = false
    let enospcReached = false
    let renameTimer: NodeJS.Timeout | null = null

    watcher
      .on('add', async (pathname: string) => {
        if (!(await this._shouldIgnoreEvent(win.id, pathname, type, usePolling))) {
          const { _preferences } = this
          const eol = _preferences.getPreferredEol() as LineEnding
          const {
            autoGuessEncoding = true,
            trimTrailingNewline = 2,
            autoNormalizeLineEndings = false
          } = _preferences.getAll()
          add(
            win,
            pathname,
            type,
            eol,
            autoGuessEncoding,
            trimTrailingNewline,
            autoNormalizeLineEndings
          )
        }
      })
      .on('change', async (pathname: string) => {
        if (!(await this._shouldIgnoreEvent(win.id, pathname, type, usePolling))) {
          const { _preferences } = this
          const eol = _preferences.getPreferredEol() as LineEnding
          const {
            autoGuessEncoding = true,
            trimTrailingNewline = 2,
            autoNormalizeLineEndings = false
          } = _preferences.getAll()
          change(
            win,
            pathname,
            type,
            eol,
            autoGuessEncoding,
            trimTrailingNewline,
            autoNormalizeLineEndings
          )
        }
      })
      .on('unlink', (pathname: string) => unlink(win, pathname, type))
      .on('addDir', (pathname: string) => addDir(win, pathname, type))
      .on('unlinkDir', (pathname: string) => unlinkDir(win, pathname, type))
      .on('raw', (event: string, subpath: string, details: unknown) => {
        if (globalThis.COLAMD_DEBUG_VERBOSE >= 3) {
          console.log('watcher: ', event, subpath, details)
        }

        // Fix atomic rename on Linux (chokidar#591).
        if (isLinux && type === 'file' && event === 'rename') {
          if (renameTimer) {
            clearTimeout(renameTimer)
          }
          renameTimer = setTimeout(async () => {
            renameTimer = null
            if (disposed) {
              return
            }

            const fileExists = await exists(watchPath)
            if (fileExists) {
              watcher.unwatch(watchPath)
              watcher.add(watchPath)
            }
          }, 150)
        }
      })
      .on('error', (error: unknown) => {
        const code = (error as NodeJS.ErrnoException)?.code
        if (code === 'ENOSPC') {
          if (!enospcReached) {
            enospcReached = true
            log.warn('inotify limit reached: Too many file descriptors are opened.')

            typedSend(win.webContents, 'mt::show-notification', {
              title: 'inotify limit reached',
              type: 'warning',
              message:
                'Cannot watch all files and file changes because too many file descriptors are opened.'
            })
          }
        } else {
          log.error('Error while watching files:', error)
        }
      })

    const closeFn = (): void => {
      disposed = true
      if (this.watchers[id]) {
        delete this.watchers[id]
      }
      if (renameTimer) {
        clearTimeout(renameTimer)
        renameTimer = null
      }
      watcher.close()
    }

    this.watchers[id] = {
      win,
      watcher,
      pathname: watchPath,
      type,
      close: closeFn
    }

    return closeFn
  }

  unwatch(win: BrowserWindow, watchPath: string, type: WatchType = 'dir'): Promise<void> {
    for (const id of Object.keys(this.watchers)) {
      const w = this.watchers[id]
      if (w.win === win && w.pathname === watchPath && w.type === type) {
        delete this.watchers[id]
        // Wait for close so a follow-up watch() does not double-handle events.
        return w.watcher.close()
      }
    }
    return Promise.resolve()
  }

  unwatchByWindowId(windowId: number): void {
    const watchers: FSWatcher[] = []
    const watchIds: string[] = []
    for (const id of Object.keys(this.watchers)) {
      const w = this.watchers[id]
      if (w.win.id === windowId) {
        watchers.push(w.watcher)
        watchIds.push(id)
      }
    }
    if (watchers.length) {
      watchIds.forEach((id) => delete this.watchers[id])
      watchers.forEach((watcher) => watcher.close())
    }
  }

  close(): void {
    Object.keys(this.watchers).forEach((id) => this.watchers[id].close())
    this.watchers = {}
    this._ignoreChangeEvents = []
  }

  /**
   * Ignore the next changed event within a certain time for the current file
   * and window. Only valid for files and "add"/"change" events.
   */
  ignoreChangedEvent(
    windowId: number,
    pathname: string,
    duration: number = WATCHER_STABILITY_THRESHOLD + WATCHER_STABILITY_POLL_INTERVAL * 2
  ): void {
    this._ignoreChangeEvents.push({ windowId, pathname, duration, start: new Date() })
  }

  /**
   * Check whether we should ignore the current event because the file may be
   * changed from ColaMD itself.
   */
  async _shouldIgnoreEvent(
    winId: number,
    pathname: string,
    type: WatchType,
    usePolling: boolean
  ): Promise<boolean> {
    if (type === 'file') {
      const { _ignoreChangeEvents } = this
      const currentTime = new Date()
      for (let i = 0; i < _ignoreChangeEvents.length; ++i) {
        const { windowId, pathname: pathToIgnore, start, duration } = _ignoreChangeEvents[i]
        if (windowId === winId && pathToIgnore === pathname) {
          _ignoreChangeEvents.splice(i, 1)
          --i

          // Modification origin is the editor and we should ignore the event.
          if (currentTime.getTime() - start.getTime() < duration) {
            return true
          }

          // Try to catch cloud drives that emit the change event not
          // immediately or re-sync the change (GH#3044).
          if (!usePolling) {
            try {
              const fileInfo = await fsPromises.stat(pathname)
              if (fileInfo.mtime.getTime() - start.getTime() < duration) {
                if (globalThis.COLAMD_DEBUG_VERBOSE >= 3) {
                  console.log(
                    `Ignoring file event after "stat": current="${currentTime.toISOString()}", start="${start.toISOString()}", file="${fileInfo.mtime.toISOString()}".`
                  )
                }
                return true
              }
            } catch (error) {
              console.error('Failed to "stat" file to determine modification time:', error)
            }
          }
        }
      }
    }
    return false
  }
}

export default Watcher
