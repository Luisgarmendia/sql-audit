#!/usr/bin/env node
// Builds brand PNG rasters (via headless Chrome) and brand/sql-audit.ico (PNG frames).
// No npm dependencies. Usage: node brand/build-assets.mjs
import { spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)));
const svgPath = join(root, "mark.svg");
const pngDir = join(root, "png");
const icoPath = join(root, "sql-audit.ico");

const PNG_SIZES = [16, 24, 32, 48, 64, 128, 180, 256, 512];
const ICO_SIZES = [16, 24, 32, 48, 64, 128, 256];

function findChrome() {
  const candidates = [
    process.env.CHROME_PATH,
    process.env.CHROME,
    "C:/Program Files/Google/Chrome/Application/chrome.exe",
    "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
    "C:/Program Files/Chromium/Application/chrome.exe",
    "/usr/bin/google-chrome",
    "/usr/bin/google-chrome-stable",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  ].filter(Boolean);
  for (const candidate of candidates) {
    if (existsSync(candidate)) return candidate;
  }
  throw new Error(
    "Headless Chrome not found. Set CHROME_PATH to a Chrome/Chromium executable.",
  );
}

function pngSize(bytes) {
  const sig = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
  for (let i = 0; i < sig.length; i++) {
    if (bytes[i] !== sig[i]) throw new Error("not a PNG file");
  }
  return { width: bytes.readUInt32BE(16), height: bytes.readUInt32BE(20) };
}

function buildIco(sizes, outPath) {
  const frames = sizes.map((size) => {
    const bytes = readFileSync(join(pngDir, `mark-${size}.png`));
    return { size, bytes };
  });
  const headerSize = 6 + frames.length * 16;
  const header = Buffer.alloc(headerSize);
  header.writeUInt16LE(0, 0); // reserved
  header.writeUInt16LE(1, 2); // type: icon
  header.writeUInt16LE(frames.length, 4);
  let offset = headerSize;
  frames.forEach(({ size, bytes }, index) => {
    const entry = 6 + index * 16;
    header.writeUInt8(size >= 256 ? 0 : size, entry); // width, 0 means 256
    header.writeUInt8(size >= 256 ? 0 : size, entry + 1); // height
    header.writeUInt8(0, entry + 2); // color count
    header.writeUInt8(0, entry + 3); // reserved
    header.writeUInt16LE(1, entry + 4); // planes
    header.writeUInt16LE(32, entry + 6); // bit depth
    header.writeUInt32LE(bytes.length, entry + 8);
    header.writeUInt32LE(offset, entry + 12);
    offset += bytes.length;
  });
  writeFileSync(outPath, Buffer.concat([header, ...frames.map((f) => f.bytes)]));
}

function main() {
  const chrome = findChrome();
  const svg = readFileSync(svgPath, "utf8");
  mkdirSync(pngDir, { recursive: true });

  const scratch = mkdtempSync(join(tmpdir(), "sqlaudit-brand-"));
  try {
    for (const size of PNG_SIZES) {
      const outPath = join(pngDir, `mark-${size}.png`);
      const sizedSvg = svg
        .replace(/\bwidth="[^"]*"/, `width="${size}"`)
        .replace(/\bheight="[^"]*"/, `height="${size}"`);
      const htmlPath = join(scratch, `render-${size}.html`);
      const html = `<!doctype html><html><head><meta charset="utf-8"><style>
        html, body { margin: 0; padding: 0; background: transparent; overflow: hidden; }
        svg { display: block; }
      </style></head><body>${sizedSvg}</body></html>`;
      writeFileSync(htmlPath, html, "utf8");
      const pageUrl = pathToFileURL(htmlPath).href;
      let ok = false;
      for (let attempt = 1; attempt <= 3 && !ok; attempt++) {
        const result = spawnSync(
          chrome,
          [
            "--headless=new",
            "--disable-gpu",
            "--hide-scrollbars",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-background-networking",
            "--disable-background-mode",
            "--run-all-compositor-stages-before-draw",
            "--virtual-time-budget=2000",
            "--force-device-scale-factor=1",
            "--default-background-color=00000000",
            `--window-size=${size},${size}`,
            `--screenshot=${outPath}`,
            pageUrl,
          ],
          { encoding: "utf8", timeout: 60_000 },
        );
        if (result.error) throw result.error;
        if (result.status !== 0) {
          throw new Error(
            `Chrome failed for ${size}px (exit ${result.status}): ${result.stderr || result.stdout}`,
          );
        }
        if (!existsSync(outPath)) {
          throw new Error(`Chrome did not write ${outPath}`);
        }
        const bytes = readFileSync(outPath);
        const dims = pngSize(bytes);
        if (dims.width !== size || dims.height !== size) {
          throw new Error(
            `expected ${size}x${size}, got ${dims.width}x${dims.height} for mark-${size}.png`,
          );
        }
        // An empty/transparent screenshot compresses to a few hundred bytes; retry.
        ok = bytes.length >= 400;
      }
      if (!ok) throw new Error(`Chrome produced an empty ${size}px render`);
    }
  } finally {
    try {
      rmSync(scratch, { recursive: true, force: true, maxRetries: 30, retryDelay: 300 });
    } catch (err) {
      console.warn(`warning: could not remove scratch dir ${scratch}: ${err.message}`);
    }
  }

  buildIco(ICO_SIZES, icoPath);

  console.log("Built brand assets:");
  for (const size of PNG_SIZES) {
    const p = join(pngDir, `mark-${size}.png`);
    console.log(`  png/mark-${size}.png  ${statSync(p).size} bytes`);
  }
  console.log(`  sql-audit.ico      ${statSync(icoPath).size} bytes`);
}

main();
