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

Local images are prepared before layout:

1. `doc` keeps block-level `Image` nodes with alt text and source paths.
2. `image::prepare` resolves local paths relative to the document, decodes PNG,
   JPEG, WebP, and GIF (first frame), prescales large images, and re-encodes them
   as PNG. Remote and unreadable images are skipped and fall back to captions.
3. `layout` turns an image into `LineKind::Graphic` rows. Each row carries the
   image ID, placement ID, cell box, and row offset. The box preserves aspect
   ratio using terminal cell metrics when available (fallback 8×17 px), is
   centered in the article, and is capped at 30 rows.
4. The TUI transmits each image once, places only visible rows, crops the source
   rectangle when the user scrolls into the middle of an image, and deletes
   offscreen placements. Exit and panic paths emit a delete-all command.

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

## Modules

| Module | Responsibility |
| --- | --- |
| `cli` | argument parsing and mode selection |
| `config` | TOML config, defaults, env overrides |
| `source` | file, stdin, `/dev/tty` setup |
| `doc` | document IR, comrak parsing, normalization |
| `layout` | display width, wrapping, tables, graphic boxes, anchors |
| `render` | lines, SGR, OSC 8, OSC 66, stream/screen painters |
| `theme` | dark/light palettes and automatic detection |
| `kitty` | pure protocol encoder, environment probing, image registry |
| `image` | local resolution, decode, prescale, PNG encoding |
| `ui` | event loop, input, scroll, help, graphics placement, cleanup |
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
- Remote images are HTTPS-only by default, visible-first, size/timeout limited, and
  cached.
- Decode raster formats with `image`; SVG with `resvg`; GIFs use the first frame in
  v1.
- Prescale to the display box before transmitting.
- Bounded memory and disk caches.
- Every image has an alt-text/caption fallback.

## tmux

v1 detects `$TMUX` and renders styled text without graphics or automatic OSC 66.
`--text-sizing on` overrides the automatic check. A status warning explains the
fallback. Passthrough is a later milestone.

## Testing

Protocol encoders, image decoding, layout, wrapping, tables, and links are
unit-tested. Rendered output uses `insta` snapshots. TUI startup, piped stdin,
help, graphics transmission/cleanup, and resize behavior use PTY tests; the
graphics test forces `MDR_GRAPHICS=1` and checks transmit, place, and delete
sequences. Real Kitty/Ghostty rendering remains a manual matrix.
