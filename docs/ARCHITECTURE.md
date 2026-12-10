# Architecture

`mdr` turns Markdown into a terminal document without a browser. It has one
intermediate representation and two painters: one for a scrollable TUI and one for
stdout.

```
cli → source → comrak → Document IR → layout → RenderDoc { lines, graphics }
                                                   ├─ ScreenPainter (alt screen)
                                                   └─ StreamPainter (stdout)
                                                            └─ kitty transport
```

## Rendering pipeline

The renderer is split into three stages:

1. **`doc`** parses Markdown with comrak (tables, strikethrough, autolinks, task
   lists, footnotes, description lists, alerts, front matter) and normalizes the
   AST into `Document` / `Block` / `Inline`. The IR is independent of terminal
   state.
2. **`layout`** turns the IR into `RenderDoc { lines }`. Each `Line` owns styled
   `Span`s, a `LineKind`, and a text-size `scale`. The layout engine handles
   grapheme-aware wrapping, 100-column capping, lists, quotes, callouts, boxed
   tables with per-column alignment, and code boxes highlighted by syntect. H1
   uses scale 3; H2 and H3 use scale 2; H4–H6 stay at scale 1 with underline,
   dim, or both.
3. **`render`** paints lines. Plain mode emits text with no escapes. Styled mode
   emits 24-bit SGR, OSC 8 links, and OSC 66 blocks for scaled headings. The TUI
   and stream painter share `paint_line`; only the surrounding row placement
   differs.

`theme` supplies semantic palettes for both dark and light backgrounds. Theme
selection is explicit or automatic (`COLORFGBG`), and syntect picks a matching
syntax theme.

## Graphics pipeline

Images are prepared before layout:

1. `doc` keeps block-level `Image` nodes with alt text and source paths. Standalone
   image paragraphs, including links wrapping badges, are lifted to block images.
2. `image::prepare` resolves local paths relative to the document, decodes PNG,
   JPEG, WebP, and GIF (first frame), rasterizes SVG with `resvg`, prescales large
   images, and re-encodes them as PNG. Unreadable images fall back to captions.
3. Remote `https://` images are checked against the disk cache first. Cache misses
   are queued for a three-worker background fetch; the layout reserves a
   compact provisional image box until the result arrives, then reflows.
4. Remote fetches are HTTPS-only by default, reject loopback/private/link-local
   addresses, enforce a timeout, a 3-redirect limit, a response-size cap, an image
   content-type allowlist (including SVG), and a pixel-count cap. Bytes are sniffed
   against the actual image magic, so mislabeled URLs still work. SVG rendering
   disables external resources and performs no network I/O.
5. `layout` turns an image into `LineKind::Graphic` rows. Each row carries the
   image ID, placement ID, cell box, and row offset. The box preserves aspect
   ratio using terminal cell metrics when available (fallback 8×17 px), keeps
   small images at natural size, is centered in the article, and scales large
   images to fit both the article width and a viewport-relative height cap.
6. The TUI transmits each image once, places only visible rows, crops the source
   rectangle when the user scrolls into the middle of an image, and deletes
   offscreen placements. Exit and panic paths emit a delete-all command. Redraws
   clear text with per-line erase sequences rather than `ESC[2J`, because the full
   clear also clears Kitty images.

Successful remote images are cached as PNG under
`$XDG_CACHE_HOME/mdr/remote` (or `~/.cache/mdr/remote`), keyed by a SHA-256 of the
URL. The cache is pruned by modification time to the configured size limit.

Kitty and Ghostty are detected from the environment (`KITTY_WINDOW_ID`, `TERM`,
`TERM_PROGRAM`). `MDR_GRAPHICS=1` forces graphics for tests; tmux disables them by
default. Stream mode never emits graphics: it prints captions.

## Why native text

A browser snapshot rendered to pixels gives perfect CSS fidelity but loses text
selection, in-page links, cheap reflow, and fast startup. `mdr` renders real text
and uses the Kitty graphics protocol only for images. That keeps the reader fast and
the prose selectable.

## Modes

| Condition | Mode |
| --- | --- |
| stdout is not a TTY | plain text |
| `--print` | styled stream (plain when piped) |
| stdout is a TTY | TUI |
| stdin is piped + TUI | read stdin, then take keys from `/dev/tty` |

If stdin is the document, `mdr` reads it to EOF, opens `/dev/tty`, and duplicates it
onto stdin so crossterm reads keys from the terminal. If `/dev/tty` is unavailable,
it falls back to stream mode.

## Reader UX

Read mode is scroll-only. `scroll` is the top visible line; there is no cursor or
focus-line highlight. `j`/`k` and `Ctrl-e`/`Ctrl-y` scroll one line,
`Ctrl-d`/`Ctrl-u` scroll half a page, `Ctrl-f`/`Ctrl-b` and the page keys scroll a
page, `gg`/`G` jump to the document top/bottom, and `H`/`M`/`L` jump to the
document top/middle/bottom. `{`/`}` scroll by paragraph and `]h`/`[h` by heading.
Multi-key commands (`gg`, `g?`, `gx`, `]h`, `[h`) use a short pending-key timeout
with a status hint.

`/` and `?` open an incremental search prompt. Matching is smartcase, matches are
highlighted at character boundaries, and `n`/`N` follow the original direction with
wrap-around, scrolling to each match. `Esc` cancels a prompt and restores the prior
scroll position; `Esc` in normal mode clears highlights.

`t` opens a TOC built from rendered headings. `Tab`/`Shift-Tab` cycle link spans and
scroll to them, `Enter`/`o`/`gx` open the selected link or the first link on the top
visible line, and `Ctrl-o`/`Ctrl-i` traverse a jump list populated by search, TOC,
heading, and mouse jumps. `F1` or `g?` opens help; the full-screen clear is avoided
so graphics survive redraws. A future View/Select mode can add a column cursor and
restore cursor-relative motions.

## Layout

The layout pass turns the document IR into styled `Line`s. Tables compute natural
column widths, shrink proportionally to the article, and wrap each cell with its
inline styles and links intact; alignment is applied per wrapped line. Quotes and
callouts reduce the content width by their prefix and re-apply that prefix to every
body line, including interior blanks, so nested borders stay continuous.

## Configuration

Configuration is layered: built-in defaults, user TOML, project `.mdr.toml`,
environment, then CLI. Files are parsed into `toml::Value`, deep-merged, and then
deserialized, so a project file only overrides the keys it sets. Validation clamps
numeric ranges and reports unknown keys without preventing the document from
opening. `mdr config path/show/validate/init` handles settings without reading a
document.

## Modules

| Module | Responsibility |
| --- | --- |
| `cli` | argument parsing and mode selection |
| `config` | layered TOML config, project discovery, validation, `mdr config` commands |
| `source` | file, stdin, `/dev/tty` setup |
| `doc` | document IR, comrak parsing, normalization |
| `layout` | display width, wrapping, tables, graphic boxes, anchors |
| `render` | lines, SGR, OSC 8, OSC 66, stream/screen painters |
| `theme` | dark/light palettes and automatic detection |
| `kitty` | pure protocol encoder, environment probing, image registry |
| `image` | local/remote resolution, decode, SVG, Mermaid, cache, PNG encoding |
| `ui` | event loop, focus, Nvim keymap, search, TOC, sidebar, source/select modes, links, reload, graphics placement, cleanup |
| `watch` | poll-based file fingerprints and reload debounce |
| `headless` (planned) | plain text and captions |

## Invariants

### 1. No cell-buffer renderer in the document pane

OSC 66 (text sizing), OSC 8 (links), and Kitty APC sequences are not cell content.
A TUI framework that parses frames into a cell grid can drop them. Paint the document
pane directly with crossterm.

### 2. Pure transport, separate policy

`kitty::encode` returns strings and is golden-tested. It knows how to chunk a PNG,
place an image, delete a placement, and build a support query. It does not decide
when to do those things. `kitty::registry` owns image IDs, caches, and visible
placements.

### 3. One IR, two painters

The TUI reserves graphic boxes and places images. Stream mode prints captions only.
Neither painter owns parsing or layout.

### 4. Anchored reflow

Resizing, remote images arriving, and Mermaid completion all change layout. Preserve
the top visible block, not the raw line number.

### 5. Cleanup is correctness

A terminal guard restores raw mode, alt screen, mouse capture, cursor visibility, and
deletes placements on normal exit, error, signal, and panic. Do not use
`panic = "abort"`.

### 6. No network in the layout critical path

Remote images get a provisional box. Fetch them visible-first in the background and
reflow when dimensions are known. Mermaid behaves the same way.

## Kitty transport

`kitty::encode` is pure and unit-tested. `kitty::registry` owns transmitted images
and visible placements. Active terminal probing is not wired yet; Kitty and
Ghostty are detected from the environment.

- Commands are APCs: `ESC _ G <control> ; <base64> ESC \`.
- PNG payloads are chunked at 4096 bytes; `m=1` until the last chunk.
- Placement keys: `a=p,i=,p=,c=,r=,x=,y=,w=,h=,X=,Y=,z=,C=1,q=2`.
- Re-send the same `(image_id, placement_id)` to move a placement without flicker.
- Crop the source rectangle (`x/y/w/h`) for partial scroll instead of placing at
  negative coordinates.
- `z=-1` draws under text; `C=1` stops the cursor from moving.
- Delete offscreen placements; delete owned image data on exit.
- Probe KGP with a query plus DA1. Probe OSC 66 separately with CPR.

## Images

- Local images resolve relative to the Markdown file.
- Remote images are HTTPS-only by default, fetched in the background, size/timeout
  limited, content-type filtered, and cached on disk.
- Raster formats use `image`; SVG is rasterized with `resvg` with external
  resources disabled. Mermaid is a later milestone. GIFs use the first frame in v1.
- Prescale to a bounded pixel size, then let Kitty scale to the cell box.
- Bounded disk cache under the user cache directory.
- Every image has an alt-text/caption fallback, and pending remote images reserve a
  compact provisional box.
- `--offline` disables new network requests but still uses the disk cache.
- `MDR_ALLOW_PRIVATE_NETWORK=1` opts into loopback/private-network fetches for
  intranet documents.

## Mermaid

Fenced blocks with the `mermaid` language are parsed as `Block::Mermaid` instead of
code. `image::mermaid` resolves a renderer and schedules background work:

- `mmdc` is used automatically when installed.
- `--mermaid=on` permits `npx -y @mermaid-js/mermaid-cli` as a fallback.
- `--mermaid=off` leaves the block as source code.
- `MDR_MERMAID_CMD` overrides the renderer command.

Rendering runs in one worker so multiple diagrams do not launch competing browser
processes. The layout shows a compact “rendering mermaid diagram…” placeholder
until the result arrives, then reflows. Rendered PNGs are cached under
`$XDG_CACHE_HOME/mdr/mermaid` (or `~/.cache/mdr/mermaid`), keyed by source and
theme, and pruned by the configured cache size. Failures restore the source code
block and add a muted error note. The same pixel limits and prescaling rules apply
as other images.

## Sidebar

On terminals at least 100 columns wide, the reader reserves a 28-column contents
pane on the right. It lists headings with indentation and marks the heading at the
current scroll position. `Ctrl-l` focuses it and `Ctrl-h` returns to the document;
while focused, `j`/`k`, paging, `gg`/`G`, and `Enter` navigate, with `Enter`
jumping and returning focus. `t` toggles the pane on wide terminals; narrow
terminals keep the modal TOC.

The article width and left offset come from the remaining area, so images and
OSC 66 headings stay left of the separator. The sidebar is painted directly with
cursor moves and styles rather than through a cell buffer; the document renderer
stays line-based. Mouse wheel over the pane scrolls the outline, and clicking an
entry jumps to it.

## Source mode

`s` toggles a plain source view of the raw Markdown. Tabs expand to spaces,
control characters are dropped, and long lines soft-wrap at the article width; no
line numbers, borders, or syntax highlighting are added so copied text stays
clean. Each view remembers its own scroll position, and entering source mode hides
the sidebar and clears link state. Search runs over the raw lines, while TOC and
link navigation are unavailable. Reloading or resizing updates the source lines
and preserves the visible source anchor.

## Select mode

`v` disables mouse capture so the terminal's native drag-selection and copy
shortcuts work on the rendered or source view. The status bar shows a hint,
keyboard scrolling still works, and `Esc` or `v` re-enables mouse capture.
Selection covers the visible rows because the TUI owns the alternate screen; the
app does not implement its own clipboard buffer.

## Watch and reload

Local files reload in place when the document or a referenced local image changes.
`mdr` fingerprints the document path and resolved local image paths every 400 ms and
waits for a 250 ms quiet period before reloading, which tolerates atomic editor
saves and partial writes. stdin sources are never watched.

Reload re-reads, re-parses, and re-prepares images, then reflows with the existing
visible-anchor logic so the top block stays put. Kitty placements are deleted and
the image registry is reset before new assets are transmitted, because image IDs
are reused. On read failure the previous document stays visible and the status bar
reports the error. `r` forces a reload; `--no-watch` or `watch = false` disables
automatic watching.

## tmux

v1 detects `$TMUX` and renders styled text without graphics or automatic OSC 66.
Automatic OSC 66 is limited to Kitty; Ghostty 1.4 parses but does not render it, so
Ghostty headings use the styled fallback. `--text-sizing on` overrides the
automatic check. A status warning explains the tmux fallback. Passthrough is a
later milestone.

## Performance

The v1 target is a 200 KB document painted in under 80 ms with no image
retransmission while scrolling. Layout dominates startup on code-heavy documents,
so fenced code blocks are highlighted on scoped worker threads in chunks; documents
with fewer than eight blocks stay on the single-threaded path. Syntect syntax and
theme data are loaded once per process through `OnceLock` rather than on every
reflow.

`just bench` (or `cargo bench --bench render`) generates a ~200 KB document and
reports parse, layout, and paint timings for styled and plain output. The benchmark
warms caches first so it measures steady-state layout; the PTY startup measurement
in the development guide covers process launch and first paint.

## Testing

Protocol encoders, image decoding, layout, wrapping, styled table cells, nested
quote/callout prefixes, search matching, highlight splitting, Mermaid fallback
states, and watch fingerprints/debounce are unit-tested. Remote fetching is tested against a local HTTP server, including
content-type, size, SSRF, and disk-cache behavior; a real HTTPS JPEG test is
ignored by default and run manually. Rendered output uses `insta` snapshots. TUI
startup, piped stdin, help, search, TOC, sidebar focus/jump/resize, source
toggling/search/scroll, select-mode mouse capture, navigation, resize anchoring,
Mermaid rendering, graphics transmission/cleanup, SIGINT/SIGTERM restoration, and
live reload use PTY tests. The graphics tests force `MDR_GRAPHICS=1` and check
transmit, place, delete, and that scrolling does not retransmit. CLI tests cover missing paths, invalid
configuration, broken pipes, and empty input. Real Kitty/Ghostty rendering remains
a manual matrix.
