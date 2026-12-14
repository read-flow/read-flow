# Markdown Reader for COSMIC Desktop

Open a Markdown file from the command line or use **File → Open** in the reader.
The contents sidebar navigates headings; use the arrows to expand or collapse
sections. Open **View → View settings** or use the header’s view options button
to adjust text size, switch between scrolling and pages, and select single,
dual or automatic page layouts. Local
Markdown links open in the reader; web links open in the system browser.
Local and remote images are displayed in the document.

The interface follows the system language and supports English, French and Dutch.

## Local installation

```sh
cargo build --locked --release -p cosmic-markdown-reader
sh markdown-reader/install-local.sh
```

The installer places the binary in `$XDG_BIN_HOME` or `~/.local/bin`, and the
desktop entry and icon in `$XDG_DATA_HOME` or `~/.local/share`.
