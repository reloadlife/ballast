/** Chrome for the scripts here: CHROME_PATH, or where a Mac has it. */
import { chromium } from "playwright-core";
export const launch = () =>
  chromium.launch({
    executablePath: process.env.CHROME_PATH || "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  });
export const base = process.env.BALLAST_QA_URL || "http://127.0.0.1:4173/ballast/";
