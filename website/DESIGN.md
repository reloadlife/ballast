# How the website looks

The site uses the apps' own look, called Deck. The root [DESIGN.md](../DESIGN.md) has the reasons; when it changes, this follows. Values are in `src/app/globals.css`.

## The disk

The homepage opens with the app's own drawing: a deck the size of the whole disk, and a block for each kind of data. `src/lib/disk-block.ts` has the same geometry as `DiskBlock.swift`. The area a block covers is its true share, all blocks are equally tall, and bare deck is free space.

- It's SVG and part of the page, so it's there before any script runs.
- Dragging turns it. Pointing at a block or its row lifts it. The button takes off what can be cleaned and the free figure grows with it.
- Nothing moves on its own. With Reduce Motion the change is immediate.
- The figures are samples, and the page says so.

## Color

Green-black ink on concrete grey. Orange means one of two things: this can be cleaned, or this is the main button. Never use it as decoration. Text on orange is nearly black, and orange text on grey uses the darker `--orange-text`.

## Type

Barlow Condensed Bold for page titles, section titles and big figures. Inter for everything else, and for the headings inside guides. Sentence case, no small capitals and no labels above headings.

## Layout

A 1216 px column with 40 px at the sides, 22 px on small screens. Sections are set apart by space. One dark band, for the engine, breaks the page. White surfaces only where something is a list or an action: the verdicts and the downloads. Corners are 3 to 12 px, and nothing but the disk has a shadow.

## Pictures

Real ones of the apps, unframed, with a caption that says which system and that the data is a sample. No drawn windows or made-up interface.

## Words

Short sentences that say what happens. Say "preview" wherever Linux and Windows come up, and name what can't be undone.
