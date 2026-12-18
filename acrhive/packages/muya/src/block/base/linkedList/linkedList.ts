import type { Nullable } from '../../../types';
import type { ILinkedNode } from './linkedNode';

/**
 * Every list gets a process-unique id. A node caches its position together
 * with the id of the list it was measured in, so a node that moves to another
 * list can never hit a stale cache entry.
 */
let listIdCounter = 0;

export class LinkedList<T extends ILinkedNode> {
    head: Nullable<T> = null;

    tail: Nullable<T> = null;

    length: number = 0;

    /** Unique id of this list — part of the node index cache key. */
    private readonly _id: number = ++listIdCounter;

    /**
     * Bumped on every structural change. A cached node index is valid exactly
     * while the revision it was measured under still holds, which is what makes
     * `offset` O(1) on the read side without paying for re-indexing on writes.
     */
    private _revision: number = 0;

    * iterator(curNode = this.head, length = this.length) {
        let count = 0;

        while (count < length && curNode) {
            yield curNode;
            count++;
            curNode = curNode.next as T;
        }
    }

    append(...nodes: T[]) {
        for (const node of nodes)
            this.insertBefore(node);
    }

    contains(node: T) {
        const it = this.iterator();
        let data = null;

        // eslint-disable-next-line no-cond-assign
        while ((data = it.next()).done !== true) {
            const { value } = data;
            if (value === node)
                return true;
        }

        return false;
    }

    insertBefore(node: T, refNode: T | null = null) {
        if (!node)
            return;
        node.next = refNode;
        if (refNode !== null) {
            node.prev = refNode.prev;
            if (refNode.prev != null)
                refNode.prev.next = node;

            refNode.prev = node;
            if (this.head === refNode)
                this.head = node;
        }
        else if (this.tail != null) {
            this.tail.next = node;
            node.prev = this.tail;
            this.tail = node;
        }
        else {
            node.prev = null;
            this.head = this.tail = node;
        }
        this.length += 1;
        this._revision += 1;
    }

    /**
     * Position of `node` among its siblings, or -1 when it is not in this list.
     *
     * The position is cached on the node: every keystroke asks for it (the
     * `path` getter of the edited block and of the caret), and the previous
     * implementation materialised the whole sibling list into an array for
     * every one of those calls. The cache is keyed by this list's id and
     * revision, so it survives text edits but never a structural change.
     */
    offset(node: T) {
        if (
            node.linkedIndex >= 0
            && node.linkedListId === this._id
            && node.linkedRevision === this._revision
        ) {
            return node.linkedIndex;
        }

        let index = 0;
        for (const cur of this.iterator()) {
            if (cur === node) {
                node.linkedIndex = index;
                node.linkedListId = this._id;
                node.linkedRevision = this._revision;
                return index;
            }
            index += 1;
        }

        return -1;
    }

    remove(node: T) {
        // If linkedList does not contain this node, just return
        if (!this.contains(node))
            return;
        if (node.prev)
            node.prev.next = node.next;

        if (node.next)
            node.next.prev = node.prev;

        if (this.head === node)
            this.head = node.next as T;

        if (this.tail === node)
            this.tail = node.prev as T;

        this.length -= 1;
        this._revision += 1;
    }

    find(index: number) {
        if (index < 0 || index >= this.length)
            return null;

        let i = 0;
        for (const node of this.iterator()) {
            if (i === index)
                return node;
            i += 1;
        }

        return null;
    }

    forEach(callback: (cur: T, i: number) => void) {
        // Snapshot first: callers may mutate the list while iterating (the
        // `reduce` case below does), and a lazy walk would then follow the
        // mutated pointers.
        return [...this.iterator()].forEach(callback);
    }

    forEachAt(
        index: number,
        length: number = this.length,
        callback: (cur: T, i: number) => void,
    ) {
        const curNode = this.find(index);

        return [...this.iterator(curNode, length)].forEach((node, i) => {
            callback(node, i + index);
        });
    }

    map<M>(callback: (cur: T, i: number) => M): M[] {
        // Snapshot + push: the old `[...acc, ...]` spread was quadratic in the
        // number of children.
        const result: M[] = [];

        for (const node of [...this.iterator()])
            result.push(callback(node, result.length));

        return result;
    }

    reduce<M>(callback: (memo: M, cur: T, i: number) => M, memo: M): M {
        return [...this.iterator()].reduce(callback, memo);
    }
}
