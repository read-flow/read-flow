<script lang="ts">
	// @feature: reading.multi_reader
	// Renders every open reader (from the reader store) stacked in the same
	// spot. Only the reader matching the current route is visible; the rest
	// stay mounted (and keep their state) but are hidden with `display: none`.
	import { page } from '$app/stores';
	import { openReaders, addReader, sessionFromPath } from '$lib/stores/readers';
	import { allDocuments, findByFingerprint } from '$lib/stores/documents';
	import EpubReader from './EpubReader.svelte';
	import PdfReader from './PdfReader.svelte';

	let { visible }: { visible: boolean } = $props();

	const match = $derived(sessionFromPath($page.url.pathname));

	// Registering a reader happens as a side effect of the URL: navigating
	// to /read/<kind>/<fp> opens (or keeps open) that reader.
	$effect(() => {
		const m = match;
		if (m) addReader(m.fingerprint, m.kind);
	});

	function basename(path: string): string {
		return path.split('/').pop() ?? path;
	}

	const activeDoc = $derived(match ? findByFingerprint($allDocuments, match.fingerprint) : null);
	const title = $derived(activeDoc ? basename(activeDoc.path) : 'Reader');
</script>

<svelte:head>
	<title>{title} — Read Flow</title>
</svelte:head>

<div class="{visible ? 'block' : 'hidden'} h-full w-full" aria-hidden={!visible}>
	{#each $openReaders as session (session.id)}
		<div class="h-full {match?.id === session.id && visible ? 'block' : 'hidden'}">
			{#if session.kind === 'epub'}
				<EpubReader fingerprint={session.fingerprint} active={visible && match?.id === session.id} />
			{:else}
				<PdfReader fingerprint={session.fingerprint} active={visible && match?.id === session.id} />
			{/if}
		</div>
	{/each}
</div>
