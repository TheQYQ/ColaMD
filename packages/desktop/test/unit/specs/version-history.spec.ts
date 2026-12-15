import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  readFileSync,
  readdirSync,
  writeFileSync
} from 'fs'
import { tmpdir } from 'os'
import path from 'path'
import crypto from 'crypto'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { VersionSnapshot } from '@shared/types/ipc'
import VersionHistoryStore from 'main_renderer/versionHistory'

const dirs: string[] = []
function tempDir(): string {
  const d = mkdtempSync(path.join(tmpdir(), 'mt-vh-'))
  dirs.push(d)
  return d
}

/** The single body file of a document directory (everything but the index). */
function bodyFile(files: string[]): string {
  const found = files.find((f) => f !== 'index.json')
  if (!found) throw new Error(`no body file in ${files.join(', ')}`)
  return found
}

afterEach(() => {
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true })
})

// ---------------------------------------------------------------------------
// Unit tests for the pure storage logic. We exercise VersionHistoryStore by
// driving its methods directly (no Electron IPC needed).
// ---------------------------------------------------------------------------

describe('VersionHistoryStore — snapshot lifecycle', () => {
  let store: {
    saveSnapshot: (s: VersionSnapshot) => Promise<VersionSnapshot | null>
    getSnapshots: (p: string) => VersionSnapshot[]
    getSnapshotContent: (p: string, id: string) => string | null
    deleteSnapshot: (p: string, id: string) => boolean
    clearHistory: (p: string) => boolean
  }

  let basePath: string

  beforeEach(async () => {
    basePath = tempDir()
    const instance = new VersionHistoryStore(basePath)

    store = {
      saveSnapshot: (s: VersionSnapshot) => instance.saveSnapshot(s),
      getSnapshots: (p: string) => instance.getSnapshots(p),
      getSnapshotContent: (p: string, id: string) => instance.getSnapshotContent(p, id),
      deleteSnapshot: (p: string, id: string) => instance.deleteSnapshot(p, id),
      clearHistory: (p: string) => instance.clearHistory(p)
    }
  })

  it('stores and retrieves a snapshot', async () => {
    const snap: VersionSnapshot = {
      id: 'test-1',
      pathname: '/foo/bar.md',
      timestamp: 1000,
      markdown: '# Hello',
      label: 'Manual Save',
      byteLength: 7
    }

    const saved = await store.saveSnapshot(snap)
    expect(saved).not.toBeNull()

    const list = store.getSnapshots('/foo/bar.md')
    expect(list).toHaveLength(1)
    expect(list[0].id).toBe('test-1')
  })

  it('returns empty array for unknown file', () => {
    expect(store.getSnapshots('/nonexistent.md')).toEqual([])
  })

  it('deduplicates identical content', async () => {
    const snap1: VersionSnapshot = {
      id: 'a',
      pathname: '/doc.md',
      timestamp: 1000,
      markdown: 'same content',
      label: 'Manual Save',
      byteLength: 12
    }
    const snap2: VersionSnapshot = {
      id: 'b',
      pathname: '/doc.md',
      timestamp: 2000,
      markdown: 'same content',
      label: 'Auto-save',
      byteLength: 12
    }

    await store.saveSnapshot(snap1)
    const result = await store.saveSnapshot(snap2)

    expect(result).toBeNull()
    expect(store.getSnapshots('/doc.md')).toHaveLength(1)
  })

  it('keeps different content as separate snapshots', async () => {
    await store.saveSnapshot({
      id: 'a',
      pathname: '/doc.md',
      timestamp: 1000,
      markdown: 'version 1',
      label: 'Manual Save',
      byteLength: 9
    })
    await store.saveSnapshot({
      id: 'b',
      pathname: '/doc.md',
      timestamp: 2000,
      markdown: 'version 2',
      label: 'Auto-save',
      byteLength: 9
    })

    const list = store.getSnapshots('/doc.md')
    expect(list).toHaveLength(2)
    expect(list.map((s) => s.id)).toEqual(['a', 'b'])
  })

  it('retrieves content by snapshot id', async () => {
    await store.saveSnapshot({
      id: 'snap-x',
      pathname: '/doc.md',
      timestamp: 1000,
      markdown: 'retrievable content',
      label: 'Idle',
      byteLength: 18
    })

    expect(store.getSnapshotContent('/doc.md', 'snap-x')).toBe('retrievable content')
    expect(store.getSnapshotContent('/doc.md', 'nonexistent')).toBeNull()
  })

  it('deletes a specific snapshot', async () => {
    await store.saveSnapshot({
      id: 'keep',
      pathname: '/doc.md',
      timestamp: 1000,
      markdown: 'keep me',
      label: 'Manual Save',
      byteLength: 7
    })
    await store.saveSnapshot({
      id: 'remove',
      pathname: '/doc.md',
      timestamp: 2000,
      markdown: 'remove me',
      label: 'Auto-save',
      byteLength: 9
    })

    const deleted = store.deleteSnapshot('/doc.md', 'remove')
    expect(deleted).toBe(true)

    const list = store.getSnapshots('/doc.md')
    expect(list).toHaveLength(1)
    expect(list[0].id).toBe('keep')
  })

  it('returns false when deleting non-existent snapshot', () => {
    expect(store.deleteSnapshot('/doc.md', 'nope')).toBe(false)
  })

  it('clears all history for a file', async () => {
    await store.saveSnapshot({
      id: 'a',
      pathname: '/doc.md',
      timestamp: 1000,
      markdown: 'content',
      label: 'Manual Save',
      byteLength: 7
    })

    const cleared = store.clearHistory('/doc.md')
    expect(cleared).toBe(true)
    expect(store.getSnapshots('/doc.md')).toEqual([])
  })

  it('returns false when clearing non-existent history', () => {
    expect(store.clearHistory('/never-existed.md')).toBe(false)
  })

  it('isolates histories by pathname', async () => {
    await store.saveSnapshot({
      id: 'a',
      pathname: '/file-a.md',
      timestamp: 1000,
      markdown: 'content a',
      label: 'Manual Save',
      byteLength: 9
    })
    await store.saveSnapshot({
      id: 'b',
      pathname: '/file-b.md',
      timestamp: 1000,
      markdown: 'content b',
      label: 'Manual Save',
      byteLength: 9
    })

    expect(store.getSnapshots('/file-a.md')).toHaveLength(1)
    expect(store.getSnapshots('/file-b.md')).toHaveLength(1)
    expect(store.getSnapshots('/file-a.md')[0].markdown).toBe('content a')
    expect(store.getSnapshots('/file-b.md')[0].markdown).toBe('content b')
  })

  it('caps snapshots at MAX_SNAPSHOTS_PER_FILE (FIFO eviction)', async () => {
    // Insert 52 snapshots (cap is 50).
    for (let i = 0; i < 52; i++) {
      await store.saveSnapshot({
        id: `snap-${i}`,
        pathname: '/big.md',
        timestamp: i,
        markdown: `content-${i}`,
        label: 'Idle',
        byteLength: 9
      })
    }

    const list = store.getSnapshots('/big.md')
    expect(list).toHaveLength(50)
    // Oldest two should be evicted.
    expect(list[0].id).toBe('snap-2')
    expect(list[49].id).toBe('snap-51')
  })

  it('persists snapshots to disk (survives instance recreation)', async () => {
    // First instance writes.
    const instance1 = new VersionHistoryStore(basePath)
    await instance1.saveSnapshot({
      id: 'persisted',
      pathname: '/persist.md',
      timestamp: 42,
      markdown: 'durable',
      label: 'Manual Save',
      byteLength: 7
    })

    // Second instance reads from same directory.
    const instance2 = new VersionHistoryStore(basePath)
    const list = instance2.getSnapshots('/persist.md')
    expect(list).toHaveLength(1)
    expect(list[0].markdown).toBe('durable')
  })

  it('writes bodies as separate files next to a metadata-only index', async () => {
    const instance = new VersionHistoryStore(basePath)

    await instance.saveSnapshot({
      id: 'json-test',
      pathname: '/json-test.md',
      timestamp: 1000,
      markdown: 'json content',
      label: 'Manual Save',
      byteLength: 12
    })

    // One directory per document …
    const entries = readdirSync(basePath)
    expect(entries).toHaveLength(1)
    expect(entries[0]).toBe(crypto.createHash('sha1').update('/json-test.md').digest('hex'))

    // … holding a metadata index and one body file.
    const files = readdirSync(path.join(basePath, entries[0]))
    expect(files).toContain('index.json')

    const parsed = JSON.parse(
      readFileSync(path.join(basePath, entries[0], 'index.json'), 'utf8')
    ) as {
      pathname: string
      snapshots: { id: string; markdown?: string }[]
    }
    expect(parsed.pathname).toBe('/json-test.md')
    expect(parsed.snapshots).toHaveLength(1)
    expect(parsed.snapshots[0].id).toBe('json-test')
    // The body must NOT be in the index — that is the whole point of the split.
    expect('markdown' in parsed.snapshots[0]).toBe(false)

    const body = bodyFile(files)
    expect(readFileSync(path.join(basePath, entries[0], body), 'utf8')).toBe('json content')
  })

  it('does not rewrite older bodies when a new snapshot is saved', async () => {
    const instance = new VersionHistoryStore(basePath)
    await instance.saveSnapshot({
      id: 'first',
      pathname: '/append.md',
      timestamp: 1000,
      markdown: 'first body',
      label: 'Manual Save',
      byteLength: 10
    })

    const dir = path.join(basePath, crypto.createHash('sha1').update('/append.md').digest('hex'))
    const firstBody = bodyFile(readdirSync(dir))
    const before = readFileSync(path.join(dir, firstBody), 'utf8')

    await instance.saveSnapshot({
      id: 'second',
      pathname: '/append.md',
      timestamp: 2000,
      markdown: 'second body',
      label: 'Auto-save',
      byteLength: 11
    })

    // The older body is untouched — a save costs one body, not all of them.
    expect(readFileSync(path.join(dir, firstBody), 'utf8')).toBe(before)
    expect(readdirSync(dir).filter((f) => f !== 'index.json')).toHaveLength(2)
  })

  it('lists snapshots without reading their bodies', async () => {
    const instance = new VersionHistoryStore(basePath)
    await instance.saveSnapshot({
      id: 'm1',
      pathname: '/meta-only.md',
      timestamp: 1000,
      markdown: 'the body itself',
      label: 'Manual Save',
      byteLength: 15
    })

    const dir = path.join(basePath, crypto.createHash('sha1').update('/meta-only.md').digest('hex'))
    const body = bodyFile(readdirSync(dir))
    // Drop the body: the metadata list must still work, the preview must not.
    rmSync(path.join(dir, body))

    expect(instance.getSnapshotMetas('/meta-only.md')).toHaveLength(1)
    expect(instance.getSnapshotMetas('/meta-only.md')[0].id).toBe('m1')
    expect(instance.getSnapshotContent('/meta-only.md', 'm1')).toBeNull()
  })

  it('migrates a legacy single-file history into the split layout', async () => {
    const hash = crypto.createHash('sha1').update('/legacy.md').digest('hex')
    const legacy = {
      pathname: '/legacy.md',
      snapshots: [
        {
          id: 'old-1',
          pathname: '/legacy.md',
          timestamp: 1000,
          markdown: 'legacy body one',
          label: 'Manual Save',
          byteLength: 15
        },
        {
          id: 'old-2',
          pathname: '/legacy.md',
          timestamp: 2000,
          markdown: 'legacy body two',
          label: 'Auto-save',
          byteLength: 15
        }
      ]
    }
    writeFileSync(path.join(basePath, `${hash}.json`), JSON.stringify(legacy), 'utf8')

    const instance = new VersionHistoryStore(basePath)
    const list = instance.getSnapshots('/legacy.md')
    expect(list).toHaveLength(2)
    expect(list.map((s) => s.id)).toEqual(['old-1', 'old-2'])
    expect(list[0].markdown).toBe('legacy body one')
    expect(list[1].markdown).toBe('legacy body two')

    // The legacy file is gone once the split layout exists.
    expect(existsSync(path.join(basePath, `${hash}.json`))).toBe(false)
    expect(existsSync(path.join(basePath, hash))).toBe(true)
  })

  it('treats a corrupted legacy file as empty history', () => {
    const hash = crypto.createHash('sha1').update('/corrupt.md').digest('hex')
    writeFileSync(path.join(basePath, `${hash}.json`), '{ invalid json', 'utf8')

    const instance = new VersionHistoryStore(basePath)
    expect(instance.getSnapshots('/corrupt.md')).toEqual([])
  })

  it('re-runs the migration when a previous one was cut short', () => {
    const hash = crypto.createHash('sha1').update('/half-migrated.md').digest('hex')
    const legacy = {
      pathname: '/half-migrated.md',
      snapshots: [
        {
          id: 'kept',
          pathname: '/half-migrated.md',
          timestamp: 1000,
          markdown: 'survives the crash',
          label: 'Manual Save',
          byteLength: 17
        }
      ]
    }
    writeFileSync(path.join(basePath, `${hash}.json`), JSON.stringify(legacy), 'utf8')
    // A directory without an index = a migration that died half way.
    mkdirSync(path.join(basePath, hash), { recursive: true })

    const instance = new VersionHistoryStore(basePath)
    const list = instance.getSnapshots('/half-migrated.md')
    expect(list).toHaveLength(1)
    expect(list[0].markdown).toBe('survives the crash')
  })

  it('getSnapshotMetas returns metadata without the markdown bodies', async () => {
    const instance = new VersionHistoryStore(basePath)
    await instance.saveSnapshot({
      id: 'm1',
      pathname: '/meta.md',
      timestamp: 1000,
      markdown: 'the body itself',
      label: 'Manual Save',
      byteLength: 15
    })

    const metas = instance.getSnapshotMetas('/meta.md')
    expect(metas).toHaveLength(1)
    expect(metas[0]).toEqual({
      id: 'm1',
      pathname: '/meta.md',
      timestamp: 1000,
      label: 'Manual Save',
      byteLength: 15
    })
    expect('markdown' in metas[0]).toBe(false)
  })

  it('getSnapshotMetas returns empty array for unknown file', () => {
    const instance = new VersionHistoryStore(basePath)
    expect(instance.getSnapshotMetas('/nonexistent.md')).toEqual([])
  })
})
