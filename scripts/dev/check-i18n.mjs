#!/usr/bin/env node
// Validate GUI locale YAML resources (docs/11-i18n.md).
//
// Usage:
//   node scripts/dev/check-i18n.mjs [--root <repo-root>]
//
// Checks:
//   - restricted YAML subset style (2-space indent, double-quoted values,
//     valid escapes, no tabs/CRLF/trailing whitespace/BOM/end-of-file newline)
//   - duplicate keys and empty mappings
//   - identical key sets across locales (missing/extra translations)
//   - non-empty values, matching %{placeholder} sets, untranslated CJK in en-US
//   - unused keys (not referenced by any Rust source literal or dynamic key prefix)
//   - literal t("...") / t_args("...") keys missing from the default locale
//
// Exits non-zero when any error is found.

import fs from 'node:fs';
import path from 'node:path';

const BASE_LOCALE = 'zh-CN';

function parseArgs(argv) {
  let root = process.cwd();
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--root') {
      const value = argv[++i];
      if (!value) throw new Error('--root requires a path');
      root = path.resolve(value);
    } else if (arg === '-h' || arg === '--help') {
      console.log('usage: node scripts/dev/check-i18n.mjs [--root <repo-root>]');
      process.exit(0);
    } else {
      throw new Error(`unknown argument: ${arg}`);
    }
  }
  return { root };
}

const KEY_RE = /^[a-z][a-z0-9_]*$/;
const PLACEHOLDER_RE = /%\{([a-z][a-z0-9_]*)\}/g;
const CJK_RE = /[\u3400-\u9fff\uf900-\ufaff]/;

function parseLocaleFile(file, relPath, errors) {
  const text = fs.readFileSync(file, 'utf8');
  const lines = [];
  const keys = new Map(); // full key -> { value, line }
  const seen = new Set();

  if (text.charCodeAt(0) === 0xfeff) {
    errors.push(`${relPath}:1: UTF-8 BOM is not allowed`);
  }
  if (text.includes('\r')) {
    errors.push(`${relPath}: CRLF/CR line endings are not allowed (use LF)`);
  }
  if (!text.endsWith('\n')) {
    errors.push(`${relPath}:${text.split('\n').length}: missing final newline`);
  }

  const rawLines = text.replace(/\r\n?/g, '\n').split('\n');
  if (rawLines.length > 1 && rawLines[rawLines.length - 1] === '') rawLines.pop();

  const stack = []; // { indent, key, line, children }
  const openPath = () => [...stack.map((s) => s.key)].join('.');

  const finishNode = (node) => {
    if (node.children === 0) {
      errors.push(`${relPath}:${node.line}: empty mapping "${openPathAt(node)}"`);
    }
  };
  const openPathAt = (node) => {
    const idx = stack.lastIndexOf(node);
    const parts = stack.slice(0, idx + 1).map((s) => s.key);
    return parts.join('.');
  };

  rawLines.forEach((line, idx) => {
    const lineNo = idx + 1;
    if (line === '') return; // blank line between top-level sections
    if (line.trim() === '') {
      errors.push(`${relPath}:${lineNo}: whitespace-only line`);
      return;
    }
    if (line.includes('\t')) {
      errors.push(`${relPath}:${lineNo}: tab indentation is not allowed`);
      return;
    }
    if (line !== line.trimEnd()) {
      errors.push(`${relPath}:${lineNo}: trailing whitespace`);
    }
    if (line.trimStart().startsWith('#')) return;

    const indent = line.length - line.trimStart().length;
    if (indent % 2 !== 0) {
      errors.push(`${relPath}:${lineNo}: indentation must be a multiple of 2 spaces`);
      return;
    }
    while (stack.length > 0 && stack[stack.length - 1].indent >= indent) {
      finishNode(stack[stack.length - 1]);
      stack.pop();
    }
    if (indent !== stack.length * 2) {
      errors.push(
        `${relPath}:${lineNo}: unexpected indentation (expected ${stack.length * 2} spaces, got ${indent})`,
      );
      return;
    }
    const rest = line.slice(indent);
    const mapping = rest.match(/^([a-z][a-z0-9_]*):$/);
    const leaf = rest.match(/^([a-z][a-z0-9_]*): "((?:[^"\\]|\\.)*)"$/);
    if (!mapping && !leaf) {
      if (/^[a-z][a-z0-9_]*:\s/.test(rest) && !rest.startsWith('"')) {
        errors.push(`${relPath}:${lineNo}: leaf values must be double-quoted: ${rest}`);
      } else if (/^[A-Za-z0-9_-]+:/.test(rest)) {
        errors.push(`${relPath}:${lineNo}: key must match [a-z][a-z0-9_]*: ${rest}`);
      } else {
        errors.push(`${relPath}:${lineNo}: invalid locale YAML syntax: ${rest}`);
      }
      return;
    }
    const key = (mapping || leaf)[1];
    if (!KEY_RE.test(key)) {
      errors.push(`${relPath}:${lineNo}: invalid key segment "${key}"`);
      return;
    }
    const parent = stack[stack.length - 1];
    const full = parent ? `${openPath()}.${key}` : key;
    if (seen.has(full)) {
      errors.push(`${relPath}:${lineNo}: duplicate key "${full}"`);
      return;
    }
    seen.add(full);
    if (parent) parent.children += 1;

    if (mapping) {
      stack.push({ indent, key, line: lineNo, children: 0 });
      return;
    }
    if (stack.length === 0) {
      errors.push(`${relPath}:${lineNo}: top-level key "${key}" must be a mapping`);
      return;
    }
    let value;
    try {
      value = JSON.parse(`"${leaf[2]}"`);
    } catch {
      errors.push(`${relPath}:${lineNo}: invalid string escape in "${full}"`);
      return;
    }
    if (value.trim() === '') {
      errors.push(`${relPath}:${lineNo}: empty translation for "${full}"`);
    }
    keys.set(full, { value, line: lineNo });
  });
  while (stack.length > 0) {
    finishNode(stack[stack.length - 1]);
    stack.pop();
  }
  return { keys };
}

function placeholders(value) {
  const out = new Set();
  for (const match of value.matchAll(PLACEHOLDER_RE)) out.add(match[1]);
  return out;
}

function setEquals(a, b) {
  if (a.size !== b.size) return false;
  for (const value of a) if (!b.has(value)) return false;
  return true;
}

function collectRustSources(root) {
  const files = [];
  const skipDirs = new Set(['.git', 'target', 'node_modules', 'dist', '.workbuddy', '.qoder', '.agents']);
  const walk = (dir) => {
    let entries;
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) {
        if (!skipDirs.has(entry.name)) walk(full);
      } else if (entry.name.endsWith('.rs')) {
        files.push(full);
      }
    }
  };
  walk(root);
  return files;
}

function analyzeUsage(root, localeKeys) {
  const files = collectRustSources(root);
  const literals = new Set();
  const dynamicPrefixes = new Set();
  const literalTKeys = [];
  for (const file of files) {
    let source;
    try {
      source = fs.readFileSync(file, 'utf8');
    } catch {
      continue;
    }
    for (const match of source.matchAll(/"((?:[^"\\]|\\.)*)"/g)) {
      literals.add(match[1]);
    }
    for (const match of source.matchAll(/format!\(\s*"([^"]*\{[^"]*)"/g)) {
      const lit = match[1];
      const prefix = lit.slice(0, lit.indexOf('{'));
      if (/^[a-z][a-z0-9_.]*[._]$/.test(prefix)) dynamicPrefixes.add(prefix);
    }
    for (const match of source.matchAll(/\b(?:t|t_args)\s*\(\s*"([a-z][a-z0-9_.]*)"\s*/g)) {
      literalTKeys.push({ key: match[1], file: path.relative(root, file).replace(/\\/g, '/') });
    }
  }

  const unused = [];
  for (const key of localeKeys) {
    if (literals.has(key)) continue;
    let dynamic = false;
    for (const prefix of dynamicPrefixes) {
      if (key.startsWith(prefix)) {
        dynamic = true;
        break;
      }
    }
    if (!dynamic) unused.push(key);
  }
  unused.sort();

  const missingRefs = [];
  for (const { key, file } of literalTKeys) {
    if (!localeKeys.has(key)) missingRefs.push(`${file}: t("${key}") is not defined`);
  }
  missingRefs.sort();

  return { unused, missingRefs, sourceCount: files.length };
}

function main() {
  let opts;
  try {
    opts = parseArgs(process.argv.slice(2));
  } catch (err) {
    console.error(`error: ${err.message}`);
    process.exit(2);
  }
  const root = opts.root;
  const localeDir = path.join(root, 'apps', 'gui', 'locales');
  let localeFiles;
  try {
    localeFiles = fs
      .readdirSync(localeDir)
      .filter((name) => name.endsWith('.yaml'))
      .sort();
  } catch (err) {
    console.error(`error: cannot read ${localeDir}: ${err.message}`);
    process.exit(2);
  }
  if (!localeFiles.includes(`${BASE_LOCALE}.yaml`)) {
    console.error(`error: missing base locale ${BASE_LOCALE}.yaml`);
    process.exit(2);
  }
  const errors = [];
  const parsed = new Map();
  for (const name of localeFiles) {
    const rel = `apps/gui/locales/${name}`;
    parsed.set(name.replace(/\.yaml$/, ''), parseLocaleFile(path.join(localeDir, name), rel, errors));
  }

  const base = parsed.get(BASE_LOCALE);
  for (const [locale, data] of parsed) {
    if (locale === BASE_LOCALE) continue;
    const rel = `apps/gui/locales/${locale}.yaml`;
    for (const [key, info] of base.keys) {
      const other = data.keys.get(key);
      if (!other) {
        errors.push(`${rel}: missing translation for "${key}" (from ${BASE_LOCALE}.yaml:${info.line})`);
        continue;
      }
      const basePlaceholders = placeholders(info.value);
      const otherPlaceholders = placeholders(other.value);
      if (!setEquals(basePlaceholders, otherPlaceholders)) {
        errors.push(
          `${rel}:${other.line}: placeholder mismatch for "${key}" ` +
            `(${BASE_LOCALE}: {${[...basePlaceholders].sort().join(', ')}}, ${locale}: {${[...otherPlaceholders].sort().join(', ')}})`,
        );
      }
      if (locale === 'en-US' && CJK_RE.test(other.value)) {
        errors.push(`${rel}:${other.line}: en-US value for "${key}" contains untranslated CJK text`);
      }
    }
    for (const [key, info] of data.keys) {
      if (!base.keys.has(key)) {
        errors.push(`${rel}:${info.line}: extra key "${key}" not present in ${BASE_LOCALE}.yaml`);
      }
    }
  }

  const usage = analyzeUsage(root, new Set(base.keys.keys()));
  if (usage.missingRefs.length > 0) {
    // literal t()/t_args() keys missing from the base locale are errors
    for (const msg of usage.missingRefs) errors.push(msg);
  }

  const counts = [...parsed.entries()].map(([locale, d]) => `${locale}=${d.keys.size}`).join(', ');
  if (usage.unused.length > 0) {
    for (const key of usage.unused) {
      errors.push(`unused locale key "${key}" (not referenced by Rust source)`);
    }
  }
  if (errors.length > 0) {
    console.error(`✖ i18n check failed (${errors.length} error(s))`);
    for (const error of errors) console.error(`  - ${error}`);
    process.exit(1);
  }
  console.log(`✅ i18n check passed (${counts}; scanned ${usage.sourceCount} Rust files)`);
}

main();
