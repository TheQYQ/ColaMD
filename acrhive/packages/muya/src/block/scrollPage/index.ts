import type { Muya } from '../../muya';
import type { TState } from '../../state/types';
import type { Nullable } from '../../types';
import type Content from '../base/content';
import type TreeNode from '../base/treeNode';
import type { IConstructor, TBlockPath } from '../types';
import { BLOCK_DOM_PROPERTY } from '../../config';
import { isHTMLElement, isMouseEvent } from '../../utils';
import logger from '../../utils/logger';
import Parent from '../base/parent';
import { ScrollPageVirtualizer } from './virtualizer';

const debug = logger('scrollpage:');

interface IBlurFocus {
    blur: Nullable<Content>;
    focus: Nullable<Content>;
}

export class ScrollPage extends Parent {
    private _blurFocus: IBlurFocus = { blur: null, focus: null };

    // Sorted-JSON snapshot of the reference labels the live blocks were last
    // rendered against; updateState's keyed path diffs it to re-inline-render
    // kept paragraphs when a definition changed outside the block tree.
    private _labelsSnapshot = '[]';

    // SB (PERF-04): viewport virtualizer — see virtualizer.ts. Null when the
    // `virtualize` option is disabled.
    private _virtualizer: ScrollPageVirtualizer | null = null;

    // A post-layout sweep is pending (scheduled for the next animation frame).
    private _sweepScheduled: boolean = false;

    static override blockName = 'scrollpage';

    // Registry of block constructors keyed by their static blockName.
    // Stored as Parent constructors — the overwhelming majority of
    // call sites do `loadBlock(...).create(...).append(child)`, which only
    // makes sense for Parent. Content leaves register themselves through
    // their containing Parent's create flow and don't go through
    // `loadBlock(...).create()` externally.
    private static _registeredBlocks = new Map<string, IConstructor<Parent>>();

    static register(Block: IConstructor<TreeNode>) {
        const { blockName } = Block;
        this._registeredBlocks.set(blockName, Block as IConstructor<Parent>);
    }

    // Returns the registered constructor. Asserts non-undefined for
    // callers (the registry is populated by `registerBlocks()` once at
    // `editor.init()` time, and `loadBlock` runs strictly after init.).
    // Mismatched names hit the warn branch and the caller crashes at
    // `.create()` — matches the original loose contract.
    static loadBlock(blockName: string): IConstructor<Parent> {
        const block = this._registeredBlocks.get(blockName);

        if (!block)
            debug.warn(`block:${blockName} is not existed.`);

        return block as IConstructor<Parent>;
    }

    static create(muya: Muya, state: TState[]) {
        const scrollPage = new ScrollPage(muya);

        scrollPage.append(
            ...state.map((block) => {
                return this.loadBlock(block.name).create(muya, block);
            }),
        );

        scrollPage.parent!.domNode!.appendChild(scrollPage.domNode!);
        scrollPage._scheduleSweepAfterLayout();

        return scrollPage;
    }

    override get path() {
        return [];
    }

    constructor(muya: Muya) {
        super(muya);
        // muya is not extends Parent, but it is the parent of scrollPage.
        // ScrollPage is the tree root; widening the base `TreeNode.parent`
        // declaration would ripple to every node, so spell out the boundary.
        // eslint-disable-next-line no-restricted-syntax
        this.parent = muya as unknown as Parent;
        this.tagName = 'div';
        this.classList = ['mu-container'];

        this.createDomNode();
        this._listenDomEvent();

        // SB (PERF-04): window the DOM attachment of top-level blocks. The
        // block tree stays complete; the virtualizer only swaps real DOM
        // against exact-height placeholders outside the visible band.
        // Without a real layout (happy-dom) every measured height is 0 and
        // the sweep is a no-op, so tests and benches keep the full DOM.
        if (muya.options.virtualize !== false) {
            this._virtualizer = new ScrollPageVirtualizer(
                () => this.domNode ?? null,
                () => {
                    const children: Parent[] = [];
                    this.children.forEach(child => children.push(child as Parent));
                    return children;
                },
                block => (block as TreeNode).domNode ?? null,
                block => this._remountSubtree(block as Parent),
            );
            this._virtualizer.attach();
        }
    }

    /**
     * Re-render the inline content of a freshly (re-)mounted block: render
     * inputs that live outside the state JSON (search highlights, reference
     * labels) may have changed while the block was detached.
     */
    private _remountSubtree(block: Parent): void {
        block.breadthFirstTraverse((node) => {
            if (node.isContent())
                node.update();
        });
    }

    /**
     * Ensure the top-level block containing `block` has its DOM attached.
     * Selection restore and caret jumps can target blocks far outside the
     * virtual window; their slots are placeholders until mounted.
     */
    public mountFor(block: TreeNode): void {
        if (!this._virtualizer || block === this)
            return;

        let top: TreeNode = block;
        while (top.parent && top.parent !== this)
            top = top.parent;
        if (top.parent !== this)
            return;

        this._virtualizer.mount(top);
    }

    /** Drop the virtualizer's window-level listeners (muya.destroy). */
    public detachVirtualizer(): void {
        this._virtualizer?.detach();
    }

    /**
     * Skip virtualization sweeps while a programmatic scroll animation owns
     * the scroll position (see virtualizer.suppressSweeps).
     */
    public suppressVirtualizerSweeps(ms: number): void {
        this._virtualizer?.suppressSweeps(ms);
    }

    /**
     * Temporarily mount every virtualized block, for far-target jumps whose
     * element the caller can only resolve against rendered DOM (TOC entries,
     * search highlights, in-document anchors). The next sweep re-detaches
     * everything outside the new window.
     */
    public materializeAll(): void {
        this._virtualizer?.restoreAll();
    }

    /**
     * Sweep once the layout exists.
     *
     * `updateState` already asks for a sweep, but at that moment the container
     * has no layout yet — every measured height is 0 — so the sweep detaches
     * nothing and the whole document stays mounted until the user's first
     * scroll. A document that is typed into without ever being scrolled then
     * keeps every one of its blocks in the DOM, and both the layout and the
     * browser process' Windows IME text diff work on the whole document
     * (measured at 1MB: 51ms per keystroke, 19.5ms of it in the browser
     * process; with the DOM windowed: 8.3ms and 6.3ms — see
     * packages/muya/docs/perf-baseline.md).
     *
     * Re-running the sweep in the next animation frame — before that frame is
     * painted — measures the real heights and windows the DOM to the viewport
     * from the very first paint on.
     */
    private _scheduleSweepAfterLayout(): void {
        if (!this._virtualizer || typeof requestAnimationFrame !== 'function')
            return;
        if (this._sweepScheduled)
            return;
        this._sweepScheduled = true;

        requestAnimationFrame(() => {
            this._sweepScheduled = false;
            const virtualizer = this._virtualizer;
            if (!virtualizer)
                return;
            // The caret's block must survive the sweep — detaching it would
            // take the visible caret with it.
            const active = this.muya.editor.activeContentBlock;
            if (active)
                virtualizer.pin(active);
            virtualizer.requestSweep(true);
        });
    }

    override removeChild(node: TreeNode, source = 'user'): TreeNode {
        // A detached block's real domNode is already out of the container —
        // dropping only the tree entry would orphan its placeholder slot.
        this._virtualizer?.release(node);
        return super.removeChild(node, source);
    }

    override firstContentInDescendant() {
        const content = super.firstContentInDescendant();
        if (content)
            this.mountFor(content);
        return content;
    }

    override lastContentInDescendant() {
        const content = super.lastContentInDescendant();
        if (content)
            this.mountFor(content);
        return content;
    }

    override getState() {
        debug.warn('You can never call `getState` in scrollPage');

        return {} as TState;
    }

    private _listenDomEvent() {
        const { eventCenter } = this.muya;
        const { domNode } = this;

        eventCenter.attachDOMEvent(domNode!, 'click', this._clickHandler.bind(this));
    }

    updateState(state: TState[], options: { force?: boolean } = {}) {
        const { muya } = this;

        if (options.force) {
            // Full teardown + re-create, for callers whose change is NOT
            // reflected in the state JSON: locale refresh re-renders hint
            // attributes, option-driven re-renders (diagram vega theme)
            // re-invoke renderers. The keyed path below would keep every
            // byte-identical block and miss exactly those changes.
            this.empty();
            this.append(
                ...state.map((block) => {
                    return ScrollPage.loadBlock(block.name).create(muya, block);
                }),
            );
            const labels = this.muya.editor.inlineRenderer.refreshReferenceLabels();
            this._labelsSnapshot = JSON.stringify(
                [...labels.entries()].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)),
            );
            this._virtualizer?.requestSweep(true);
            this._scheduleSweepAfterLayout();
            return;
        }

        // SB (PERF-04) keyed reconcile. This method is the full-rebuild base
        // of setContent / _forceRender / undo-redo boundary rebuilds
        // (rebuildContents) / the updateContents error fallback, and used to
        // pay O(document) DOM work on every invocation (14.2s + 129k DOM
        // nodes at a 1MB doc — docs/perf-baseline.md). A live top-level
        // block's own getState() serializes byte-identical to the matching
        // jsonState item while their content is in sync (verified across a
        // 1,470-block doc), so an index-wise compare keeps every untouched
        // block and re-creates only the changed ones. All tree/DOM
        // mutations run with 'api' source — this path must never dispatch
        // history operations.
        this._reconcileBlocks(state);

        this._virtualizer?.requestSweep(true);
        this._scheduleSweepAfterLayout();

        // Reference definitions are render inputs OUTSIDE the block tree: a
        // paragraph's text can be unchanged while its `[label]` anchor stops
        // (or starts) resolving because a definition elsewhere was added,
        // edited or dropped. Re-collect the labels and re-inline-render the
        // kept blocks that mention any affected label — the same mechanism
        // the incremental path uses (updateRefLinkAndImage).
        const labels = this.muya.editor.inlineRenderer.refreshReferenceLabels();
        const labelsSnapshot = JSON.stringify([...labels.entries()].sort(([a], [b]) =>
            a < b ? -1 : a > b ? 1 : 0,
        ));
        if (labelsSnapshot !== this._labelsSnapshot) {
            const previous = new Map(
                JSON.parse(this._labelsSnapshot) as [string, { href: string }][],
            );
            const affected = new Set([...previous.keys(), ...labels.keys()]);
            for (const label of affected) this.updateRefLinkAndImage(label);
            this._labelsSnapshot = labelsSnapshot;
        }
    }

    /**
     * Reconcile the mounted top-level blocks against `state` (keyed path of
     * `updateState`, split out to keep that method's complexity in bounds).
     *
     * The common prefix/suffix is trimmed before comparing: a single edit
     * shifts every following top-level index, and an index-wise compare reads
     * each shifted block as "changed" and re-creates its DOM (a one-paragraph
     * insertion at 10% of a 1MB doc produced ~13k replacements and 65s in the
     * source-handoff bench). Only the differing middle is reconciled.
     */
    private _reconcileBlocks(state: TState[]) {
        const { muya } = this;
        const oldChildren: Parent[] = [];
        this.children.forEach(child => oldChildren.push(child as Parent));

        // Serialize each side ONCE: the compare below is then a plain string
        // compare, and the same keys feed the common-affix trimming.
        const oldKeys = oldChildren.map(child => JSON.stringify(child.getState()));
        const newKeys = state.map(item => JSON.stringify(item));

        let start = 0;
        const maxStart = Math.min(oldChildren.length, state.length);
        while (start < maxStart && oldKeys[start] === newKeys[start]) start++;

        let oldEnd = oldChildren.length;
        let newEnd = state.length;
        while (
            oldEnd > start
            && newEnd > start
            && oldKeys[oldEnd - 1] === newKeys[newEnd - 1]
        ) {
            oldEnd--;
            newEnd--;
        }

        const pairCount = Math.min(oldEnd - start, newEnd - start);
        // First unchanged suffix block, captured before the middle mutates:
        // new middle blocks are inserted in front of it to keep their order.
        const refNode = oldEnd < oldChildren.length ? oldChildren[oldEnd] : null;

        // Remove the surplus old middle tail first: removals from the end
        // keep the linked-list positions of the survivors valid.
        for (let i = oldEnd - 1; i >= start + pairCount; i--)
            this.removeChild(oldChildren[i], 'api');

        for (let i = 0; i < pairCount; i++) {
            const old = oldChildren[start + i];
            const item = state[start + i];
            if (oldKeys[start + i] === newKeys[start + i])
                continue;

            // A detached block's real domNode is out of the container —
            // replaceWith anchors on it and would throw. Re-attach first; the
            // sweep re-detaches it if it stays outside the window.
            this._virtualizer?.mount(old);
            old.replaceWith(ScrollPage.loadBlock(item.name).create(muya, item), 'api');
        }

        // The insertion anchor must be mounted: `insertBefore` anchors on its
        // domNode, and a virtualized-away suffix block has no DOM in the
        // container. Repeated insertions in front of the same anchor keep
        // their order (A, then B → A B anchor).
        if (refNode && this._virtualizer?.isDetached(refNode))
            this._virtualizer.mount(refNode);
        for (let i = start + pairCount; i < newEnd; i++) {
            this.insertBefore(ScrollPage.loadBlock(state[i].name).create(muya, state[i]), refNode, 'api');
        }
    }

    /**
     * Find the content block by the path
     * @param {Array} path
     */
    queryBlock(path: TBlockPath) {
        const block = this._queryBlockImpl(path);
        if (block)
            this.mountFor(block as TreeNode);
        return block;
    }

    private _queryBlockImpl(path: TBlockPath) {
        if (path.length === 0)
            return this;

        const p = path.shift() as number;
        const block = this.find(p) as Parent & { queryBlock: (p: TBlockPath) => Parent | Content | undefined };
        return block && path.length ? block.queryBlock(path) : block;
    }

    updateRefLinkAndImage(label: string) {
        // The label is document content, so it must never reach the pattern as
        // syntax: `[a(b]: /u` throws during render (unterminated group), and a
        // label with nested quantifiers backtracks against every content block
        // on the main thread. Match the label literally.
        const escaped = label.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
        const REG = new RegExp(`\\[${escaped}\\](?!:)`);

        this.breadthFirstTraverse((node) => {
            if (node.isContent() && REG.test(node.text))
                node.update();
        });
    }

    handleBlurFromContent(block: Content) {
        this._blurFocus.blur = block;
        requestAnimationFrame(this._updateActiveStatus);
    }

    handleFocusFromContent(block: Content) {
        this._blurFocus.focus = block;
        requestAnimationFrame(this._updateActiveStatus);
    }

    private _updateActiveStatus = () => {
        const { blur, focus } = this._blurFocus;

        if (blur == null && focus == null)
            return;

        let needBlurBlocks: Parent[] = [];
        let needFocusBlocks: Parent[] = [];
        let block;

        if (blur && focus) {
            needFocusBlocks = focus.getAncestors();
            block = blur.parent;
            while (block && block.isParent && block.isParent() && !needFocusBlocks.includes(block)) {
                needBlurBlocks.push(block);
                block = block.parent;
            }
        }
        else if (blur) {
            needBlurBlocks = blur.getAncestors();
        }
        else if (focus) {
            needFocusBlocks = focus.getAncestors();
        }

        if (needBlurBlocks.length) {
            needBlurBlocks.forEach((b) => {
                b.active = false;
            });
        }

        if (needFocusBlocks.length) {
            needFocusBlocks.forEach((b) => {
                b.active = true;
            });
        }

        this._blurFocus = {
            blur: null,
            focus: null,
        };
    };

    // Create a new paragraph if click the blank area in editor.
    private _clickHandler(event: Event) {
        if (!isMouseEvent(event) || !isHTMLElement(event.target))
            return;

        const target = event.target;

        if (target[BLOCK_DOM_PROPERTY] === this) {
            const lastChild = this.lastChild as Parent;
            const lastContentBlock = lastChild.lastContentInDescendant()!;
            const { clientY } = event;
            const lastChildDom = lastChild.domNode;
            const { bottom } = lastChildDom!.getBoundingClientRect();

            if (clientY > bottom) {
                if (
                    lastChild.blockName === 'paragraph'
                    && lastContentBlock.text === ''
                ) {
                    lastContentBlock.setCursor(0, 0);
                }
                else {
                    const state = {
                        name: 'paragraph',
                        text: '',
                    };
                    const newNode = ScrollPage.loadBlock(state.name).create(
                        this.muya,
                        state,
                    );
                    this.append(newNode, 'user');
                    const cursorBlock = newNode.lastContentInDescendant();
                    cursorBlock.setCursor(0, 0, true);
                }
            }
        }
    }
}
