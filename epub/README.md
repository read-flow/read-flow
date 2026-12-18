# EPUB Subsystem

EPUB3 container, package and navigation parsing for Read Flow — a backend integrated
into the unified reading runtime, not a standalone reader. HTML content parsing and
page layout live in the `cosmic-reader-layout` crate; the EPUB chapter loader and reader
widget live in `cosmic-epub`.

**Design goals:** renderer-independent reading position · deterministic cross-device
sync · format-agnostic document model · stable structural addressing · native COSMIC
integration.

## Crate layout

```
epub/src/
├── lib.rs
├── error.rs
├── paths.rs              # base_dir, resolve_href (zip path helpers)
├── domain/
│   ├── document.rs       # Document trait
│   ├── locator.rs        # Locator with rf:// URI round-trip
│   ├── metadata.rs       # DocumentMetadata
│   ├── nav.rs            # Navigation model
│   └── spine.rs          # SpineItem
└── epub/
    ├── container.rs      # META-INF/container.xml
    ├── nav.rs            # EPUB3 nav.xhtml / EPUB2 NCX
    ├── package.rs        # OPF manifest/spine/metadata
    └── document.rs       # EpubDocument
```

The COSMIC viewer lives in `cosmic/src/page/epub_viewer/`. Chapter content is parsed
and laid out by `cosmic-reader-layout` (see its README).

## Reading position model

**Locator format:** `rf://doc/<content_hash>/spine/<index>/node/<path>/char/<offset>`

**ReadingProgress** (generic opaque JSON stored by the server):

```json
{"chapter": 2, "scroll": 340.5, "block": 15, "mode": "paginated"}
```

| Field     | Type   | Purpose                                       |
|-----------|--------|-----------------------------------------------|
| `chapter` | usize  | Active spine/chapter index                    |
| `scroll`  | f32    | Scroll-mode y-offset                          |
| `block`   | usize  | First visible block index (paginated restore) |
| `mode`    | string | `"scroll"` or `"paginated"`                   |

All fields are optional for backward compatibility. `block` survives re-pagination
across viewport sizes.

## Viewer UX

Context panel controls:

| Control         | Field                  | Range                       | Effect                                     |
|-----------------|------------------------|-----------------------------|--------------------------------------------|
| Paginated view  | `view_mode`            | Scroll / Paginated          | Continuous scroll vs page-flipping         |
| Two-page spread | `dual_page`            | Off / Auto / On             | Side-by-side; Auto at viewport > 1200 px   |
| Page fill       | `page_height_fraction` | 50–100%                     | Fraction of viewport used for page content |
| Navigation pane | `show_sidebar`         | on/off                      | Chapter list sidebar                       |
| Content width   | `content_width_pct`    | 50–150%                     | Max-width of text column (base 800 px)     |
| Font            | `font_family`          | Serif / Sans / Mono / named | Persisted via cosmic-config                |
| Font size       | `base_font_size`       | 12–24 px                    | Scales all text proportionally; persisted  |
| Show raw HTML   | `show_raw_html`        | on/off                      | Debug: renders chapter as monotext         |

**Search:** Ctrl+F toggles a search bar. `block_contains()` does recursive
case-insensitive substring match across all `ContentBlock` variants.
`BlockHighlight::SearchMatch` (20% accent tint) marks all matches;
`BlockHighlight::Current` (full accent) marks the focused one. Prev/next and Enter
cycle; Escape dismisses; cleared on chapter navigation.

**Font persistence:** `load_epub_font_prefs()` / `save_epub_font_prefs()` use
`ConfigGet` / `ConfigSet` with app ID `io.github.read-flow`, version 1.
Keys: `epub_font_family` (String), `epub_base_font_size` (u32 pixels). Named fonts
round-trip via a `fonts()` list lookup.

## Future directions

- Persist additional viewer settings via cosmic-config: `view_mode`,
  `show_sidebar`, `content_width_pct`, `dual_page`, `page_height_fraction`
- Distributed reading runtime — multi-device progress merge using a structural
  distance metric (`spine_delta * LARGE_WEIGHT + node_path_diff + char_offset_delta`)
- Annotation system — highlight ranges, notes, cross-device sync
- Headless structural renderer — background locator resolution and progress
  computation without a display
