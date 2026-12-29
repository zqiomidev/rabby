#!/usr/bin/env node
// Repository conventions checker (branch naming, commit log, PR description,
// CHANGELOG format). Shared by local development and the PR conventions
// workflow.
//
// Usage:
//   node scripts/dev/check-conventions.mjs --local [--base <git-ref>]
//   node scripts/dev/check-conventions.mjs --pr
//
// `--local` validates the current branch name, commit messages in
// `<base>..HEAD` (default: origin/master, falling back to master) and
// CHANGELOG.md formatting.
// `--pr` reads the GitHub pull_request event JSON from GITHUB_EVENT_PATH and
// validates PR title, description template, head branch name, all PR commits
// and CHANGELOG.md at the PR head (via the GitHub API).

import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import process from "node:process";

const TYPES = ["feat", "fix", "docs", "refactor", "test", "chore", "perf", "merge"];
const BRANCH_TYPES = ["feat", "fix", "docs", "refactor", "test", "chore", "perf"];
const COMMIT_RE = /^([a-z]+)(?:\(([a-z0-9][a-z0-9_-]*)\))?: (.+)$/;
const BRANCH_RE = new RegExp(`^(${BRANCH_TYPES.join("|")})/[a-z0-9][a-z0-9-]*$`);
const CJK_RE = /[\u3400-\u9fff]/;
const PR_SECTIONS = ["变更摘要", "改动文件", "验证结果", "已知限制 / 未完成项", "检查清单"];
const REQUIRED_CHECKED = 5;

const errors = [];
function fail(message) {
  errors.push(message);
}

function validateCommitMessage(message, label) {
  const text = message.replace(/\r\n/g, "\n").trim();
  const firstLine = text.split("\n", 1)[0].trim();
  const match = COMMIT_RE.exec(firstLine);
  if (!match) {
    fail(`${label}: 提交信息需符合 <type>(<scope>): <中文摘要>（scope 可省略），实际为「${firstLine}」`);
    return;
  }
  const [, type, , summary] = match;
  if (!TYPES.includes(type)) {
    fail(`${label}: 不支持的 type「${type}」，允许：${TYPES.join("/")}`);
  }
  if (!summary.trim()) {
    fail(`${label}: 摘要不能为空`);
  } else if (!CJK_RE.test(summary)) {
    fail(`${label}: 摘要必须使用中文，实际为「${summary}」`);
  }
}

function validateBranchName(branch, label = "分支") {
  const name = branch.trim();
  if (!BRANCH_RE.test(name)) {
    fail(`${label}命名「${name}」不符合 <type>/<kebab-case>（type 仅允许 ${BRANCH_TYPES.join("/")}，小写英文/数字/连字符）`);
  }
}

function validateChangelog(content, label = "CHANGELOG.md") {
  const lines = content.replace(/\r\n/g, "\n").split("\n");
  const firstLine = lines.find((line) => line.trim().length > 0)?.trim() ?? "";
  if (firstLine !== "# Changelog") {
    fail(`${label}: 首行必须为「# Changelog」`);
  }
  let previousDate = null;
  let currentDate = null;
  let inFence = false;
  let headingCount = 0;
  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    if (line.trim().startsWith("```")) {
      inFence = !inFence;
      continue;
    }
    if (inFence) continue;
    if (line.startsWith("### ")) {
      headingCount += 1;
      const match = /^### (\d{4}-\d{2}-\d{2})（.+）$/.exec(line);
      if (!match) {
        fail(`${label}:${i + 1}: 版本段落标题必须为「### YYYY-MM-DD（中文摘要）」`);
        continue;
      }
      const date = match[1];
      if (previousDate !== null && date > previousDate) {
        fail(`${label}:${i + 1}: 日期 ${date} 晚于上一条 ${previousDate}，CHANGELOG 必须按日期倒序排列`);
      }
      previousDate = date;
      currentDate = date;
    } else if (/^- /.test(line)) {
      const bold = /^- \*\*[^*]+\*\*(?:（[^）]*）)?：/.test(line);
      const modern = currentDate === null || currentDate >= "2026-12-29";
      if (modern && !bold) {
        fail(`${label}:${i + 1}: 顶层条目必须使用「- **中文主题**：内容」或「- **中文主题**（补充）：内容」格式`);
      }
      if (!CJK_RE.test(line)) {
        fail(`${label}:${i + 1}: 顶层条目内容必须使用中文`);
      }
    }
  }
  if (headingCount === 0) {
    fail(`${label}: 至少需要一个「### YYYY-MM-DD（中文摘要）」版本段落`);
  }
}

function validatePrDescription(body) {
  const text = (body ?? "").replace(/\r\n/g, "\n");
  const headings = [];
  const lines = text.split("\n");
  for (let i = 0; i < lines.length; i += 1) {
    const match = /^##\s+(.+?)\s*$/.exec(lines[i]);
    if (match) headings.push({ title: match[1], index: i });
  }
  for (const required of PR_SECTIONS) {
    if (!headings.some((heading) => heading.title === required)) {
      fail(`PR 描述缺少必需章节「## ${required}」（请使用 .github/pull_request_template.md）`);
    }
  }
  for (let h = 0; h < headings.length; h += 1) {
    const heading = headings[h];
    if (!["变更摘要", "改动文件", "验证结果", "已知限制 / 未完成项"].includes(heading.title)) continue;
    const end = h + 1 < headings.length ? headings[h + 1].index : lines.length;
    const sectionText = lines
      .slice(heading.index + 1, end)
      .join("\n")
      .replace(/<!--[\s\S]*?-->/g, "")
      .replace(/\s+/g, " ")
      .trim();
    if (!sectionText) {
      fail(`PR 描述章节「## ${heading.title}」不能为空`);
    }
  }
  const checklistStart = lines.findIndex((line) => /^##\s+检查清单\s*$/.test(line));
  if (checklistStart >= 0) {
    const checklist = lines.slice(checklistStart + 1).join("\n");
    const unchecked = checklist.match(/^- \[ \]/gm) ?? [];
    const checked = checklist.match(/^- \[[xX]\]/gm) ?? [];
    if (unchecked.length > 0) {
      fail(`PR 检查清单仍有 ${unchecked.length} 项未勾选`);
    }
    if (checked.length < REQUIRED_CHECKED) {
      fail(`PR 检查清单需要至少 ${REQUIRED_CHECKED} 项已勾选，当前 ${checked.length} 项`);
    }
  }
}

function validatePrTitle(title) {
  const text = (title ?? "").trim();
  const match = COMMIT_RE.exec(text);
  if (!match) {
    fail(`PR 标题需符合 <type>(<scope>): <中文摘要>（scope 可省略），实际为「${text}」`);
    return;
  }
  const [, type, , summary] = match;
  if (!TYPES.includes(type)) {
    fail(`PR 标题不支持的 type「${type}」，允许：${TYPES.join("/")}`);
  }
  if (!CJK_RE.test(summary)) {
    fail(`PR 标题摘要必须使用中文，实际为「${summary}」`);
  }
}

function git(args, options = {}) {
  return execFileSync("git", args, { encoding: "utf8", ...options });
}

function checkLocal(baseArg) {
  let branch = "";
  try {
    branch = git(["rev-parse", "--abbrev-ref", "HEAD"]).trim();
  } catch {
    fail("无法读取当前分支（请在 git 仓库中运行）");
    return;
  }
  if (branch === "HEAD") {
    fail("当前处于 detached HEAD，无法校验分支名");
  } else {
    validateBranchName(branch);
  }

  let base = baseArg;
  if (!base) {
    try {
      git(["rev-parse", "--verify", "origin/master"], { stdio: "ignore" });
      base = "origin/master";
    } catch {
      try {
        git(["rev-parse", "--verify", "master"], { stdio: "ignore" });
        base = "master";
      } catch {
        base = null;
      }
    }
  }
  if (base) {
    try {
      const mergeBase = git(["merge-base", base, "HEAD"]).trim();
      const log = git(["log", "--format=%H%x00%P%x00%B%x01", `${mergeBase}..HEAD`]);
      const records = log.split("\x01").map((entry) => entry.replace(/^\n+/, "")).filter(Boolean);
      if (records.length === 0) {
        fail(`相对 ${base} 没有任何提交，无法校验提交信息`);
      }
      for (const record of records) {
        const [hash, parents, ...rest] = record.split("\x00");
        const message = rest.join("\x00");
        const parentCount = parents.trim() ? parents.trim().split(/\s+/).length : 0;
        if (parentCount > 1) {
          fail(`${hash.slice(0, 7)}: 禁止 merge commit，请使用 rebase/cherry-pick 保持线性历史`);
        }
        validateCommitMessage(message, `提交 ${hash.slice(0, 7)}`);
      }
    } catch (err) {
      fail(`读取提交历史失败：${err.message ?? err}`);
    }
  }

  try {
    validateChangelog(readFileSync("CHANGELOG.md", "utf8"));
  } catch (err) {
    fail(`读取 CHANGELOG.md 失败：${err.message ?? err}`);
  }
}

async function githubGet(path, token) {
  const response = await fetch(`https://api.github.com${path}`, {
    headers: {
      Accept: "application/vnd.github+json",
      Authorization: `Bearer ${token}`,
      "X-GitHub-Api-Version": "2022-11-28",
      "User-Agent": "rabby-conventions-check",
    },
  });
  if (!response.ok) {
    const body = await response.text();
    throw new Error(`GitHub API ${path} 返回 ${response.status}: ${body.slice(0, 300)}`);
  }
  return response.json();
}

async function checkPr() {
  const eventPath = process.env.GITHUB_EVENT_PATH;
  const token = process.env.GITHUB_TOKEN;
  if (!eventPath) {
    fail("缺少 GITHUB_EVENT_PATH（--pr 仅用于 GitHub Actions pull_request_target）");
    return;
  }
  if (!token) {
    fail("缺少 GITHUB_TOKEN");
    return;
  }
  const event = JSON.parse(readFileSync(eventPath, "utf8"));
  const pr = event.pull_request;
  const repo = event.repository;
  if (!pr || !repo) {
    fail("事件载荷缺少 pull_request/repository 字段");
    return;
  }
  validatePrTitle(pr.title);
  validateBranchName(pr.head?.ref ?? "", "PR 源分支");
  validatePrDescription(pr.body ?? "");

  const fullName = repo.full_name;
  const commits = [];
  for (let page = 1; page <= 25; page += 1) {
    const batch = await githubGet(`/repos/${fullName}/pulls/${pr.number}/commits?per_page=100&page=${page}`, token);
    commits.push(...batch);
    if (batch.length < 100) break;
  }
  if (commits.length === 0) {
    fail("PR 没有任何提交");
  }
  for (const commit of commits) {
    const parents = commit.parents ?? [];
    if (parents.length > 1) {
      fail(`${commit.sha.slice(0, 7)}: 禁止 merge commit，请使用 rebase/squash 保持线性历史`);
    }
    validateCommitMessage(commit.commit?.message ?? "", `提交 ${commit.sha.slice(0, 7)}`);
  }

  const headSha = pr.head?.sha;
  if (headSha) {
    try {
      const file = await githubGet(`/repos/${fullName}/contents/CHANGELOG.md?ref=${headSha}`, token);
      const content = Buffer.from(file.content ?? "", "base64").toString("utf8");
      validateChangelog(content, "CHANGELOG.md(PR head)");
    } catch (err) {
      fail(`读取 PR head 的 CHANGELOG.md 失败：${err.message ?? err}`);
    }
  }
}

const args = process.argv.slice(2);
const mode = args.includes("--pr") ? "pr" : args.includes("--local") ? "local" : null;
if (!mode) {
  console.error("usage: node scripts/dev/check-conventions.mjs --local [--base <ref>] | --pr");
  process.exit(2);
}
if (mode === "local") {
  const baseIndex = args.indexOf("--base");
  const baseArg = baseIndex >= 0 ? args[baseIndex + 1] : undefined;
  checkLocal(baseArg);
} else {
  await checkPr();
}

if (errors.length > 0) {
  console.error(`❌ 规范校验失败（${errors.length} 项）：`);
  for (const message of errors) console.error(`- ${message}`);
  process.exit(1);
}
console.log(mode === "pr" ? "✅ PR 规范校验通过" : "✅ 本地规范校验通过");
