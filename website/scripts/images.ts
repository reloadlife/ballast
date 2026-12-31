/**
 * The site's pictures of the apps, from the ones in docs/. Run it again when
 * those change: bun scripts/images.ts
 */
import { resolve } from "node:path";
import sharp from "sharp";
const docs = resolve(import.meta.dir, "../../docs");
const out = resolve(import.meta.dir, "../public/app");
const pictures: [name: string, from: string, width: number][] = [
  ["mac-home", "overview-light.png", 1400],
  ["linux-home", "desktop/home-light.png", 1680],
  ["linux-clean-up", "desktop/clean-up-light.png", 1680],
  ["linux-explorer", "desktop/explorer-light.png", 1680],
  ["linux-duplicates", "desktop/duplicates-light.png", 1680],
  ["linux-performance", "desktop/performance-light.png", 1680],
];
for (const [name, from, width] of pictures) {
  const { height, size } = await sharp(resolve(docs, from))
    .resize({ width })
    .webp({ quality: 88 })
    .toFile(resolve(out, `${name}.webp`));
  console.log(`${name}.webp ${width}×${height}, ${Math.round(size / 1024)} KB, from docs/${from}`);
}
