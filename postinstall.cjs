#!/usr/bin/env node
'use strict';

const fs = require('fs');
const path = require('path');
const https = require('https');
const crypto = require('crypto');

const packageJson = require('./package.json');
const version = packageJson.version;
const owner = 'bsbofmusic';
const repo = 'cdper-gpt-image';
const assetName = `cdper-gpt-image-v${version}-linux-x64`;
const expectedSha256ByVersion = {
  '0.1.0': '5f1bcb66ffc9c6edd3a2ea3388cf9f4bda27b9ef591d15f1bb05ad83b01e6dc2',
  '0.1.2': '2e5373c5f19f37535036b35d76435e0146faec15045e16bc1b9fc89abea7ff1f',
};
const expectedSha256 = expectedSha256ByVersion[version];
const url = `https://github.com/${owner}/${repo}/releases/download/v${version}/${assetName}`;
const vendorDir = path.join(__dirname, 'vendor');
const out = path.join(vendorDir, 'cdper-gpt-image');

function fail(message) {
  console.error(`[cdper-gpt-image] ${message}`);
  process.exit(1);
}

function install(tmp) {
  if (!expectedSha256) {
    fail(`missing sha256 for version ${version}`);
  }
  const actual = crypto.createHash('sha256').update(fs.readFileSync(tmp)).digest('hex');
  if (actual !== expectedSha256) {
    try { fs.unlinkSync(tmp); } catch (_) {}
    fail(`sha256 mismatch for ${assetName}: expected ${expectedSha256}, got ${actual}`);
  }
  fs.chmodSync(tmp, 0o755);
  fs.renameSync(tmp, out);
  console.log(`[cdper-gpt-image] installed ${assetName}`);
}

function download(downloadUrl, redirects = 0) {
  if (redirects > 5) fail('too many redirects while downloading release asset');
  https.get(downloadUrl, { headers: { 'User-Agent': 'cdper-gpt-image-postinstall' } }, (res) => {
    if (res.statusCode >= 300 && res.statusCode < 400 && res.headers.location) {
      res.resume();
      download(new URL(res.headers.location, downloadUrl).toString(), redirects + 1);
      return;
    }
    if (res.statusCode !== 200) {
      res.resume();
      fail(`failed to download ${assetName}: HTTP ${res.statusCode}`);
    }
    fs.mkdirSync(vendorDir, { recursive: true });
    const tmp = `${out}.tmp-${process.pid}`;
    const file = fs.createWriteStream(tmp, { mode: 0o755 });
    res.pipe(file);
    file.on('finish', () => file.close(() => install(tmp)));
    file.on('error', (err) => {
      try { fs.unlinkSync(tmp); } catch (_) {}
      fail(err.message);
    });
  }).on('error', (err) => fail(err.message));
}

download(url);
