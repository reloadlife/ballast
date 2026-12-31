export const siteUrl = (
  process.env.NEXT_PUBLIC_SITE_URL || "https://reloadlife.github.io/ballast/"
).replace(/\/$/, "");
export const basePath = new URL(siteUrl).pathname.replace(/\/$/, "");
export const asset = (path: string) => `${basePath}/${path.replace(/^\//, "")}`;
export const absolute = (path = "") => `${siteUrl}/${path.replace(/^\//, "")}`;
export const github = "https://github.com/reloadlife/ballast";
export const releases = `${github}/releases/latest`;
export const download = `${releases}/download/Ballast.zip`;
export const description =
  "Free, open-source disk analyzer and safe cleaner for Mac, with a preview for Linux and Windows. See what fills your disk and clean what can go. The engine is written in Rust.";
