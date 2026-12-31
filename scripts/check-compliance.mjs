import { existsSync, readdirSync, readFileSync } from "node:fs";
import { extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(fileURLToPath(new URL("..", import.meta.url)));

const errors = [];
function fail(rule, detail) {
  errors.push(`[${rule}] ${detail}`);
}

function readText(relPath) {
  return readFileSync(join(root, relPath), "utf8").replace(/\r\n/g, "\n");
}

function walkFiles(relDir, extensions) {
  const base = join(root, relDir);
  if (!existsSync(base)) return [];
  const out = [];
  for (const entry of readdirSync(base, { withFileTypes: true })) {
    const rel = `${relDir}/${entry.name}`;
    if (entry.isDirectory()) {
      if (["node_modules", "target", "dist", ".git"].includes(entry.name)) continue;
      out.push(...walkFiles(rel, extensions));
    } else if (!extensions || extensions.has(extname(entry.name))) {
      out.push(rel);
    }
  }
  return out;
}

function stripCommentsAndTests(rsSource) {
  if (/^\s*#!\[cfg\(test\)\]/m.test(rsSource)) {
    return "";
  }
  const testIdx = rsSource.indexOf("#[cfg(test)]");
  return testIdx === -1 ? rsSource : rsSource.slice(0, testIdx);
}

// 1. Official Antigravity compliance: forbid direct outbound HTTP client & OAuth crates in Rust
//    (except reqwest in src-tauri/Cargo.toml scoped strictly to src-tauri/src/update/ GitHub self-update).
{
  const cargoToml = readText("src-tauri/Cargo.toml");
  const pkgNameMatch = cargoToml.match(/^\s*name\s*=\s*"([^"]+)"/m);
  const crateName = pkgNameMatch ? pkgNameMatch[1] : null;
  if (!crateName) {
    fail("no-rust-http-client", "Unable to read [package].name from src-tauri/Cargo.toml");
  }
  const bannedCrates = [
    "ureq",
    "hyper",
    "hyper-util",
    "hyper-tls",
    "surf",
    "isahc",
    "awc",
    "attohttpc",
    "minreq",
    "oauth2",
    "curl",
  ];
  for (const crate of bannedCrates) {
    const re = new RegExp(`^\\s*${crate}\\s*=`, "m");
    if (re.test(cargoToml)) {
      fail("no-rust-http-client", `src-tauri/Cargo.toml declares banned outbound HTTP/OAuth crate "${crate}"`);
    }
  }
  if (crateName) {
    const cargoLock = readText("src-tauri/Cargo.lock");
    const escapedName = crateName.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const selfPkgMatch = cargoLock.match(
      new RegExp(`\\[\\[package\\]\\]\\nname = "${escapedName}"[\\s\\S]*?(?=\\n\\[\\[package\\]\\]|$)`)
    );
    if (!selfPkgMatch) {
      fail("no-rust-http-client", `src-tauri/Cargo.lock is missing package block for "${crateName}"`);
    } else {
      const selfPkgBlock = selfPkgMatch[0];
      for (const crate of bannedCrates) {
        if (new RegExp(`"${crate}(?:\\s|")`).test(selfPkgBlock)) {
          fail("no-rust-http-client", `src-tauri/Cargo.lock links ${crateName} directly to banned crate "${crate}"`);
        }
      }
    }
  }
}

// 2. Forbid outbound HTTP/telemetry/analytics packages in package.json.
{
  const pkg = JSON.parse(readText("package.json"));
  const allDeps = {
    ...(pkg.dependencies ?? {}),
    ...(pkg.devDependencies ?? {}),
  };
  const bannedNpm = [
    "axios",
    "got",
    "undici",
    "node-fetch",
    "cross-fetch",
    "superagent",
    "posthog-js",
    "@sentry/browser",
    "@sentry/react",
    "mixpanel-browser",
    "@vercel/analytics",
    "plausible-tracker",
  ];
  for (const dep of bannedNpm) {
    if (dep in allDeps) {
      fail("no-frontend-http-or-telemetry", `package.json includes banned dependency "${dep}"`);
    }
  }
}

// 3. Enforce strict CSP in tauri.conf.json (zero external network origins).
{
  const tauriConf = JSON.parse(readText("src-tauri/tauri.conf.json"));
  const csp = tauriConf?.app?.security?.csp;
  if (typeof csp !== "string" || !csp.includes("default-src 'self'")) {
    fail("strict-csp", "src-tauri/tauri.conf.json must set app.security.csp with default-src 'self'");
  } else if (/(?:https?:\/\/|\s\*|connect-src\s+[^;]*https?:)/i.test(csp.replace(/\bhttp:\/\/ipc\.localhost(?=$|[\s;])/gi, ""))) {
    fail("strict-csp", `src-tauri/tauri.conf.json CSP permits external origins: ${csp}`);
  }
}

// 4. Scan Rust source files for protocol spoofing, direct Google APIs, proxy daemons,
//    unauthorized subprocess execution, polling timers, and unsafe bare fs::write.
const rustSrcFiles = walkFiles("src-tauri/src", new Set([".rs"]));
const forbiddenBackendPatterns = [
  ["no-rust-http-client", /\b(?:ureq|surf|isahc|attohttpc|minreq|oauth2)::/],
  ["no-direct-google-api", /cloudcode-pa\.googleapis\.com/i],
  ["no-direct-google-api", /oauth2\.googleapis\.com/i],
  ["no-direct-google-api", /googleapis\.com\/(?:oauth2|v\d)/i],
  ["no-binary-patching", /\bapp\.asar\b/i],
  ["no-model-relay", /\/v1\/(?:chat\/completions|messages|responses)\b/i],
  ["no-proxy-daemon", /\b(?:mihomo|clash-meta|clash\.exe)\b/i],
  ["no-background-polling", /\btokio::time::interval(?:_at)?\b/],
  ["no-bare-fs-write", /\bfs::write\s*\(/],
];

const allowedUpdaterCommands = new Set([
  "\"codesign\"",
  "\"tar\"",
  "\"hdiutil\"",
  "\"ditto\"",
  "\"xattr\"",
  "\"plutil\"",
  "\"/bin/sh\"",
  "\"powershell.exe\"",
  "\"rundll32.exe\"",
  "\"msiexec.exe\"",
  "installer",
]);

let totalManualProbeCalls = 0;

for (const file of rustSrcFiles) {
  const prod = stripCommentsAndTests(readText(file));
  const inSelfUpdater = file.startsWith("src-tauri/src/update/");

  if (!inSelfUpdater && /\breqwest::/.test(prod)) {
    fail("no-rust-http-client", `${file} uses reqwest outside src-tauri/src/update/`);
  }

  for (const [rule, pattern] of forbiddenBackendPatterns) {
    if (pattern.test(prod)) {
      fail(rule, `${file} matches forbidden pattern ${pattern}`);
    }
  }

  // Only agy_runner.rs (for agy), commands.rs (browser open), and update/ (bundle install & verify tools) may spawn subprocesses.
  for (const match of prod.matchAll(/Command::new\s*\(([^)]+)\)/g)) {
    const arg = match[1].trim();
    const allowedAgy =
      file === "src-tauri/src/agy_runner.rs" &&
      /(?:binary_path|agy_binary_path)/.test(arg);
    const allowedBrowserOpener =
      file === "src-tauri/src/commands.rs" &&
      (arg === "\"open\"" || arg === "\"rundll32.exe\"");
    const allowedUpdaterTool =
      inSelfUpdater && allowedUpdaterCommands.has(arg);
    if (!allowedAgy && !allowedBrowserOpener && !allowedUpdaterTool) {
      fail("restricted-subprocess", `${file} spawns disallowed Command::new(${arg})`);
    }
  }

  // Manual probe must only be called from AppService::probe_account_manual inside services.
  if (file !== "src-tauri/src/agy_runner.rs") {
    const probeCalls = [...prod.matchAll(/\bexecute_manual_probe_for_account\s*\(/g)];
    const inServices =
      file === "src-tauri/src/services.rs" || file.startsWith("src-tauri/src/services/");
    if (probeCalls.length > 0 && !inServices) {
      fail("manual-probe-only", `${file} calls execute_manual_probe_for_account outside services`);
    }
    totalManualProbeCalls += probeCalls.length;
  }

  // Only loopback/documentation sockets are allowed for outbound connect (no external network clients).
  for (const match of prod.matchAll(/(?:TcpStream|UdpSocket)::(?:connect|connect_timeout)\s*\(([^)]+)\)/g)) {
    const arg = match[1].trim();
    const allowedSingleInstance = file === "src-tauri/src/window_state.rs";
    const allowedLanDetect = file === "src-tauri/src/web_server.rs" && arg.includes("192.0.2.1");
    if (!allowedSingleInstance && !allowedLanDetect) {
      fail("no-outbound-socket", `${file} opens outbound socket connect(${arg})`);
    }
  }
}

if (totalManualProbeCalls !== 1) {
  fail(
    "manual-probe-only",
    `services layer has ${totalManualProbeCalls} call(s) to execute_manual_probe_for_account (expected exactly 1)`
  );
}

// 5. Enforce desktop chrome & single-instance lock wiring in src-tauri/src/lib.rs.
{
  const libRs = readText("src-tauri/src/lib.rs");
  if (!libRs.includes("acquire_single_desktop_instance")) {
    fail("desktop-chrome", "src-tauri/src/lib.rs must acquire single-instance desktop lock");
  }
  if (!libRs.includes("macos_window::configure_window")) {
    fail("desktop-chrome", "src-tauri/src/lib.rs must call macos_window::configure_window on init");
  }
  if (!libRs.includes("macos_window::refresh_window_chrome")) {
    fail("desktop-chrome", "src-tauri/src/lib.rs must call macos_window::refresh_window_chrome on resize");
  }
  const macosRs = readText("src-tauri/src/macos_window.rs");
  if (!macosRs.includes("strip_titlebar_overlays") || !macosRs.includes("NSWindowToolbarStyle::Unified")) {
    fail("desktop-chrome", "src-tauri/src/macos_window.rs must preserve Unified NSToolbar and strip_titlebar_overlays");
  }
}

// 6. Enforce test isolation & Unix import guards:
//    - Rust integration tests must never touch real ~/.t3 or ~/.gemini.
//    - Top-level `use std::os::unix` imports must be gated with #[cfg(unix)] or #![cfg(unix)].
for (const file of [...rustSrcFiles, ...walkFiles("src-tauri/tests", new Set([".rs"]))]) {
  const src = readText(file);
  const lines = src.split("\n");
  const hasFileUnixCfg = lines.slice(0, 5).some((line) => /^\s*#!\[cfg\(unix\)\]/.test(line));
  if (!hasFileUnixCfg) {
    for (let i = 0; i < lines.length; i++) {
      if (/^use\s+std::os::unix\b/.test(lines[i])) {
        let prev = i - 1;
        while (prev >= 0 && lines[prev].trim() === "") prev--;
        if (prev < 0 || !/^\s*#\[cfg\(unix\)\]/.test(lines[prev])) {
          fail(
            "cross-platform-unix-imports",
            `${file}:${i + 1} has unguarded top-level "use std::os::unix" without #[cfg(unix)]`
          );
        }
      }
    }
  }
}

for (const file of walkFiles("src-tauri/tests", new Set([".rs"]))) {
  const src = readText(file);
  for (const pattern of [
    /\bAppService::new\s*\(\s*None\s*\)/,
    /\bdefault_data_dir\s*\(/,
    /\bdefault_t3_dir\s*\(/,
    /\bdirs::home_dir\s*\(/,
  ]) {
    if (pattern.test(src)) {
      fail("test-isolation", `${file} matches ${pattern} (tests must use temp fixtures, never real user dirs)`);
    }
  }
}

// 6b. Enforce email-first account identity in dashboard card/table views (never render account.alias).
{
  const accountViewFiles = walkFiles("src/client/components", new Set([".ts", ".tsx"]))
    .filter((file) => /AccountCard/i.test(file));
  if (accountViewFiles.length === 0) {
    fail("email-first-identity", "No AccountCard component found under src/client/components");
  }
  for (const file of accountViewFiles) {
    if (/\baccount\.alias\b/.test(readText(file))) {
      fail("email-first-identity", `${file} must identify accounts by email, not account.alias`);
    }
  }
}

// 7. Scan frontend source, HTML, CSS, and public assets for external CDN/network traffic,
//    forbidden API endpoints, background quota polling, and duplicate drag-region double-click handlers.
const frontendFiles = [
  "index.html",
  ...walkFiles("public", new Set([".html", ".js", ".webmanifest"])),
  ...walkFiles("src", new Set([".ts", ".tsx", ".js", ".jsx", ".css"])),
];

const forbiddenFrontendPatterns = [
  ["no-external-cdn", /<(?:script|link)\b[^>]+(?:src|href)=["']https?:\/\//i],
  ["no-external-cdn", /@import\s+(?:url\()?["']https?:\/\//i],
  ["no-external-cdn", /\burl\(\s*["']?https?:\/\//i],
  ["no-external-cdn", /(?:fonts\.googleapis\.com|unpkg\.com|cdn\.jsdelivr\.net|cdnjs\.cloudflare\.com)/i],
  ["no-external-fetch", /\bfetch\s*\(\s*["'`]https?:\/\//i],
  ["no-direct-google-api", /(?:cloudcode-pa|oauth2)\.googleapis\.com/i],
  ["no-proxy-daemon", /\b(?:mihomo|clash-meta|clash\.exe)\b/i],
  ["no-duplicate-maximize", /onDoubleClick\s*=/],
];

for (const file of frontendFiles) {
  const src = readText(file);
  for (const [rule, pattern] of forbiddenFrontendPatterns) {
    if (pattern.test(src)) {
      fail(rule, `${file} matches forbidden pattern ${pattern}`);
    }
  }

  // Any setInterval in frontend may only update UI clock state, or schedule GitHub release self-update checks in updater.ts.
  for (const match of src.matchAll(/\bsetInterval\s*\(([\s\S]{0,200})\)/g)) {
    const snippet = match[1];
    const allowedSelfUpdater =
      file === "src/client/lib/updater.ts" &&
      !/\b(?:quota|probe|refresh|accounts|agy)\b/i.test(snippet);
    if (!allowedSelfUpdater && /(?:refresh|quota|probe|fetch|invoke)/i.test(snippet)) {
      fail("no-background-polling", `${file} schedules periodic polling inside setInterval: ${snippet.trim()}`);
    }
  }
}

// 8. Verify .gitignore keeps local data, credentials, and backups out of VCS.
{
  const gitignore = readText(".gitignore");
  for (const required of ["pool.json", "settings.json", "sessions.json", "*.json.bak-", "sandboxes/"]) {
    if (!gitignore.includes(required)) {
      fail("gitignore-secrets", `.gitignore must ignore "${required}"`);
    }
  }
}

// 9. Verify local public assets referenced by index.html and manifest.webmanifest exist.
{
  const indexHtml = readText("index.html");
  for (const match of indexHtml.matchAll(/<link\b[^>]+href=["'](\/[^"']+)["']/gi)) {
    const assetRel = match[1].slice(1);
    if (!existsSync(join(root, "public", assetRel))) {
      fail("public-assets", `index.html references missing public asset "/${assetRel}"`);
    }
  }
  const manifest = JSON.parse(readText("public/manifest.webmanifest"));
  for (const icon of manifest.icons ?? []) {
    if (typeof icon?.src === "string" && icon.src.startsWith("/")) {
      const assetRel = icon.src.slice(1);
      if (!existsSync(join(root, "public", assetRel))) {
        fail("public-assets", `public/manifest.webmanifest references missing icon "${icon.src}"`);
      }
    }
  }
}

if (errors.length > 0) {
  console.error(`Compliance check failed (${errors.length} violation(s)):`);
  for (const err of errors) {
    console.error(`  - ${err}`);
  }
  process.exitCode = 1;
} else {
  console.log(`Compliance check passed (${rustSrcFiles.length} Rust modules, ${frontendFiles.length} frontend files).`);
}
