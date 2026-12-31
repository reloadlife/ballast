/** The picture shown when the site is shared, with the site's own block and fonts. */
import { resolve } from "node:path";
import { drawing, resting, view } from "../src/lib/disk-block";
import { launch } from "./chrome";
const root = resolve(import.meta.dir, "..");
const font = async (path: string) =>
  `data:font/woff2;base64,${Buffer.from(await Bun.file(resolve(root, "node_modules", path)).arrayBuffer()).toString("base64")}`;
const inter = await font("@fontsource-variable/inter/files/inter-latin-wght-normal.woff2");
const barlow = await font("@fontsource/barlow-condensed/files/barlow-condensed-latin-700-normal.woff2");
const { floor, edge, under, blocks } = drawing(resting);
const shaded = (points: string, color: string, shade: number) =>
  `<polygon points="${points}" fill="${color}"/><polygon points="${points}" opacity="${shade}"/>`;
const svg = `<svg viewBox="0 0 ${view.width} ${view.height}">
  <filter id="soft"><feGaussianBlur stdDeviation="18"/></filter>
  <polygon points="${under}" opacity=".2" filter="url(#soft)"/>
  ${edge.map((s) => shaded(s.points, "#f8f9f8", s.shade)).join("")}<polygon points="${floor}" fill="#f8f9f8"/>
  ${blocks.map((b) => b.sides.map((s) => shaded(s.points, b.category.color, s.shade)).join("") + `<polygon points="${b.top}" fill="${b.category.color}"/>`).join("")}
</svg>`;
const browser = await launch();
const page = await browser.newPage({ viewport: { width: 1200, height: 630 } });
await page.setContent(`<style>
  @font-face { font-family: Inter; src: url(${inter}); font-weight: 100 900 }
  @font-face { font-family: Barlow; src: url(${barlow}); font-weight: 700 }
  body { margin: 0; height: 630px; background: #e9ecea; color: #182b2d; font-family: Inter; position: relative; overflow: hidden }
  div { position: absolute; left: 72px; top: 66px; width: 500px }
  b { font-size: 32px; letter-spacing: -.02em }
  h1 { font: 700 116px/.89 Barlow; margin: 56px 0 34px }
  p { font-size: 25px; line-height: 1.45; margin: 0; color: #4a5a59 }
  svg { position: absolute; right: 0; top: 66px; width: 640px; overflow: visible }
</style><div><b>Ballast</b><h1>Make room for what’s next.</h1><p>Free, open-source disk cleaner<br>for Mac, Linux and Windows</p></div>${svg}`);
await page.evaluate(() => document.fonts.ready);
await page.screenshot({ path: resolve(root, "public/og.png") });
await browser.close();
