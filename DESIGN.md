---
name: Ballast
description: The disk as a deck of solid blocks, in green-black ink and concrete grey, with orange for what can go.
colors:
  accent: "#F4602A"
  accent-soft: "#F9A886"
  on-accent: "#150A04"
  hazard: "#B0162F"
  destructive: "#C4271B"
  verdict-safe: "#176D50"
  verdict-caution: "#8B5200"
  verdict-blocked: "#556463"
  water: "#E9ECEA"
  sidebar: "#DCE1DE"
  shoal: "#F8F9F8"
  land: "#BFC4C0"
  contour: "rgba(33, 56, 58, 0.16)"
  depth-0: "#D2D9D6"
  depth-1: "#AAB7B4"
  depth-2: "#80928F"
  depth-3: "#415A5B"
  depth-4: "#182B2D"
  control: "#2F4748"
  on-ink: "#FFFFFF"
  path-text: "#4F5F5E"
typography:
  hero:
    fontFamily: "SF Pro Condensed, SF Pro, -apple-system, system-ui"
    fontSize: "104px"
    fontWeight: 700
    letterSpacing: "-0.02em"
    fontFeature: "tnum"
  title:
    fontFamily: "SF Pro, -apple-system, system-ui"
    fontSize: "15px"
    fontWeight: 600
  headline:
    fontFamily: "SF Pro, -apple-system, system-ui"
    fontSize: "13px"
    fontWeight: 700
  body:
    fontFamily: "SF Pro, -apple-system, system-ui"
    fontSize: "13px"
    fontWeight: 400
  sounding:
    fontFamily: "SF Pro, -apple-system, system-ui"
    fontSize: "13px"
    fontWeight: 500
    fontFeature: "tnum"
  callout:
    fontFamily: "SF Pro, -apple-system, system-ui"
    fontSize: "12px"
    fontWeight: 400
rounded:
  bar: "3px"
  tile: "3px"
  row: "6px"
  card: "8px"
  panel: "12px"
spacing:
  row-y: "9px"
  gap: "12px"
  inset: "16px"
  section: "26px"
  page-x: "32px"
components:
  button-ink:
    backgroundColor: "{colors.accent}"
    textColor: "{colors.on-accent}"
    rounded: "{rounded.row}"
    padding: "7px 16px"
  button-ink-large:
    backgroundColor: "{colors.accent}"
    textColor: "{colors.on-accent}"
    typography: "{typography.title}"
    rounded: "{rounded.row}"
    padding: "11px 22px"
  button-ink-disabled:
    backgroundColor: "{colors.depth-0}"
    rounded: "{rounded.row}"
    padding: "7px 16px"
  button-destructive:
    backgroundColor: "{colors.destructive}"
    textColor: "#FFFFFF"
    rounded: "{rounded.row}"
    padding: "7px 16px"
  text-link:
    textColor: "{colors.depth-3}"
  sidebar-row:
    rounded: "{rounded.row}"
    padding: "0 10px"
    height: "34px"
  sidebar-row-selected:
    backgroundColor: "{colors.depth-4}"
    textColor: "{colors.on-ink}"
    rounded: "{rounded.row}"
    padding: "0 10px"
    height: "34px"
  chart-surface:
    backgroundColor: "{colors.shoal}"
    rounded: "{rounded.card}"
    padding: "{spacing.inset}"
  chip:
    typography: "{typography.callout}"
    padding: "5px 11px"
  share-bar:
    backgroundColor: "{colors.depth-0}"
    height: "5px"
---

# Design System: Ballast

## Overview

**Creative North Star: "Deck"**

The disk is a deck. What it holds stands on it as solid blocks, and cleaning lifts blocks off. The owner's brief was "keep it minimalistic and chic": green-black ink, concrete greys, one orange, few words, one big number.

There is one signature move, the turnable block on Home. Everything around it is quiet: flat rows on plain surfaces, a plain sidebar, standard macOS controls. Nothing moves on its own except while data loads.

Colors live in `ChartPalette` (Sources/BallastCore/StatusSnapshot+Color.swift), so the app, menu bar and widget agree; `Theme` exposes them with type, radii and spacing. The frontmatter holds the light values. Dark and Increase Contrast values are in `.impeccable/design.json`. Some token names (`water`, `shoal`, `land`, `sounding`) are left from the previous look; they are only names.

**Key Characteristics:**
- Ink and concrete greys carry everything; orange is the only accent.
- One 3D object, the disk; its footprints are true shares.
- One condensed bold figure leads a page.
- Small corners: 3, 6, 8 and 12.
- Light, dark and Increase Contrast are each tuned.

## Colors

Green-tinted greys, one orange, one red.

### Primary
- **Orange** (`accent`): Caches on the disk, anything gathered or ticked to clean (map tiles, the Clean Up badge, phone picks), and the primary button. Text on it is near-black (`on-accent`).
- **Soft Orange** (`accent-soft`): Build files, beside Caches. Data only.

### Secondary
- **Red** (`hazard`): something the user can act on: low space, items that need review, a check that needs attention.
- **Delete Red** (`destructive`): the button for deleting permanently, with a white label.

### Tertiary
- **Green, Amber, Slate** (`verdict-safe`, `verdict-caution`, `verdict-blocked`): the second cue of a safety verdict. Quit-first takes `depth-3`.

### Neutral
- **Page** (`water`), **Sidebar** (`sidebar`, a step darker) and **Surface** (`shoal`, a step lighter, for grouped rows and the bare deck).
- **Five greys** (`depth-0` to `depth-4`): size and emphasis. In dark they invert, so heavier is always stronger. `depth-3` (`Theme.sea`) is links, symbols and progress; `depth-4` (`Theme.ink`) is the selected sidebar row, with `on-ink` text.
- **Concrete** (`land`): System Data and macOS's own folders.
- **Hairline** (`contour`): dividers and outlines.
- **Control** (`control`): the fill of segmented pickers and toggle buttons, tuned for white labels.
- **Path** (`path-text`): file paths and row details.

### Named Rules
**The Orange Means Clean Rule.** Orange marks what can be cleaned, or the one primary action. Never decoration.

**The Heavier Is Stronger Rule.** Share bars and map tiles step through the five greys by weight. Disk categories keep a fixed color: Applications `depth-4`, Your files `depth-3`, Caches `accent`, Build files `accent-soft`, Other `depth-0`, System Data `land`, In Trash slate with hatching.

**The Checked Label Rule.** Text on a grey takes its pair from `dataLabel(forBand:)`: at least 5:1, and 7:1 under Increase Contrast.

## Typography

**Display Font:** SF Pro, condensed width, bold
**Body Font:** SF Pro, macOS text styles

**Character:** One system family. The width change alone separates the lead figure from everything else. Digits are tabular.

### Hierarchy
- **Hero** (700, condensed): 104 on Home, 76 when narrow, 72 on Phone, 22 to 36 for smaller totals. Home tracks it at -2%.
- **Title** (title3, 600): the first finding, answers, empty states, large buttons.
- **Headline** (headline): section titles.
- **Body** (body, 400): row names and prose.
- **Sounding** (body, 500, tabular): byte figures; section totals use 600.
- **Callout** (callout, secondary): notes, reasons, paths.

### Named Rules
**The Measured Number Rule.** Figures are measured, never estimated. When the exact amount can't be known, say so: "up to", "at least", "Size not known".

**The One Edge Rule.** Byte figures in a list align right on one edge. They count to new values, except live scan figures.

## Layout

A split view: a 200 to 220pt sidebar and one page. Every page has its own sidebar row, in groups: Home; Storage (Clean Up, Disk, Big Files, Growth); Mac and phone (Performance, Health, Phone); Developer (Projects, Tools).

Pages have 32pt side margins and 26pt between sections. A column of rows stops at 960pt. Pages with two columns split from 1060pt. Headers, rows and footers use `ViewThatFits`: controls drop below the text, and Home stacks figure, block, list. No page sets a minimum width.

**The Space Divides Rule.** Space and headers separate sections; hairlines separate rows. A surface never sits inside another.

## Elevation & Depth

Flat by default, with three tones: sidebar, page, surface. Solid depth is kept for data. The deck casts soft shadows, and map tiles show a darker front edge (3 to 10pt, taller when heavier). Page surfaces have no shadow.

Liquid Glass is for small floating tools: the dock, filter chips, the selected-item bar in Disk and a few summary panels. Never glass on glass, and never on the sidebar.

## Shapes

Small, continuous corners: 3 for bars and tiles, 6 for buttons and rows, 8 for surfaces, 12 for glass panels. Capsules are only for glass chips, the dock, and thin share and progress bars. Hairlines are one device pixel. Surfaces have no border, except under Increase Contrast.

## Components

### Disk block (signature)
`DiskBlock`, on Home and the first-run page. All blocks are equally tall, so footprint and volume are both the true share; the bare deck is free space. Caches and Build files float slightly off the deck. In Trash has a dashed inset. Drag to turn it. Hovering a block lifts it and lights its row in the list, and the reverse; clicking either opens that category. Blocks rise once when Home opens. After a cleanup a piece of the moved size lifts away. VoiceOver reads it as one summary.

The menu bar panel shows the block on its Disk tab and the flat version, `DepthBar`, 14pt tall, on Overview; widgets draw the same bar at 14 or 26pt: same colors, hatched Trash, a line where free space starts.

### Buttons
- **Primary** (`.ink`, `.inkLarge`): orange plate, near-black semibold label, 6pt corners. Disabled turns `depth-0`. Presses to 0.97.
- **Permanent delete** (`.inkDestructive`, `.inkDestructiveLarge`): red plate, white label. Clean Up switches to it when the choice can't be undone.
- **Secondary:** `.bordered`, or borderless in `depth-3`.
- **Text link** (`.textLink`): underlined, in `depth-3`, not system blue.

**The One Plate Rule.** A view has one orange plate, for its main action. On Home it belongs to the first finding; the rest are bordered.

### Sidebar
Our own rows, not a `List`, so selection is ink and not the system accent. 34pt tall, 6pt corners, `contour` on hover. The Clean Up count is an orange badge; a connected phone shows a dot. Arrow keys move between pages. The footer shows free space and turns red when low.

### Surfaces and rows
`ChartSection` puts a header and total on the page and the rows on one surface. Home's findings are one list, five at first: mark, title, reason, one action. Share bars are 5pt on a `depth-0` track and go first when space is tight.

### Map
`TreemapCanvas`, on Disk. Tiles have true areas, 2pt gaps and labels that show only when they fit. Gathered tiles are orange, macOS folders concrete, locked ones dashed. Age mode uses the same five greys with a legend.

### Ask
One field on Home, shown only when the on-device model is available. The model picks a filter; the answer is Ballast's own rows and figures.

**The Labelled Guess Rule.** Text the on-device model writes is titled as a guess, says it can be wrong, and never changes a verdict.

### Safety marks
**The Shape First Rule.** A verdict is a shape and words before it is a color: circle with a check "Safe to clean", pause rectangle "Quit the app first", triangle "Check before cleaning", lock "Protected". A mark on its own carries the words as help and VoiceOver text.

### Filter chips and dock
Glass capsules, 11 by 5pt; the selected chip is tinted `depth-3` and semibold. The dock gathers what's picked to clean: count, size, what needs review (red), Review List. It hides on Clean Up.

### Empty and loading
`EmptyChart`: a symbol in `depth-3`, a title, one sentence, an optional action. `SkeletonRows` shimmer only while data loads.

### Motion
Presses take 160ms, state changes 260ms, layout 360ms, exits 140ms, counting figures 600ms, a cleanup 750ms. Pages change with a short blur and lift.

**The Calm Fallback Rule.** Reduce Motion turns animation off: no rise, no lifting piece, no shimmer. Pages keep a 180ms crossfade. The block still turns under the hand, without momentum.

## Do's and Don'ts

### Do:
- **Do** keep orange for what can be cleaned and the primary action.
- **Do** lead a page with at most one large figure.
- **Do** pair every verdict shape with its words.
- **Do** take colors from `Theme`, with light, dark and Increase Contrast values.
- **Do** set `.tint(Theme.control)` on each segmented picker and toggle button.
- **Do** give every animation a Reduce Motion fallback.

### Don't:
- **Don't** add a second 3D object or turn other charts into scenery.
- **Don't** show an estimate as a measurement, or a model's guess as a fact.
- **Don't** use red for decoration, verdicts or plain errors.
- **Don't** make buttons capsules or put a surface inside a surface.
- **Don't** animate at rest.
