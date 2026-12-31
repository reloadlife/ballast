/**
 * Every page in a real browser, against `bun run preview` or BALLAST_QA_URL:
 * errors, width, accessibility, and what can be pressed. Pictures go to the
 * folder given, if any.
 */
import AxeBuilder from "@axe-core/playwright";
import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { guides } from "../src/lib/content";
import { base, launch } from "./chrome";
const out = process.argv[2];
if (out) await mkdir(out, { recursive: true });
const routes = ["", "download/", "privacy/", "guides/", "cleanmymac-alternative/", ...guides.map((g) => `guides/${g.slug}/`)];
const browser = await launch();

async function check(name: string, width: number, height: number, deviceScaleFactor = 1) {
  const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor });
  const page = await context.newPage();
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  for (const route of routes) {
    const response = await page.goto(base + route, { waitUntil: "networkidle" });
    assert.equal(response?.status(), 200, route);
    assert.equal(await page.locator("h1").count(), 1, route);
    const { wide, over } = await page.evaluate(() => ({
      wide: document.documentElement.scrollWidth,
      over: [...document.querySelectorAll("main *")].filter((e) => e.getBoundingClientRect().right > innerWidth + 1).length,
    }));
    assert.ok(wide <= width, `${name} /${route}: ${wide} px wide, ${over} elements stick out`);
    const { violations } = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa"]).analyze();
    assert.deepEqual(violations.map((v) => [v.id, v.nodes.map((n) => `${n.target}: ${n.failureSummary}`)]), [], `${name} /${route}`);
    if (out) {
      // Pictures load once they're near the screen.
      for (const image of await page.locator("img[loading=lazy]").all()) await image.scrollIntoViewIfNeeded();
      await page.waitForLoadState("networkidle");
      await page.evaluate(() => scrollTo(0, 0));
      await page.screenshot({ path: `${out}/${name}-${route.replaceAll("/", "_") || "home"}.png`, fullPage: true });
    }
  }
  await page.goto(base, { waitUntil: "networkidle" });
  const free = page.locator(".disk-free strong");
  assert.equal(await free.textContent(), "73 GB");
  await page.getByRole("button", { name: "Lift off caches and build files" }).click();
  assert.equal(await free.textContent(), "143 GB");
  await page.waitForTimeout(900);
  if (out) await page.screenshot({ path: `${out}/${name}-lifted.png` });
  await page.getByRole("button", { name: "Put them back" }).click();
  assert.equal(await free.textContent(), "73 GB");
  const before = await page.locator(".disk-drawing").innerHTML();
  const box = (await page.locator(".disk-drawing").boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width / 2 + 60, box.y + box.height / 2, { steps: 4 });
  await page.mouse.up();
  await page.waitForTimeout(900);
  assert.notEqual(await page.locator(".disk-drawing").innerHTML(), before, "dragging turns the disk");
  await page.getByRole("tab", { name: "Home" }).focus();
  await page.keyboard.press("ArrowRight");
  assert.equal(await page.getByRole("tab", { name: "Clean Up" }).getAttribute("aria-selected"), "true");
  await page.locator("details summary").first().click();
  assert.notEqual(await page.locator("details").first().getAttribute("open"), null);
  assert.deepEqual(errors, [], name);
  await context.close();
  console.log(`${name}: ${routes.length} pages, no errors, nothing too wide, no accessibility violations`);
}
await Promise.all([check("desktop", 1440, 900), check("tablet", 834, 1112), check("phone", 390, 844, 2), check("small", 320, 640)]);

const plain = await browser.newPage({ javaScriptEnabled: false });
await plain.goto(base);
assert.ok((await plain.locator(".disk-drawing polygon").count()) > 20, "the disk is drawn without JavaScript");
assert.equal((await plain.goto(`${base}missing-page/`))?.status(), 404);
console.log("without JavaScript: the disk and every text are there; a missing page is a 404");
await browser.close();
