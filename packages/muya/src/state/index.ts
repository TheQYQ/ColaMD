import type { Doc, JSONOp, JSONOpList, Path } from 'ot-json1';
import type { Muya } from '../muya';
import type { TDiff } from '../utils';
import type { TState } from './types';
import * as json1 from 'ot-json1';
import { deepClone } from '../utils';
import logger from '../utils/logger';
import { getTOC } from './getTOC';

import { MarkdownToState } from './markdownToState';
import StateToMarkdown from './stateToMarkdown';

const debug = logger('jsonState:');

// ot-json1 declares its document type as the opaque `Doc`. Muya treats the
// document as `TState[]`; bridging the two requires `unknown` casts that
// happen at every callsite. Concentrate them here so production code never
// writes `as unknown as Doc` itself.
export function asDoc(state: TState[] | TState): Doc {
    // eslint-disable-next-line no-restricted-syntax
    return state as unknown as Doc;
}

export function asState(doc: unknown): TState[] {
    return doc as TState[];
}

class JSONState {
    private _operationCache: JSONOpList[] = [];

    // PERF-09 (#GUI-B7): bumped on every state mutation. Consumers that derive
    // expensive per-document data (the inline renderer's reference-definition
    // labels) cache against this revision instead of recomputing per patched
    // block. Monotonic, never reset.
    private _revision = 0;

    get revision(): number {
        return this._revision;
    }

    private _bumpRevision(): void {
        this._revision++;
    }

    // Handle of the scheduled deferred-op flush. Doubles as the "a flush is
    // already scheduled" guard (non-null ⇒ batching in progress), and lets
    // `setContent` cancel a pending batch that belongs to the outgoing
    // document (#2938).
    private _rafId: number | null = null;

    private _state: TState[] = [];

    constructor(private _muya: Muya, stateOrMarkdown: TState[] | string) {
        this.setContent(stateOrMarkdown);
    }

    private _apply(op: JSONOp) {
        // ot-json1's noop is the literal `null`. `json1.type.apply` accepts it
        // and returns the doc unchanged — short-circuit instead so the rest of
        // the call site can treat `op` as definitely applied.
        if (op === null)
            return;
        this._state = asState(json1.type.apply(asDoc(this._state), op));
        this._bumpRevision();
    }

    setContent(content: TState[] | string) {
        // A pending deferred-op batch belongs to the OUTGOING document. Applying
        // it to the new content would corrupt it (or throw and leave the flush
        // guard stuck, freezing all future edits). Drop the batch and cancel its
        // scheduled flush before swapping the state (#2938).
        if (this._rafId !== null) {
            cancelAnimationFrame(this._rafId);
            this._rafId = null;
        }
        this._operationCache = [];

        if (typeof content === 'object')
            this._setState(content);
        else
            this._setMarkdown(content);
    }

    private _setState(state: TState[]) {
        this._state = state;
        this._bumpRevision();
    }

    private _setMarkdown(markdown: string) {
        this._state = this.markdownToState(markdown);
        this._bumpRevision();
    }

    // Parse markdown into a block-state array with the editor's current
    // render-affecting options, WITHOUT mutating `this._state`. Used by
    // `buildReplaceOp` to compute the target state for a bulk replacement.
    markdownToState(markdown: string): TState[] {
        const {
            footnote,
            isGitlabCompatibilityEnabled,
            trimUnnecessaryCodeBlockEmptyLines,
            frontMatter,
            math,
            definitionList,
        } = this._muya.options;

        return new MarkdownToState({
            footnote,
            isGitlabCompatibilityEnabled,
            trimUnnecessaryCodeBlockEmptyLines,
            frontMatter,
            math,
            definitionList,
        }).generate(markdown);
    }

    /**
     * Build a single, fully-invertible ot-json1 op that turns the CURRENT
     * document state into `content` (markdown or a state array), and return it
     * together with the before/after states.
     *
     * The op is deliberately MOVE-FREE: it replaces each overlapping top-level
     * block, inserts the tail, and removes the surplus (highest index first).
     * It never emits a pick/drop `move`, so `json1.type.apply` reproduces the
     * target state exactly and `invertWithDoc` yields a lossless inverse. The op
     * is applied to the live tree via `ScrollPage.updateState` (a full rebuild),
     * never the incremental DOM walker, so arbitrary block-type changes are safe.
     */
    buildReplaceOp(content: TState[] | string): {
        op: JSONOpList;
        prevState: TState[];
        nextState: TState[];
    } {
        const prevState = this.getState();
        const nextState
            = typeof content === 'string' ? this.markdownToState(content) : deepClone(content);

        // Serialize each side ONCE, then align on the common prefix/suffix
        // before diffing. An edit shifts every following top-level index, and
        // the plain index-wise compare turns one inserted block into a
        // replacement for the whole shifted tail (1MB source handoff: ~13k
        // components and a 65s DOM rebuild). The trim keeps the op local.
        const prevKeys = prevState.map(block => JSON.stringify(block));
        const nextKeys = nextState.map(block => JSON.stringify(block));

        let start = 0;
        const maxStart = Math.min(prevState.length, nextState.length);
        while (start < maxStart && prevKeys[start] === nextKeys[start]) start++;

        let prevEnd = prevState.length;
        let nextEnd = nextState.length;
        while (
            prevEnd > start
            && nextEnd > start
            && prevKeys[prevEnd - 1] === nextKeys[nextEnd - 1]
        ) {
            prevEnd--;
            nextEnd--;
        }

        const components: JSONOpList[] = [];
        const pairCount = Math.min(prevEnd - start, nextEnd - start);

        // 1) Replace the paired middle blocks that still differ. Replaces do
        //    not shift indices, so the later components see stable paths.
        for (let i = 0; i < pairCount; i++) {
            const index = start + i;
            if (prevKeys[index] === nextKeys[index])
                continue;

            components.push(
                json1.replaceOp(
                    [index],
                    asDoc(prevState[index]),
                    asDoc(nextState[index]),
                )!,
            );
        }

        // 2) Insert the new middle tail (only when the next side is longer;
        //    then there is nothing to remove).
        for (let i = start + pairCount; i < nextEnd; i++)
            components.push(json1.insertOp([i], asDoc(nextState[i]))!);

        // 3) Remove the surplus old middle tail, highest index first
        //    (only when the previous side is longer; there were no inserts).
        for (let i = prevEnd - 1; i >= start + pairCount; i--)
            components.push(json1.removeOp([i])!);

        // Compose the components into one op. `json1.type.compose` returns
        // `JSONOp` (= null | JSONOpList) and its identity element is `null`
        // (composing onto `[]` throws "Empty descent"). Start from `null`, then
        // normalize the final result to the empty op `[]` when nothing changed
        // (the documents were identical) so callers can rely on `op.length`.
        let composed: JSONOp = null;
        for (const component of components)
            composed = json1.type.compose(composed, component);

        const op: JSONOpList = composed ?? [];

        return { op, prevState, nextState };
    }

    insertOperation(path: Path, state: TState) {
        const operation = json1.insertOp(path, asDoc(state))!;

        this._operationCache.push(operation);

        this._emitStateChange();
    }

    removeOperation(path: Path) {
        const operation = json1.removeOp(path)!;

        this._operationCache.push(operation);

        this._emitStateChange();
    }

    editOperation(path: Path, diff: TDiff[]) {
        const operation = json1.editOp(path, 'text-unicode', diff)!;

        this._operationCache.push(operation);

        this._emitStateChange();
    }

    replaceOperation(path: Path, oldValue: Doc, newValue: Doc) {
        const operation = json1.replaceOp(path, oldValue, newValue)!;

        this._operationCache.push(operation);

        this._emitStateChange();
    }

    dispatch(op: JSONOp, source = 'user' /* user, api */) {
        // ot-json1's apply() is copy-on-write — the library documents that
        // "the previous snapshot reference is still valid" after apply — so
        // the pre-apply tree can be handed to json-change listeners without
        // the defensive full-document deep clone. Every prevDoc consumer is
        // read-only and synchronous (History's invertWithDoc; the desktop
        // callback ignores the payload — docs/getState-callers.md §1).
        const prevDoc = this._state;
        this._apply(op);
        if (debug.isEnabled('log'))
            debug.log(JSON.stringify(op));
        this._muya.eventCenter.emit('json-change', {
            op,
            source,
            prevDoc,
        });
    }

    getState(): TState[] {
        return deepClone(this._state);
    }

    // READ-ONLY live-tree accessor for internal hot paths. Ownership rules:
    //  - callers must not mutate the returned array or any nested object
    //  - callers must not retain references past the current synchronous
    //    stack (json1 apply swaps `_state` to a fresh tree per op, so a
    //    retained live reference goes stale and silently diverges)
    // External code must keep using getState() (deep clone).
    getStateLive(): TState[] {
        return this._state;
    }

    getMarkdown() {
        return this.getMarkdownFromState(this.getState());
    }

    // Serialize the LIVE tree without the defensive full-document deep clone.
    // Same output as getMarkdown(); safe whenever the caller only reads the
    // resulting string within the current synchronous stack (the desktop
    // json-change callback). Ownership rules mirror getStateLive().
    getMarkdownLive(): string {
        return this.getMarkdownFromState(this._state);
    }

    getTOC() {
        return getTOC(this._muya);
    }

    // Serialize an ARBITRARY state array to markdown with the same generator
    // `getMarkdown` uses. Used by `Muya.getCursorOffset` to serialize a
    // sentinel-bearing state clone WITHOUT mutating the live `_state`.
    getMarkdownFromState(state: TState[]): string {
        const mdGenerator = new StateToMarkdown({
            listIndentation: this._muya.options.listIndentation,
        });

        return mdGenerator.generate(state);
    }

    private _emitStateChange() {
        if (this._rafId !== null)
            return;

        this._rafId = requestAnimationFrame(() => {
            this._rafId = null;
            this._flushOperationCache();
        });
    }

    // Apply queued edits to the current document now instead of on the next
    // frame. Lets a tab switch persist the outgoing tab's last keystroke before
    // `setContent` replaces the document, otherwise that edit is lost (#2938).
    flush() {
        if (this._rafId === null)
            return;

        cancelAnimationFrame(this._rafId);
        this._rafId = null;
        this._flushOperationCache();
    }

    private _flushOperationCache() {
        if (!this._operationCache.length)
            return;

        // Wrap compose in a lambda — `Array.prototype.reduce` passes
        // (acc, current, index, array) to the callback, but
        // `json1.type.compose` only accepts (op1, op2). Without the
        // wrapper TS rejects the signature mismatch.
        // `compose` returns JSONOp (= null | JSONOpList). Multiple queued
        // operations may cancel each other out (for example during IME
        // composition), producing the identity operation (`null`).
        // One unappliable batch must not wedge every later edit (the cache
        // used to survive the throw and re-poison each flush): drop it and
        // keep the editor alive; a full setContent re-syncs the tree.
        const prevDoc = this._state;
        let op: JSONOp;
        try {
            op = this._operationCache.reduce(
                (acc, curr) => json1.type.compose(acc, curr) as JSONOpList,
            );
            this._apply(op);
        }
        catch (err) {
            this._operationCache = [];
            console.error('[muya] jsonState: dropped unappliable operation batch:', err);
            return;
        }
        // Clear before emitting: a listener that edits synchronously then starts
        // a fresh batch instead of mutating the one being flushed.
        this._operationCache = [];

        if (op === null)
            return;

        this._muya.eventCenter.emit('json-change', {
            op,
            source: 'user',
            prevDoc,
        });
    }
}

export default JSONState;
