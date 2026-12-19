// @feature: reading.multi_reader
import { get, writable } from 'svelte/store';

export type ReaderKind = 'epub' | 'pdf';

export interface ReaderSession {
	id: string;
	fingerprint: string;
	kind: ReaderKind;
}

const STORAGE_KEY = 'read-flow-reader-sessions';

function makeId(kind: ReaderKind, fingerprint: string): string {
	return `${kind}:${fingerprint}`;
}

export function readerHref(fingerprint: string, kind: ReaderKind): string {
	return `/read/${kind}/${encodeURIComponent(fingerprint)}`;
}

/** Parse a `/read/<kind>/<fingerprint>` path into a session descriptor. */
export function sessionFromPath(pathname: string): Omit<ReaderSession, 'id'> & { id: string } | null {
	const match = pathname.match(/^\/read\/(epub|pdf)\/([^/]+)\/?$/);
	if (!match) return null;
	const kind = match[1] as ReaderKind;
	const fingerprint = decodeURIComponent(match[2]);
	return { id: makeId(kind, fingerprint), kind, fingerprint };
}

function isValid(entry: unknown): entry is ReaderSession {
	if (!entry || typeof entry !== 'object') return false;
	const e = entry as Record<string, unknown>;
	return (
		(e.kind === 'epub' || e.kind === 'pdf') &&
		typeof e.fingerprint === 'string' &&
		e.fingerprint.length > 0 &&
		typeof e.id === 'string'
	);
}

function load(): ReaderSession[] {
	if (typeof localStorage === 'undefined') return [];
	try {
		const raw = localStorage.getItem(STORAGE_KEY);
		if (!raw) return [];
		const parsed: unknown = JSON.parse(raw);
		if (!Array.isArray(parsed)) return [];
		return parsed.filter(isValid);
	} catch {
		return [];
	}
}

function persist(list: ReaderSession[]): void {
	if (typeof localStorage === 'undefined') return;
	try {
		localStorage.setItem(STORAGE_KEY, JSON.stringify(list));
	} catch {
		// Storage unavailable or full — sessions simply won't persist.
	}
}

export const openReaders = writable<ReaderSession[]>(load());

/** Add a session (idempotent) and return it. */
export function addReader(fingerprint: string, kind: ReaderKind): ReaderSession {
	const id = makeId(kind, fingerprint);
	let result: ReaderSession | undefined;
	openReaders.update((list) => {
		const existing = list.find((s) => s.id === id);
		if (existing) {
			result = existing;
			return list;
		}
		result = { id, fingerprint, kind };
		const next = [...list, result];
		persist(next);
		return next;
	});
	return result as ReaderSession;
}

/** Remove a session and return the remaining sessions. */
export function removeReader(id: string): ReaderSession[] {
	let next: ReaderSession[] = [];
	openReaders.update((list) => {
		next = list.filter((s) => s.id !== id);
		persist(next);
		return next;
	});
	return next;
}

export function getOpenReaders(): ReaderSession[] {
	return get(openReaders);
}
