# Reading layout

HTML and XHTML parsing into content blocks, and the paginated libcosmic page view
that draws them. The EPUB reader (`cosmic-epub`) and the Markdown reader
(`cosmic-markdown`) build on this crate. It has no EPUB container code and no
dependency on the `epub` crate.

## Scope

A feature is added to this crate only when one of the readers needs it. Parser
features for other purposes belong in a different crate, if they belong anywhere.

## Crate layout

```
cosmic-reader-layout/src/
├── lib.rs              # re-exports the content types; image-handle collection
├── content/
│   ├── block.rs        # ContentBlock, TextSpan, BlockStyle, ListItem, TableCell
│   ├── parser/         # html5ever → Vec<ContentBlock> (classify, start/end tags, state)
│   ├── resolve.rs      # base_dir, resolve_href, guess_media_type
│   └── stylesheet.rs   # StyleSheet, parse_css()
├── inline.rs           # inline paragraph geometry, shared by drawing, hit testing and pagination
├── measure.rs          # block heights, measured by laying out the elements that draw them
├── pagination.rs       # splits a chapter's blocks into pages
├── render.rs           # draws blocks as libcosmic elements
└── page_view.rs        # PageView: single-page and two-page reading surface
```

**Entry points:** `content::parse_xhtml_with_paths` (EPUB chapters),
`content::parse_html_with_image_resolver` and `content::parse_markdown_html_with_origins`
(Markdown), `content::parse_css`, `content::parse_html_fragment` (OPDS entries).

**Key content types** (`src/content/block.rs`):

| Type           | Description                                                                                                                                 |
|----------------|---------------------------------------------------------------------------------------------------------------------------------------------|
| `ContentBlock` | Tagged union: Paragraph, Heading, Preformatted, BlockQuote, UnorderedList, OrderedList, Image, Svg, Table, Figure, HorizontalRule, Footnote, Anchor |
| `TextSpan`     | Rich text run: `text`, `InlineStyle` (bold/italic/underline/strikethrough/monospaced), optional `link`/`color`/`font_size_em`               |
| `BlockStyle`   | Block-level CSS: `text_align`, `font_size_em`, `color`, `margin_top_em`, `margin_bottom_em`                                                 |
| `ListItem`     | `text` + `spans` + `style`                                                                                                                  |
| `TableCell`    | `text` + `spans` + `is_header`                                                                                                              |

## Pagination

Pagination is a view-layer concern. The document model (`ContentBlock`) is
unchanged; the reader splits a chapter into pages at render time, based on the
current viewport.

- `paginate_blocks` walks the blocks, measures each one, and closes a page when the
  next block does not fit. A block taller than the remaining space is split mid-block
  at a character offset.
- Heights come from `measure`, which lays out the same elements the renderer draws,
  so page breaks match what is on screen.
- `PageRange` records where a page starts and ends, as cuts into the first and last
  block. `PaginationLayout` holds the page height and width it was computed for, and
  the resulting pages.
- Images and SVGs use their natural dimensions (decoded at load, or parsed from the
  `viewBox`), scaled to the content width and capped to the page height.

Caching is the host's job. The COSMIC EPUB viewer keeps one `PaginationLayout` per
visited chapter and recomputes it when the viewport changes.

**Rendering:** `page_view::PageView` draws the current page, or two pages in
`DualPageMode::On`, or in `DualPageMode::Auto` when the viewport is wider than 1200 px.
