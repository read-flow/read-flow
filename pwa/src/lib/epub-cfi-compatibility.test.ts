import { DOMParser } from '@xmldom/xmldom';
import { EpubCFI } from 'epubjs';
import { describe, expect, it } from 'vitest';

describe('EPUB CFIs generated for split lists', () => {
	it('resolve to the corresponding XHTML elements in epub.js', () => {
		// These paths are also checked in epub's split_nested_lists_keep_distinct_paths test.
		const document = new DOMParser().parseFromString(
			'<html><body><ol><li>one<ul><li>nested</li></ul></li><li>two</li></ol></body></html>',
			'application/xhtml+xml'
		);
		for (const [cfi, name, text] of [
			['epubcfi(/6/2!/2/2:0)', 'ol', 'onenestedtwo'],
			['epubcfi(/6/2!/2/2/2/2:0)', 'ul', 'nested'],
			['epubcfi(/6/2!/2/2/4:0)', 'li', 'two']
		]) {
			const range = new EpubCFI(cfi).toRange(document as unknown as Document);
			expect(range?.startContainer.nodeName).toBe(name);
			expect(range?.startContainer.textContent).toBe(text);
		}
	});
});
