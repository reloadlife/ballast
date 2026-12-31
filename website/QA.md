# Website checks

Checked on 2026-12-31 against the production build, in Chromium on Linux.

- Build, TypeScript and the 12 tests of the exported files pass.
- `scripts/browser-check.ts` passes on all 10 pages at 1440, 834, 390 and 320 px: no errors, nothing wider than the screen, no axe violations (WCAG 2 A/AA and 2.1 AA).
- The disk lifts, turns and goes back; the tabs work with the arrow keys; questions open.
- Without JavaScript the disk, every text and every link are there. A missing page is a real 404.

Not checked: Safari and Firefox, real phones, Lighthouse, and the deployed site.
