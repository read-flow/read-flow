import { describe, it, expect, beforeEach } from 'vitest';
import { get } from 'svelte/store';

// Minimal in-memory localStorage shim (vitest runs in a node environment).
function createLocalStorage(): Storage {
	const data = new Map<string, string>();
	return {
		get length() { return data.size; },
		clear: () => data.clear(),
		getItem: (k: string) => (data.has(k) ? data.get(k)! : null),
		setItem: (k: string, v: string) => { data.set(k, String(v)); },
		removeItem: (k: string) => { data.delete(k); },
		key: (i: number) => Array.from(data.keys())[i] ?? null,
	} as Storage;
}
import {
	openReaders,
	addReader,
	removeReader,
	readerHref,
	sessionFromPath,
} from './readers';

describe('readers store', () => {
	beforeEach(() => {
		(globalThis as Record<string, unknown>).localStorage = createLocalStorage();
		openReaders.set([]);
	});

	it('builds a reader href', () => {
		expect(readerHref('abc123', 'epub')).toBe('/read/epub/abc123');
		expect(readerHref('a/b', 'pdf')).toBe('/read/pdf/a%2Fb');
	});

	it('parses read routes into session descriptors', () => {
		expect(sessionFromPath('/read/epub/fp123')).toEqual({
			id: 'epub:fp123',
			kind: 'epub',
			fingerprint: 'fp123',
		});
		expect(sessionFromPath('/read/pdf/fp123/')).toEqual({
			id: 'pdf:fp123',
			kind: 'pdf',
			fingerprint: 'fp123',
		});
		expect(sessionFromPath('/read/epub/a%2Fb')).toEqual({
			id: 'epub:a/b',
			kind: 'epub',
			fingerprint: 'a/b',
		});
	});

	it('returns null for non-reader paths', () => {
		expect(sessionFromPath('/library')).toBeNull();
		expect(sessionFromPath('/')).toBeNull();
		expect(sessionFromPath('/read/')).toBeNull();
		expect(sessionFromPath('/read/unknown/fp')).toBeNull();
	});

	it('adds a reader idempotently and persists it', () => {
		const a = addReader('fp1', 'epub');
		const b = addReader('fp1', 'epub');
		const c = addReader('fp2', 'pdf');

		expect(a.id).toBe('epub:fp1');
		expect(b.id).toBe(a.id);
		expect(c.id).toBe('pdf:fp2');

		const list = get(openReaders);
		expect(list).toHaveLength(2);
		expect(list.map((s) => s.id)).toEqual(['epub:fp1', 'pdf:fp2']);

		const persisted = JSON.parse(localStorage.getItem('read-flow-reader-sessions') ?? '[]');
		expect(persisted).toHaveLength(2);
	});

	it('removes a reader and returns the remaining sessions', () => {
		addReader('fp1', 'epub');
		addReader('fp2', 'pdf');

		const remaining = removeReader('epub:fp1');

		expect(remaining.map((s) => s.id)).toEqual(['pdf:fp2']);
		expect(get(openReaders).map((s) => s.id)).toEqual(['pdf:fp2']);

		const persisted = JSON.parse(localStorage.getItem('read-flow-reader-sessions') ?? '[]');
		expect(persisted).toHaveLength(1);
	});
});
