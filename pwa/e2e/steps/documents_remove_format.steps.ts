import { Then, When } from '@cucumber/cucumber';
import { expect } from '@playwright/test';
import type { BddWorld } from '../support/world';

// `Given a document has been added…` is in documents_list.steps.ts.
// `Given two documents have been added…` and `When I merge the two documents`
// are in documents_sort.steps.ts and documents_merge.steps.ts.

const SLOW_TIMEOUT = 15_000;
const PRIMARY_FILE_NAME = 'sample.epub';
const SECONDARY_FILE_NAME = 'sample2.epub';
const CONFIRM_REMOVE_BUTTON = /^Remove \d+ files?$/;

function basicAuthHeader(user: string, password: string): string {
	return `Basic ${Buffer.from(`${user}:${password}`).toString('base64')}`;
}

async function openDetailPage(world: BddWorld, fingerprint: string): Promise<void> {
	await world.page.goto(`${world.baseUrl}/documents/${fingerprint}`);
	await expect(world.page.getByPlaceholder('Add a tag…')).toBeVisible({ timeout: SLOW_TIMEOUT });
}

// Fingerprint of the single document left in the library after a merge.
async function libraryDocumentFingerprint(world: BddWorld): Promise<string> {
	await world.page.goto(`${world.baseUrl}/library`);
	const links = world.page.locator('a[aria-label="View details"][href^="/documents/"]');
	await expect(links).toHaveCount(1, { timeout: SLOW_TIMEOUT });
	const href = await links.first().getAttribute('href');
	if (!href) throw new Error('library document link has no href');
	return href.slice('/documents/'.length);
}

// Confirm the open remove-format dialog and wait for DELETE /documents/{guid}/contents/{fp}
// to finish, so the next step does not reload while the request is in flight.
async function confirmRemoveFormat(world: BddWorld): Promise<void> {
	const response = world.page.waitForResponse(
		(r) => r.request().method() === 'DELETE' && /\/documents\/[^/]+\/contents\//.test(r.url()),
		{ timeout: SLOW_TIMEOUT },
	);
	await world.page.getByRole('button', { name: CONFIRM_REMOVE_BUTTON }).click();
	const res = await response;
	expect(res.ok(), `DELETE contents failed: ${res.status()}`).toBe(true);
}

When("I remove the second document's format", async function (this: BddWorld) {
	const fingerprint = await libraryDocumentFingerprint(this);
	await openDetailPage(this, fingerprint);
	await this.page.getByRole('button', { name: 'Manage', exact: true }).click();
	const row = this.page
		.getByRole('listitem')
		.filter({ hasText: SECONDARY_FILE_NAME });
	await row.getByRole('button', { name: 'Remove format', exact: true }).click();
	await confirmRemoveFormat(this);
});

Then('the merged document has only its original format', async function (this: BddWorld) {
	const fingerprint = await libraryDocumentFingerprint(this);
	await openDetailPage(this, fingerprint);
	await expect(
		this.page.getByRole('listitem').filter({ hasText: PRIMARY_FILE_NAME }),
	).toHaveCount(1);
	await expect(
		this.page.getByRole('listitem').filter({ hasText: SECONDARY_FILE_NAME }),
	).toHaveCount(0);
});

Then("the removed format's files are gone from the file index", async function (this: BddWorld) {
	const { baseUrl, user, password } = this.fixtures.backend;
	const res = await fetch(`${baseUrl}/files`, {
		headers: { Authorization: basicAuthHeader(user, password) },
	});
	expect(res.ok, `GET /files failed: ${res.status}`).toBe(true);
	expect(await res.text()).not.toContain(SECONDARY_FILE_NAME);
});

When("I remove the current document's format", async function (this: BddWorld) {
	const fingerprint = this.currentDocumentFingerprint;
	if (!fingerprint) throw new Error('no current document fingerprint — seed step must run first');
	await openDetailPage(this, fingerprint);
	await this.page.getByRole('button', { name: 'Manage', exact: true }).click();
	await this.page.getByRole('button', { name: 'Remove format', exact: true }).click();
	await confirmRemoveFormat(this);
});

Then('the document no longer exists in the library', async function (this: BddWorld) {
	const fingerprint = this.currentDocumentFingerprint;
	if (!fingerprint) throw new Error('no current document fingerprint — seed step must run first');
	await this.page.goto(`${this.baseUrl}/library`);
	await this.page.waitForLoadState('networkidle').catch(() => {});
	await expect(this.page.locator(`a[href="/documents/${fingerprint}"]`)).toHaveCount(0);
});
