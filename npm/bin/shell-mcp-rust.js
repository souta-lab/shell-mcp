#!/usr/bin/env node
// Launcher: pick the prebuilt binary for this platform/arch and exec it,
// passing stdio, signals and the exit code straight through.
"use strict";

const { spawn } = require("node:child_process");
const path = require("node:path");

const BINARIES = {
  "linux-x64": "shell-mcp-linux-x64",
  "win32-x64": "shell-mcp-windows-x64.exe",
  "darwin-arm64": "shell-mcp-macos-arm64",
  "darwin-x64": "shell-mcp-macos-x64",
};

const key = `${process.platform}-${process.arch}`;
const name = BINARIES[key];
if (!name) {
  console.error(
    `shell-mcp-rust: no prebuilt binary for ${key}. ` +
      "Build from source instead: https://github.com/souta-lab/shell-mcp"
  );
  process.exit(1);
}

const binary = path.join(__dirname, "..", "binaries", name);
const child = spawn(binary, process.argv.slice(2), { stdio: "inherit" });

for (const signal of ["SIGINT", "SIGTERM"]) {
  process.on(signal, () => child.kill(signal));
}

child.on("error", (err) => {
  console.error(`shell-mcp-rust: failed to start ${binary}: ${err.message}`);
  process.exit(1);
});

child.on("exit", (code, signal) => {
  if (signal) {
    // Die the same way the child did, so callers see the real signal.
    process.removeAllListeners(signal);
    process.kill(process.pid, signal);
  } else {
    process.exit(code ?? 1);
  }
});
