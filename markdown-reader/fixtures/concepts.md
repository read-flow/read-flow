# Markdown concepts

Paragraph with **bold**, *emphasis*, ~~strikethrough~~, `inline code`, and [a link](https://example.com).

## Lists

- First item
- Second item
  - Nested item
- [x] Completed task
- [ ] Open task

1. First
2. Second

> A quotation with **emphasis**.

## Code and tables

```mermaid
flowchart LR
    A[Open Markdown] --> B{Mermaid diagram?}
    B -->|Yes| C[Render SVG]
    B -->|No| D[Show source]
```

```plantuml
Reader -> Renderer: open document
Renderer -> Reader: PlantUML diagram
```

```rust
fn main() { println!("hello"); }
```

| Name | Value |
| :--- | ----: |
| One | 1 |
| Two | 2 |

---

## HTML and images

<p>Some <strong>embedded HTML</strong>.</p>

![Local illustration](../../epub-reader/resources/io.github.read_flow.CosmicEpubReader.svg)

![Remote illustration](https://www.rust-lang.org/static/images/rust-logo-blk.svg)

An inline image ![check mark](inline-image.svg) sits between text and **styled text**.

A linked image [![check mark](inline-image.svg)](https://example.com) follows its link; the text around it should wrap naturally when the window is narrow.

Autolink: https://example.com

Footnote reference.[^note]

[^note]: A footnote.

### Third-level heading

#### Fourth-level heading

##### Fifth-level heading

###### Sixth-level heading

An [indirect reference][example], an escaped \*asterisk\*, and a hard line\
break.

[example]: https://example.com "Example"
