import type { Nullable } from '../../../types';

export interface ILinkedNode {
    prev: Nullable<ILinkedNode>;

    next: Nullable<ILinkedNode>;

    /**
     * Cached position of this node in the list that owns it (-1 = not measured
     * yet). The list keeps it up to date; see `LinkedList.offset`.
     */
    linkedIndex: number;

    /** Id of the list the cached index was measured in. */
    linkedListId: number;

    /** Revision of that list when the index was measured. */
    linkedRevision: number;
}
