<script lang="ts">
	// Reader pages render via <ReaderDock> in the root layout so open documents
	// stay mounted (and keep their reading state) across navigation. This
	// layout intentionally does not wrap or hide anything.
	let { children } = $props();
</script>

{@render children()}
