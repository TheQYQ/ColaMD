/**
 * Memoise the "no match" answer of a marked `start()` scan by source length.
 *
 * marked calls every block extension's `start()` once per block with
 * `src.slice(1)` of the remaining source, so a scan that walks the whole source
 * is O(N²) on a long document (the 1MB open profile spent seconds there). Every
 * later call gets a shorter suffix of the same source (or a nested fragment),
 * and a substring of a match-free string can never contain a match, so a miss
 * at length L is also a miss for every source of length <= L.
 */
export function cachedStart<T>(
    scan: (src: string) => T | undefined,
): (src: string) => T | undefined {
    let noMatchBelow = -1;

    return (src: string) => {
        if (src.length <= noMatchBelow)
            return undefined;

        const result = scan(src);
        if (result === undefined)
            noMatchBelow = src.length;

        return result;
    };
}
