<script lang="ts">
	// @feature: reading.multi_reader
	// Lists the open readers — rendered either as rows in the desktop sidebar
	// or as pill chips above the mobile bottom nav. Clicking a row/chip
	// switches to that reader; the × button closes it.
	import { goto } from '$app/navigation';
	import { page } from '$app/stores';
	import Icon, { type IconName } from '$lib/components/Icon.svelte';
	import {
		openReaders,
		sessionFromPath,
		removeReader,
		readerHref,
		type ReaderSession,
	} from '$lib/stores/readers';
	import { allDocuments, findByFingerprint } from '$lib/stores/documents';

	let { variant, collapsed = false }: { variant: 'sidebar' | 'chips'; collapsed?: boolean } = $props();

	const activeMatch = $derived(sessionFromPath($page.url.pathname));

	function basename(path: string): string {
		return path.split('/').pop() ?? path;
	}

	function titleOf(s: ReaderSession): string {
		const doc = findByFingerprint($allDocuments, s.fingerprint);
		return doc ? basename(doc.path) : s.fingerprint;
	}

	function iconOf(s: ReaderSession): IconName {
		return s.kind === 'pdf' ? 'file-text' : 'library';
	}

	function closeSession(s: ReaderSession): void {
		const remaining = removeReader(s.id);
		if (activeMatch?.id === s.id) {
			const next = remaining[remaining.length - 1];
			void goto(next ? readerHref(next.fingerprint, next.kind) : '/library');
		}
	}
</script>

{#if variant === 'sidebar'}
	<div>
		<div
			class="px-3 pb-1.5 text-[11px] font-semibold uppercase tracking-wider text-slate-400 dark:text-slate-500 {collapsed ? 'hidden' : ''}"
		>
			Open readers
		</div>
		<ul class="space-y-0.5 max-h-60 overflow-y-auto">
			{#each $openReaders as session (session.id)}
				{@const isActive = activeMatch?.id === session.id}
				{@const title = titleOf(session)}
				<li class="flex items-center gap-0.5 group">
					<a
						href={readerHref(session.fingerprint, session.kind)}
						title={title}
						aria-label="Open {title}"
						class="flex items-center flex-1 min-w-0 px-3 py-1.5 rounded-md text-sm transition-colors
							{collapsed ? 'justify-center' : 'gap-3'}
							{isActive
								? 'bg-accent/10 text-accent font-medium'
								: 'text-slate-600 dark:text-slate-400 hover:bg-slate-50 dark:hover:bg-slate-700/50 hover:text-black dark:hover:text-white'}"
					>
						<Icon name={iconOf(session)} class="w-4 h-4 shrink-0" />
						{#if !collapsed}<span class="truncate whitespace-nowrap">{title}</span>{/if}
					</a>
					{#if !collapsed}
						<button
							onclick={() => closeSession(session)}
							aria-label="Close {title}"
							title="Close {title}"
							class="p-1 rounded text-slate-400 hover:text-slate-700 dark:hover:text-slate-200 hover:bg-slate-100 dark:hover:bg-slate-700 opacity-0 group-hover:opacity-100 focus:opacity-100 transition-opacity shrink-0"
						>
							<Icon name="x" class="w-3.5 h-3.5" />
						</button>
					{/if}
				</li>
			{/each}
		</ul>
	</div>
{:else}
	<div class="flex items-center gap-1.5 overflow-x-auto no-scrollbar px-3 py-2">
		{#each $openReaders as session (session.id)}
			{@const isActive = activeMatch?.id === session.id}
			{@const title = titleOf(session)}
			<div
				class="flex items-center gap-1 pl-2 pr-1 py-0.5 rounded-full text-xs font-medium shrink-0 border transition-colors
					{isActive
						? 'border-accent/40 bg-accent/10 text-accent'
						: 'border-slate-200 dark:border-slate-600 bg-slate-50 dark:bg-slate-700/60 text-slate-600 dark:text-slate-300'}"
			>
				<a
					href={readerHref(session.fingerprint, session.kind)}
					title={title}
					class="flex items-center gap-1 min-w-0 max-w-[130px] truncate"
				>
					<Icon name={iconOf(session)} class="w-3 h-3 shrink-0" />
					<span class="truncate">{title}</span>
				</a>
				<button
					onclick={() => closeSession(session)}
					aria-label="Close {title}"
					title="Close {title}"
					class="p-0.5 rounded-full hover:bg-slate-200 dark:hover:bg-slate-600 transition-colors shrink-0"
				>
					<Icon name="x" class="w-3 h-3" />
				</button>
			</div>
		{/each}
	</div>
{/if}
