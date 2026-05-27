#!/usr/bin/env node
'use strict';

const fs = require('fs');
const path = require('path');
const { spawnSync } = require('child_process');

const packageRoot = path.resolve(__dirname, '..');
const envOverride = process.env.CDPER_GPT_IMAGE_BIN;
const candidates = [
  envOverride,
  path.join(packageRoot, 'vendor', 'cdper-gpt-image'),
  path.join(packageRoot, 'target', 'release', 'cdper-gpt-image'),
  path.join(packageRoot, 'target', 'debug', 'cdper-gpt-image'),
].filter(Boolean);

const bin = candidates.find((candidate) => {
  try {
    fs.accessSync(candidate, fs.constants.X_OK);
    return true;
  } catch (_) {
    return false;
  }
});

if (!bin) {
  console.error('cdper-gpt-image binary not found. Reinstall the package or set CDPER_GPT_IMAGE_BIN=/path/to/cdper-gpt-image.');
  process.exit(127);
}

const result = spawnSync(bin, process.argv.slice(2), { stdio: 'inherit' });
if (result.error) {
  console.error(result.error.message);
  process.exit(1);
}
process.exit(result.status == null ? 1 : result.status);
