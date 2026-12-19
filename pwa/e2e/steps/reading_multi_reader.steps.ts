import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { Given, Then, When } from '@cucumber/cucumber';
import { expect } from '@playwright/test';
import type { BddWorld } from '../support/world';

const SLOW_AUTH_TIMEOUT = 15_000;
const LOAD_TIMEOUT = 30_000;
const SOURCE_NAME = 'Home Server';

const PDF_FIXTURE_PATH = path.join(
	path.dirname(fileURLToPath(import.meta.url)),
	'..',
	'..',
	'..',
	'features',
	'fixtures',
	'sample.pdf',
);

function basicAuthHeader(user: string, password: string): string {
	return `Basic ${Buffer.from(`${user}:${password}`).toString('base64')}`;
}

// Register the backend as a PWA source if it isn't one yet — same form the
// other seeding steps drive (`/settings/sources` "Add source"). Mirrors the
// duplicate-seed pattern in `reading_pdf_viewer.steps.ts`.
async function ensureSourceRegistered(world: BddWorld): Promise<void> {
	await world.page.goto(`${world.baseUrl}/settings/sources`);
	await world.page.waitForLoadState('networkidle').catch(() => {});
	if ((await world.page.getByText(SOURCE_NAME, { exact: true }).count()) > 0) return;
	await world.page.getByRole('button', { name: 'Add source' }).click();
	await world.page.getByLabel('Name').fill(SOURCE_NAME);
	await world.page.getByLabel('Base URL').fill(world.fixtures.backend.baseUrl);
	await world.page.getByLabel('User ID').fill(world.fixtures.backend.user);
	await world.page.getByLabel('Passphrase').fill(world.fixtures.backend.password);
	await world.page.getByRole('button', { name: 'Add', exact: true }).click();
	await expect(world.page.getByText(SOURCE_NAME, { exact: true })).toBeVisible({
		timeout: SLOW_AUTH_TIMEOUT,
	});
}

Given('another PDF document has been added to the library', async function (this: BddWorld) {
	await ensureSourceRegistered(this);

	const { baseUrl, user, password } = this.fixtures.backend;
	const auth = basicAuthHeader(user, password);
	const bytes = readFileSync(PDF_FIXTURE_PATH);
	const form = new FormData();
	form.append('file', new Blob([bytes], { type: 'application/pdf' }), 'sample.pdf');

	const res = await fetch(`${baseUrl}/files`, {
		method: 'POST',
		headers: { Authorization: auth },
		body: form,
	});
	expect(res.ok, `POST /files (sample.pdf) failed: ${res.status}`).toBe(true);
	const json = (await res.json()) as { guid: string; document_guid: string; fingerprint: string };
	this.secondaryGuid = json.guid;
	this.secondaryFingerprint = json.fingerprint;
});

When('I open the second document for reading', async function (this: BddWorld) {
	const fp = this.secondaryFingerprint ?? '';
	await this.page.goto(`${this.baseUrl}/read/pdf/${fp}`);
});

Then('the PDF pages are displayed again', async function (this: BddWorld) {
	await expect(this.page.locator('canvas').first()).toBeVisible({ timeout: LOAD_TIMEOUT });
});

Then('both readers are listed in the switcher', async function (this: BddWorld) {
	await expect(this.page.locator('aside a[href^="/read/"]')).toHaveCount(2);
});

When('I switch to the first reader', async function (this: BddWorld) {
	const fp = this.currentDocumentFingerprint ?? '';
	await this.page
		.locator(`aside a[href="/read/epub/${encodeURIComponent(fp)}"]`)
		.click();
});

Then('the EPUB content is displayed again', async function (this: BddWorld) {
	// The EPUB reader is re-activated — it was already mounted, just hidden.
	await expect(this.page.getByRole('application', { name: 'EPUB reader' })).toBeVisible({
		timeout: LOAD_TIMEOUT,
	});
});

Then('the PDF reader is kept mounted but hidden', async function (this: BddWorld) {
	await expect(
		this.page.getByRole('application', { name: 'PDF reader', includeHidden: true }),
	).toBeHidden();
});

When('I close the second reader', async function (this: BddWorld) {
	const fp = this.secondaryFingerprint ?? '';
	const row = this.page
		.locator('aside ul li')
		.filter({ has: this.page.locator(`a[href="/read/pdf/${encodeURIComponent(fp)}"]`) });
	await row.getByRole('button').click();
});

Then('only the first reader remains open', async function (this: BddWorld) {
	await expect(this.page.locator('aside a[href^="/read/"]')).toHaveCount(1);
});

When('I reload the page', async function (this: BddWorld) {
	await this.page.reload();
});

Then('the open readers are still listed after reload', async function (this: BddWorld) {
	await expect(this.page.locator('aside a[href^="/read/"]').first()).toBeVisible({
		timeout: 10_000,
	});
});
