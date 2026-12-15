import crypto from 'crypto'
import fs from 'fs'
import path from 'path'
import writeFileAtomic from 'write-file-atomic'
import { ipcMain } from 'electron'
import type { VersionSnapshot, VersionSnapshotMeta } from '@shared/types/ipc'
import { typedHandle } from '../ipc/typedHandle'

/**
 * One row of a document's history index. The markdown body does NOT live here:
 * it is a separate file next to the index, so listing a history never reads
 * (or rewrites) the bodies.
 */
interface StoredSnapshot {
  id: string
  timestamp: number
  label: string
  byteLength: number
  /** File name (inside the per-document directory) holding the markdown body. */
  file: string
  /** sha1 of the body — dedupes a re-save without reading the body back. */
  hash: string
}

interface VersionHistoryIndex {
  pathname: string
  snapshots: StoredSnapshot[]
}

const MAX_SNAPSHOTS_PER_FILE = 50
const INDEX_FILE = 'index.json'
const LEGACY_SUFFIX = '.json'

/**
 * VersionHistoryStore persists per-file document snapshots ("version history")
 * to disk. The renderer triggers a snapshot on save / auto-save / idle / tab
 * close; the panel in the sidebar lists them and can restore any version.
 *
 * Layout on disk (one directory per document):
 *   `{userData}/versionHistory/{sha1(pathname)}/index.json`   metadata only
 *   `{userData}/versionHistory/{sha1(pathname)}/{file}.md`     one body per snapshot
 *
 * Why this shape: the previous layout kept every body inside ONE json file,
 * so each save re-read and re-wrote the whole history — with the 50-snapshot
 * cap on a 1MB document that is ~50MB of synchronous read + parse + write in
 * the main process per save (measured: 26ms → 424ms as the history fills).
 * Splitting the bodies out makes a save O(one body) instead of O(all bodies),
 * and makes listing a history a single small read.
 *
 * A legacy single-file layout (`{sha1(pathname)}.json`) is migrated on first
 * access, so existing users keep their history.
 *
 * IPC registration is split into `registerIpcHandlers()` so the storage logic
 * stays unit-testable in a plain Node/jsdom environment (no Electron needed).
 */
class VersionHistoryStore {
  private readonly basePath: string

  constructor(basePath: string) {
    this.basePath = basePath
    this._ensureDir()
  }

  /**
   * Wire up the IPC handlers that delegate to this instance's storage methods.
   * Call once from the main process after construction. No-op in test
   * environments where `ipcMain` is unavailable.
   */
  registerIpcHandlers(): void {
    if (typeof ipcMain === 'undefined' || !ipcMain.handle) return

    // The read handlers take a pathname purely as the store key — it is hashed
    // into a directory name inside this directory and never used to touch the
    // filesystem — and every returned byte previously entered the store through
    // `save` from the same renderer, so these channels hand back nothing the
    // calling renderer could not already have. They therefore stay outside the
    // pathScope read rules (same reasoning as the boolean probes in ipc/fs.ts).
    typedHandle('mt::version-history:list', (_e, pathname: string) => {
      return this.getSnapshotMetas(pathname)
    })
    typedHandle('mt::version-history:get-content', (_e, pathname: string, id: string) => {
      return this.getSnapshotContent(pathname, id)
    })
    typedHandle('mt::version-history:delete', (_e, pathname: string, id: string) => {
      return this.deleteSnapshot(pathname, id)
    })
    typedHandle('mt::version-history:clear', (_e, pathname: string) => {
      return this.clearHistory(pathname)
    })
    typedHandle('mt::version-history:save', (_e, snapshot: VersionSnapshot) => {
      return this.saveSnapshot(snapshot)
    })
  }

  // ---------------------------------------------------------------------------
  // Public API (called via IPC in production, directly in tests)
  // ---------------------------------------------------------------------------

  /**
   * Persist a snapshot for `pathname`. Deduplicates against the latest entry
   * (no-op if content is byte-identical) and evicts the oldest once the cap is
   * hit. Returns the stored snapshot, or null when deduplicated away.
   */
  async saveSnapshot(snapshot: VersionSnapshot): Promise<VersionSnapshot | null> {
    // Renderer-forgable payloads must not reach crypto/fs with junk: a
    // missing pathname used to throw deep inside sha1 hashing.
    if (
      !snapshot ||
      typeof snapshot.pathname !== 'string' ||
      !snapshot.pathname ||
      typeof snapshot.markdown !== 'string' ||
      typeof snapshot.id !== 'string'
    ) {
      return null
    }

    const index = this._readIndex(snapshot.pathname)

    // The newest body decides whether this save is a duplicate. The index
    // carries a hash of it, so the comparison costs no disk read.
    const hash = this._hash(snapshot.markdown)
    const last = index.snapshots[index.snapshots.length - 1]
    if (last && last.hash === hash) {
      return null
    }

    const file = this._contentFileName(snapshot.id)
    const dir = this._dirFor(snapshot.pathname)

    // Body first, index second: an index that references a missing body is
    // worse than an orphaned body file, and the reverse order can produce it.
    this._writeContent(dir, file, snapshot.markdown)

    index.snapshots.push({
      id: snapshot.id,
      timestamp: snapshot.timestamp,
      label: snapshot.label,
      byteLength: snapshot.byteLength,
      file,
      hash
    })

    while (index.snapshots.length > MAX_SNAPSHOTS_PER_FILE) {
      const evicted = index.snapshots.shift()
      if (evicted) this._deleteContent(dir, evicted.file)
    }

    this._writeIndex(snapshot.pathname, index)
    return snapshot
  }

  /** All snapshots for `pathname`, newest last. Returns [] when none exist. */
  getSnapshots(pathname: string): VersionSnapshot[] {
    return this._readIndex(pathname).snapshots.map((s) => ({
      id: s.id,
      pathname,
      timestamp: s.timestamp,
      label: s.label,
      byteLength: s.byteLength,
      markdown: this._readContent(this._dirFor(pathname), s.file) ?? ''
    }))
  }

  /**
   * Metadata for every snapshot of `pathname`, newest last, without the
   * markdown bodies (the list IPC must not ship up to 50 full documents).
   *
   * Reads the index only — the bodies stay on disk until they are asked for.
   */
  getSnapshotMetas(pathname: string): VersionSnapshotMeta[] {
    return this._readIndex(pathname).snapshots.map((s) => ({
      id: s.id,
      pathname,
      timestamp: s.timestamp,
      label: s.label,
      byteLength: s.byteLength
    }))
  }

  /** Full markdown content of a single snapshot, or null when not found. */
  getSnapshotContent(pathname: string, id: string): string | null {
    const entry = this._readIndex(pathname).snapshots.find((s) => s.id === id)
    if (!entry) return null
    return this._readContent(this._dirFor(pathname), entry.file)
  }

  /** Remove one snapshot by id. Returns true if it existed and was removed. */
  deleteSnapshot(pathname: string, id: string): boolean {
    const index = this._readIndex(pathname)
    const idx = index.snapshots.findIndex((s) => s.id === id)
    if (idx === -1) return false

    const [removed] = index.snapshots.splice(idx, 1)
    this._writeIndex(pathname, index)
    if (removed) this._deleteContent(this._dirFor(pathname), removed.file)
    return true
  }

  /** Drop the entire history for a file (e.g. when the user clears it). */
  clearHistory(pathname: string): boolean {
    const dir = this._dirFor(pathname)
    const legacy = this._legacyFileFor(pathname)
    let cleared = false

    if (fs.existsSync(dir)) {
      try {
        fs.rmSync(dir, { recursive: true, force: true })
        cleared = true
      } catch {
        // fall through to the legacy file
      }
    }
    if (fs.existsSync(legacy)) {
      try {
        fs.unlinkSync(legacy)
        cleared = true
      } catch {
        // keep whatever we already removed
      }
    }
    return cleared
  }

  // ---------------------------------------------------------------------------
  // Internals
  // ---------------------------------------------------------------------------

  private _ensureDir(): void {
    if (!fs.existsSync(this.basePath)) {
      fs.mkdirSync(this.basePath, { recursive: true })
    }
  }

  /** SHA-1 of the absolute pathname → stable, cross-platform directory name. */
  private _historyDirName(pathname: string): string {
    return crypto.createHash('sha1').update(pathname).digest('hex')
  }

  private _dirFor(pathname: string): string {
    return path.join(this.basePath, this._historyDirName(pathname))
  }

  /** Pre-split layout: one json file per document, bodies inside it. */
  private _legacyFileFor(pathname: string): string {
    return path.join(this.basePath, `${this._historyDirName(pathname)}${LEGACY_SUFFIX}`)
  }

  private _hash(markdown: string): string {
    return crypto.createHash('sha1').update(markdown, 'utf8').digest('hex')
  }

  /**
   * Body file name for a snapshot id. The id comes from the renderer, so it is
   * hashed instead of used verbatim (a forged id must not steer the path), and
   * a random suffix keeps two saves of the same id from overwriting each other.
   */
  private _contentFileName(id: string): string {
    const digest = crypto.createHash('sha1').update(id).digest('hex').slice(0, 16)
    return `${digest}-${crypto.randomBytes(6).toString('hex')}.md`
  }

  private _readIndex(pathname: string): VersionHistoryIndex {
    this._migrateLegacy(pathname)

    const indexPath = path.join(this._dirFor(pathname), INDEX_FILE)
    if (!fs.existsSync(indexPath)) {
      return { pathname, snapshots: [] }
    }

    try {
      const parsed = JSON.parse(fs.readFileSync(indexPath, 'utf8')) as VersionHistoryIndex
      if (!parsed || !Array.isArray(parsed.snapshots)) {
        return { pathname, snapshots: [] }
      }
      return { pathname, snapshots: parsed.snapshots }
    } catch {
      return { pathname, snapshots: [] }
    }
  }

  private _writeIndex(pathname: string, index: VersionHistoryIndex): void {
    const dir = this._dirFor(pathname)
    if (!fs.existsSync(dir)) {
      fs.mkdirSync(dir, { recursive: true })
    }
    writeFileAtomic.sync(path.join(dir, INDEX_FILE), JSON.stringify(index), 'utf8')
  }

  private _writeContent(dir: string, file: string, markdown: string): void {
    if (!fs.existsSync(dir)) {
      fs.mkdirSync(dir, { recursive: true })
    }
    writeFileAtomic.sync(path.join(dir, file), markdown, 'utf8')
  }

  private _readContent(dir: string, file: string): string | null {
    const filePath = path.join(dir, file)
    if (!fs.existsSync(filePath)) return null
    try {
      return fs.readFileSync(filePath, 'utf8')
    } catch {
      return null
    }
  }

  private _deleteContent(dir: string, file: string): void {
    const filePath = path.join(dir, file)
    try {
      if (fs.existsSync(filePath)) fs.unlinkSync(filePath)
    } catch {
      // a leftover body file is harmless; the index no longer points at it
    }
  }

  /**
   * Convert a pre-split history file into the directory layout. Runs at most
   * once per document: afterwards the index exists and the legacy file is
   * gone. A legacy file that cannot be parsed is treated as empty history
   * (same behaviour as the old reader) and removed.
   *
   * The "index exists" check (not "directory exists") is what makes a crashed
   * migration recoverable: a half-written directory has no index yet, so the
   * legacy file is still there and the conversion runs again.
   */
  private _migrateLegacy(pathname: string): void {
    const dir = this._dirFor(pathname)
    if (fs.existsSync(path.join(dir, INDEX_FILE))) return

    const legacyPath = this._legacyFileFor(pathname)
    if (!fs.existsSync(legacyPath)) return

    let legacy: { pathname: string; snapshots: VersionSnapshot[] } | null = null
    try {
      const parsed = JSON.parse(fs.readFileSync(legacyPath, 'utf8'))
      if (parsed && Array.isArray(parsed.snapshots)) legacy = parsed
    } catch {
      legacy = null
    }

    if (legacy) {
      const snapshots = legacy.snapshots
        .filter((s) => s && typeof s.id === 'string' && typeof s.markdown === 'string')
        .slice(-MAX_SNAPSHOTS_PER_FILE)
      const index: VersionHistoryIndex = { pathname, snapshots: [] }
      for (const snapshot of snapshots) {
        const file = this._contentFileName(snapshot.id)
        this._writeContent(dir, file, snapshot.markdown)
        index.snapshots.push({
          id: snapshot.id,
          timestamp: snapshot.timestamp,
          label: snapshot.label,
          byteLength: snapshot.byteLength,
          file,
          hash: this._hash(snapshot.markdown)
        })
      }
      this._writeIndex(pathname, index)
    }

    try {
      fs.unlinkSync(legacyPath)
    } catch {
      // the migrated copy is authoritative either way
    }
  }
}

export default VersionHistoryStore
