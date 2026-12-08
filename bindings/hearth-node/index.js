const path = require('node:path');
const fs = require('node:fs');

function cargoTargetDirectory() {
  if (process.env.HEARTH_TARGET_DIR) return process.env.HEARTH_TARGET_DIR;
  if (process.env.CARGO_TARGET_DIR) return process.env.CARGO_TARGET_DIR;
  try {
    const { execFileSync } = require('node:child_process');
    const out = execFileSync('cargo', ['metadata', '--format-version', '1', '--no-deps'], {
      cwd: path.join(__dirname, '..', '..'),
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
    });
    const m = out.match(/"target_directory":"([^"]+)"/);
    return m ? JSON.parse('"' + m[1] + '"') : null;
  } catch (_e) {
    return null;
  }
}

function cargoCandidateDirs() {
  const dir = cargoTargetDirectory();
  if (!dir) return [];
  const names = [
    'libhearth_node.dylib',
    'libhearth_node.so',
    'hearth_node.dll',
    'libhearth_node.dll',
  ];
  const out = [];
  for (const profile of ['debug', 'release']) {
    for (const n of names) out.push(path.join(dir, profile, n));
  }
  return out;
}

function prebuiltPackageName() {
  const key = `${process.platform}-${process.arch}`;
  const map = {
    'darwin-arm64': '@hearth/core-darwin-arm64',
    'darwin-x64': '@hearth/core-darwin-x64',
    'linux-x64': '@hearth/core-linux-x64-gnu',
    'linux-arm64': '@hearth/core-linux-arm64-gnu',
    'win32-x64': '@hearth/core-win32-x64-msvc',
  };
  return map[key] || null;
}

function loadNative() {
  const candidates = [
    path.join(__dirname, 'hearth.node'),
    ...cargoCandidateDirs(),
  ];

  const existing = [];
  for (const candidate of candidates) {
    try {
      existing.push({ candidate, mtime: fs.statSync(candidate).mtimeMs });
    } catch (_e) {
      // not present
    }
  }
  existing.sort((a, b) => b.mtime - a.mtime);

  for (const { candidate: c } of existing) {
    try {
      if (c.endsWith('.node')) {
        return require(c);
      } else {
        const mod = { exports: {} };
        process.dlopen(mod, c);
        return mod.exports;
      }
    } catch (_e) {
      // try next candidate
    }
  }

  const pkg = prebuiltPackageName();
  if (pkg) {
    try {
      return require(pkg);
    } catch (_e) {
      // fall through
    }
  }

  throw new Error('Failed to load @hearth/core native binary from candidate paths.');
}

module.exports = loadNative();
