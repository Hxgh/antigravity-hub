import { execFileSync } from "node:child_process";
import { lstatSync, readdirSync, readFileSync, readlinkSync } from "node:fs";
import { basename, extname, join, resolve } from "node:path";

const binaryExtensions = new Set([".png", ".ico", ".icns"]);
const allowedSymlinks = new Map([["CLAUDE.md", "AGENTS.md"]]);
const localFiles = /^(?:\.env(?:\..*)?|pool\.json|settings\.json|client-settings\.json|sessions\.json|window-state\.json|desktop-instance\.port|antigravity-.*\.json|.*\.json\.bak-.*|.*\.(?:pem|key|p12|pfx|sqlite3?|db|log)|.*(?:token|credentials|secret).*)$/i;
const sensitiveAuthJson = /auth.*\.json$/i;
const safeJsonHint = /(?:example|fixture|schema)/i;
const localDirectories = /(?:^|\/)(?:\.git|\.gemini|\.t3|\.t3-antigravity-manager|node_modules|dist|target|data|pool|accounts|sandboxes|backups|caches|logs)(?:\/|$)/i;
const email = /[\w.+-]+@([a-z0-9-]+(?:\.[a-z0-9-]+)*\.[a-z]{2,63})(?![\w.-])/gi;
const secretPatterns = [
  ["私钥", /-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY-----/g],
  ["GitHub 凭据", /\b(?:gh[pousr]_[a-z0-9]{30,}|github_pat_[a-z0-9_]{30,})\b/gi],
  ["Google 凭据", /(?:\bya29\.[a-z0-9_.-]{20,}|\bAIza[a-z0-9_-]{35}\b|\b1\/\/[a-z0-9_-]{25,}|\bGOCSPX-[a-z0-9_-]{20,})/gi],
  ["Hub 凭据", /\b(?:ah_[a-f0-9]{24}|ahd_[a-f0-9]{32,64}|st_[a-f0-9]{32})\b/gi],
  ["代理认证信息", /\b(?:https?|socks5h?):\/\/[a-z0-9%._~-]+:[a-z0-9%._~-]+@([a-z0-9.-]+)/gi],
  ["T3 本机配置哈希", /\bproviders\/antigravity\/[a-f0-9]{64}\b/gi],
  ["用户目录", /(?:\/(?:Users|home)\/|[a-z]:\\Users\\)[a-z0-9_.-]+/gi],
  ["内网 IP", /(?<![0-9.])(?:10|172\.(?:1[6-9]|2\d|3[01])|192\.168)(?:\.\d{1,3}){3}(?![0-9.])/g],
];

const args = process.argv.slice(2);
const scanTree = args.length === 2 && args[0] === "--tree";
if (args.length && !scanTree) {
  console.error("Usage: node scripts/check-public.mjs [--tree <source-directory>]");
  process.exit(2);
}

const root = scanTree
  ? resolve(args[1])
  : execFileSync("git", ["rev-parse", "--show-toplevel"], { encoding: "utf8" }).trim();

function listTree(directory = "") {
  return readdirSync(join(root, directory), { withFileTypes: true }).flatMap((entry) => {
    const path = directory ? directory + "/" + entry.name : entry.name;
    if (localDirectories.test(path) || !entry.isDirectory()) return [path];
    return listTree(path);
  });
}

function reservedDomain(domain) {
  return /^(?:localhost|unknown\.local|127\.0\.0\.1|(?:[\w-]+\.)*example\.(?:com|net|org)|(?:[\w-]+\.)*(?:test|invalid|example))$/i.test(domain);
}

function reportMatches(source, report, path = "") {
  const isLockfile = /(?:^|\/)(?:Cargo\.lock|pnpm-lock\.yaml)$/.test(path);
  for (const match of source.matchAll(email)) {
    if (!reservedDomain(match[1]) && !/^\d+x\d+@[123]x\.png$/i.test(match[0])) {
      report("非占位邮箱", match.index);
    }
  }
  for (const [kind, pattern] of secretPatterns) {
    if (kind === "内网 IP" && isLockfile) continue;
    for (const match of source.matchAll(pattern)) {
      if (kind === "Google 凭据" && /^(?:1\/\/0example|ya29\.example)[-_][a-z0-9_-]+$/i.test(match[0])) continue;
      if (kind === "代理认证信息" && reservedDomain(match[1])) continue;
      report(kind, match.index);
    }
  }
}

const paths = scanTree
  ? listTree()
  : execFileSync("git", ["ls-files", "-z", "--cached", "--others", "--exclude-standard"], { cwd: root, encoding: "utf8" })
      .split("\0").filter(Boolean);

let findings = 0;
for (const path of new Set(paths)) {
  const location = join(root, path);
  const stat = lstatSync(location, { throwIfNoEntry: false });
  if (!stat) continue; // Tracked deletion in the working tree.

  if (stat.isSymbolicLink() && allowedSymlinks.get(path) === readlinkSync(location)) {
    continue;
  }

  let sensitiveName = false;
  reportMatches(path, () => { sensitiveName = true; });
  const baseName = basename(path);
  const isSensitiveAuthJson = sensitiveAuthJson.test(baseName) && !safeJsonHint.test(baseName);
  if (
    sensitiveName ||
    localDirectories.test(path) ||
    localFiles.test(baseName) ||
    isSensitiveAuthJson ||
    !stat.isFile()
  ) {
    console.error("发布范围含本机数据路径、个人信息或非普通文件（已隐藏路径）。");
    findings++;
    continue;
  }

  if (binaryExtensions.has(extname(path))) continue;
  const bytes = readFileSync(location);
  if (bytes.includes(0)) {
    console.error(path + " 含未审核的二进制内容。");
    findings++;
    continue;
  }
  const source = bytes.toString("utf8");
  reportMatches(source, (kind, offset) => {
    const line = source.slice(0, offset).split("\n").length;
    console.error(path + ":" + line + " " + kind + "（已隐藏匹配内容）");
    findings++;
  }, path);
}

if (findings) {
  console.error("隐私检查发现 " + findings + " 个匹配，请人工核对。");
  process.exitCode = 1;
} else {
  console.log("隐私检查通过（" + new Set(paths).size + " 个路径）。");
}
