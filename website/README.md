# Ballast website

Static Next.js App Router site for GitHub Pages: Bun, Turbopack and Tailwind CSS. The disk on the homepage is SVG drawn by React, with no 3D library. How it should look is in [DESIGN.md](DESIGN.md).

## Local work

```sh
cd website
bun install --frozen-lockfile
bun run dev
# http://localhost:3000/ballast/
bun run build
bun run check
bun test
bun run preview
# http://127.0.0.1:4173/ballast/
```

`out/` is the deployable artifact. The preview serves the real export at the project subpath and returns the custom 404 for missing pages.

## GitHub Pages

The workflow `.github/workflows/website.yml` builds and validates pull requests. Pushes to `main` or manual workflow dispatch on `main` also deploy the artifact.

1. In repository Settings → Pages, select **GitHub Actions** as the publishing source.
2. Merge/push the website and workflow to `main`.
3. Verify the deployed site, all guide routes, and assets at `https://reloadlife.github.io/ballast/`.

## Future custom domain

Set the repository variable `BALLAST_SITE_URL` to the complete canonical HTTPS URL (for example `https://<your-domain>.app/`), configure that verified domain in GitHub Pages with its required DNS records, and rerun the workflow. `NEXT_PUBLIC_SITE_URL` controls both Next's basePath and every canonical, social-image, sitemap, and llms URL. Root-domain hosting uses an empty basePath. Do not set the new URL before the domain is ready. Enable HTTPS; `.app` requires it. Review GitHub's domain verification and DNS guidance before changing production.

## Search and answer-engine foundations

- Ten static, substantive public pages; unique titles/descriptions, canonical URLs, social previews.
- Visible answers mirrored in FAQPage JSON-LD; SoftwareApplication and Article/BreadcrumbList markup without fabricated ratings or reviews.
- Sitemap, ordinary crawlable links, semantic headings, accessible native disclosures, self-hosted fonts.
- `llms.txt` as an optional plain-text discovery aid; it does not guarantee ingestion or ranking.
- Google Search Console / Bing Webmaster verification and sitemap submission are post-deployment tasks. Neither SEO rankings, AI citations nor rich results can be guaranteed. Google does not require special AI markup: https://developers.google.com/search/docs/appearance/ai-features
- On GitHub project sites, `robots.txt` is at `/ballast/robots.txt`; crawlers generally consult the **origin-root** `/robots.txt`. The repo cannot control the account-root file. Use Search Console's sitemap submission and check origin policy after deployment. Custom-domain hosting serves this file at root.

## What the site says

Take facts from the repository's README, `docs/features.md`, `docs/rust-core.md` and the release notes. The speed and memory figures come from CI's "Full scan benchmark" on a virtual M1 Mac, and compare Ballast with its own earlier engine. Don't claim an advantage over other apps that nobody has measured. Linux and Windows are previews, and the site says what hasn't been tried.

## Pictures

- `public/app/*.webp`: real pictures of the apps with sample data, made from the ones in `docs/` by `bun scripts/images.ts`.
- `public/og.png`: made by `bun scripts/create-og.ts` from the same drawing as the homepage's disk.
- `public/icon.png`: from `docs/icon.png`.

Inter and Barlow Condensed are self-hosted, both under the OFL.

## Checks in a browser

```sh
bun run preview
CHROME_PATH=/path/to/chrome bun scripts/browser-check.ts /path/for/pictures
```

It opens every page at four sizes and fails on an error, a page wider than the screen or an accessibility violation (axe, WCAG 2.1 AA). It also lifts and turns the disk, uses the tabs with the keyboard, and reads the homepage without JavaScript. Set `BALLAST_QA_URL` to check the deployed site.
