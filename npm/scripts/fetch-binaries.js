#!/usr/bin/env node
// Download the prebuilt binaries for this package version from the GitHub
// Release into ../binaries/, so the published npm package is self-contained
// (no download at install time). Runs automatically via prepublishOnly.
"use strict";

const fs = require("node:fs");
const https = require("node:https");
const path = require("node:path");

const ASSETS = [
  "shell-mcp-linux-x64",
  "shell-mcp-windows-x64.exe",
  "shell-mcp-macos-arm64",
  "shell-mcp-macos-x64",
];

const version = process.argv[2] || require("../package.json").version;
const outDir = path.join(__dirname, "..", "binaries");
fs.mkdirSync(outDir, { recursive: true });

function download(url, dest, redirects = 0) {
  return new Promise((resolve, reject) => {
    https
      .get(url, { headers: { "user-agent": "shell-mcp-rust-fetch-binaries" } }, (res) => {
        if ([301, 302, 303, 307, 308].includes(res.statusCode)) {
          res.resume();
          if (redirects > 5) return reject(new Error(`too many redirects for ${url}`));
          return resolve(download(res.headers.location, dest, redirects + 1));
        }
        if (res.statusCode !== 200) {
          res.resume();
          return reject(new Error(`GET ${url} -> HTTP ${res.statusCode}`));
        }
        const file = fs.createWriteStream(dest);
        res.pipe(file);
        file.on("finish", () => file.close(resolve));
        file.on("error", reject);
      })
      .on("error", reject);
  });
}

(async () => {
  for (const asset of ASSETS) {
    const url = `https://github.com/souta-lab/shell-mcp/releases/download/v${version}/${asset}`;
    const dest = path.join(outDir, asset);
    console.log(`fetching ${url}`);
    for (let attempt = 1; ; attempt++) {
      try {
        await download(url, dest);
        break;
      } catch (err) {
        if (attempt >= 3) throw err;
        console.log(`  retry ${attempt}: ${err.message}`);
        await new Promise((r) => setTimeout(r, 2000 * attempt));
      }
    }
    if (!asset.endsWith(".exe")) fs.chmodSync(dest, 0o755);
    const size = fs.statSync(dest).size;
    if (size < 100_000) throw new Error(`${asset} looks too small (${size} bytes)`);
    console.log(`  -> binaries/${asset} (${size} bytes)`);
  }
})().catch((err) => {
  console.error(`fetch-binaries failed: ${err.message}`);
  process.exit(1);
});
