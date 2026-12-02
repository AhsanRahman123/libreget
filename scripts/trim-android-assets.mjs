import fs from "node:fs";
import path from "node:path";

const BUILD_DIR = path.resolve("build");
const DESKTOP_ONLY_FILES = [
  "logo-macos.png",
  "logo-windows.svg",
  "logo-linux.svg",
];

if (!fs.existsSync(BUILD_DIR)) {
  process.exit(0);
}

let removedBytes = 0;
for (const rel of DESKTOP_ONLY_FILES) {
  const target = path.join(BUILD_DIR, rel);
  if (fs.existsSync(target)) {
    removedBytes += fs.statSync(target).size;
    fs.unlinkSync(target);
  }
}

console.log(`Trimmed ${(removedBytes / 1024).toFixed(1)} KB of desktop-only assets from build/`);
