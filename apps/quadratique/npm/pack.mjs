#!/usr/bin/env node
// Packs the npm packages of one release: one package per platform binary, and the package
// `quadratique`, whose launcher runs the binary of the platform it is installed on.
//
// usage: node pack.mjs --version <version> --out <folder> <target>=<binary>...
//
// Each <target> is a Rust target triple that the release builds. The output folder receives one
// tarball per package and `packages.json`, which lists each tarball with its package name and the
// SHA-512 integrity that npm will record for it. Packing runs no package script.

import { execFileSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const here = dirname(fileURLToPath(import.meta.url));
const repository = resolve(here, "../../..");

// The platforms that npm installs, by the Rust target that builds their binary.
const platforms = {
  "x86_64-unknown-linux-gnu": { name: "linux-x64", os: "linux", cpu: "x64", libc: "glibc" },
  "aarch64-unknown-linux-gnu": { name: "linux-arm64", os: "linux", cpu: "arm64", libc: "glibc" },
  "aarch64-apple-darwin": { name: "darwin-arm64", os: "darwin", cpu: "arm64" },
};

const { values, positionals } = parseArgs({
  options: { version: { type: "string" }, out: { type: "string" } },
  allowPositionals: true,
});
const usage = "usage: node pack.mjs --version <version> --out <folder> <target>=<binary>...";
if (!values.version || !values.out || positionals.length === 0) throw new Error(usage);
const version = values.version;
const out = resolve(values.out);

const template = JSON.parse(readFileSync(join(here, "quadratique/package.json"), "utf8"));
if (template.version !== version) {
  throw new Error(`quadratique/package.json is at ${template.version}, but the release is ${version}`);
}
const wanted = Object.values(platforms).map((platform) => `@quadratique/${platform.name}`).sort();
const listed = Object.keys(template.optionalDependencies).sort();
if (JSON.stringify(listed) !== JSON.stringify(wanted)) {
  throw new Error(`quadratique/package.json lists ${listed.join(", ")}, not ${wanted.join(", ")}`);
}
for (const [name, range] of Object.entries(template.optionalDependencies)) {
  if (range !== version) throw new Error(`quadratique/package.json asks for ${name}@${range}, not ${version}`);
}

mkdirSync(out, { recursive: true });
const stage = mkdtempSync(join(tmpdir(), "quadratique-npm-"));
const packed = [];

function pack(folder) {
  const [answer] = JSON.parse(
    execFileSync("npm", ["pack", folder, "--json", "--ignore-scripts", "--pack-destination", out], {
      encoding: "utf8",
    }),
  );
  packed.push({ name: answer.name, version: answer.version, file: answer.filename, integrity: answer.integrity });
}

try {
  for (const pair of positionals) {
    const [target, binary] = pair.split("=");
    const platform = platforms[target];
    if (!platform || !binary) throw new Error(`not <target>=<binary> with a target the release builds: ${pair}`);
    const folder = join(stage, platform.name);
    mkdirSync(join(folder, "bin"), { recursive: true });
    copyFileSync(binary, join(folder, "bin/quadratique"));
    chmodSync(join(folder, "bin/quadratique"), 0o755);
    copyFileSync(join(repository, "LICENSE"), join(folder, "LICENSE"));
    const manifest = {
      name: `@quadratique/${platform.name}`,
      version,
      description: `The quadratique binary for ${platform.name}. Install the package quadratique, which runs it.`,
      license: template.license,
      homepage: template.homepage,
      repository: template.repository,
      os: [platform.os],
      cpu: [platform.cpu],
      ...(platform.libc && { libc: [platform.libc] }),
      files: ["bin"],
      preferUnplugged: true,
    };
    writeFileSync(join(folder, "package.json"), `${JSON.stringify(manifest, null, 2)}\n`);
    writeFileSync(
      join(folder, "README.md"),
      `# @quadratique/${platform.name}\n\nThe \`quadratique\` binary for ${platform.name}. Install the package [\`quadratique\`](https://www.npmjs.com/package/quadratique), which runs it.\n`,
    );
    pack(folder);
  }

  const main = join(stage, "quadratique");
  mkdirSync(join(main, "bin"), { recursive: true });
  copyFileSync(join(here, "quadratique/package.json"), join(main, "package.json"));
  copyFileSync(join(here, "quadratique/README.md"), join(main, "README.md"));
  copyFileSync(join(here, "quadratique/bin/quadratique.js"), join(main, "bin/quadratique.js"));
  chmodSync(join(main, "bin/quadratique.js"), 0o755);
  copyFileSync(join(repository, "LICENSE"), join(main, "LICENSE"));
  pack(main);
} finally {
  rmSync(stage, { recursive: true, force: true });
}

writeFileSync(join(out, "packages.json"), `${JSON.stringify(packed, null, 2)}\n`);
for (const { name, file } of packed) console.log(`${name}: ${join(out, file)}`);
