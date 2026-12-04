#!/usr/bin/env node
// Runs the quadratique binary of this platform. npm installs it from the one optional dependency
// whose `os`, `cpu` and `libc` match this machine.
"use strict";

const { spawnSync } = require("node:child_process");

const platform = `${process.platform}-${process.arch}`;
const supported = ["darwin-arm64", "linux-arm64", "linux-x64"];

function fail(message) {
  process.stderr.write(`quadratique: ${message}\n`);
  process.exit(1);
}

if (!supported.includes(platform)) {
  fail(
    `npm has no binary for ${platform}. Quadratique on npm supports ${supported.join(", ")}. ` +
      "Support for macOS on x64 and for Windows is in progress. " +
      "Build from source instead: https://github.com/Hebilicious/quadratique#build-from-source",
  );
}

let binary;
try {
  binary = require.resolve(`@quadratique/${platform}/bin/quadratique`);
} catch {
  fail(
    `the package @quadratique/${platform} is not installed. ` +
      "Install quadratique again without --no-optional or --omit=optional.",
  );
}

const result = spawnSync(binary, process.argv.slice(2), { stdio: "inherit" });
if (result.error) {
  fail(`cannot run ${binary}: ${result.error.message}`);
}
if (result.signal) {
  process.kill(process.pid, result.signal);
}
process.exit(result.status ?? 1);
