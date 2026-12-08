# Daily Desktop – common rules for every agent (read first)

## Product (Hampus, 2026-12-08)
Daily is a LOCAL macOS desktop app in PURE RUST with a native GPU UI (default: `iced`; the lead may choose `gpui` only if clearly faster). No webview, no Tauri, no Electron, no server, no deploy, no tunnel. The web app (Next.js, ~/repos/daily) is CANCELLED; it is only a design/UX spec (read-only reference, never edit it): overview, mail with AI priority/insight/drafts, week calendar, GitHub PRs/issues, command palette, AI sheet ("Låt AI fixa"). Swedish UI. Do not port server/auth/MCP-for-tenants. Do NOT add anything Hampus did not ask for (no Home Assistant, no multi-tenant, no login).

### Vision (must shape every design decision)
- The app opens LIGHTNING fast: first frame immediately, cached data shown instantly from local SQLite. New data then streams in live in the background; never a blocking spinner. All IO and AI off the UI thread.
- First launch: ONE single button and nothing else: "Connect your local agent". Clicking it hands setup instructions to the user's agent of choice (Grok Bot, Claude Code, Codex, ...): e.g. copy a setup prompt to the clipboard and/or write a setup file (e.g. ~/.daily/SETUP.md) and offer to open the agent. The agent must be able to reach the app through a local interface: a `daily` CLI (`daily setup`, `daily status`, `daily sources ...`) and/or a localhost-only (127.0.0.1 / unix socket) endpoint. The agent then configures the sources itself (Mail, Calendar, gh, claude CLI for AI) and grants the macOS permissions. After that Daily syncs by itself, without the agent.
- No other setup UI, no logins, no API keys, no OAuth. Ever.

## Data sources (all local)
- Calendar: EventKit through objc2 bindings (needs Calendar permission, requested by the app binary).
- Mail: local Mail store (~/Library/Mail/V*/MailData/Envelope Index SQLite, read-only/immutable copy, + .emlx files); AppleScript (osascript) as fallback. Needs Full Disk Access for the launching binary/terminal.
- GitHub: `gh` CLI (already authenticated) – parse `gh ... --json`.
- AI: `claude -p` CLI (logged-in subscription). Always bounded timeouts, JSON output, run async.
- Cache: local SQLite (rusqlite, WAL) in ~/Library/Application Support/Daily/.
Read-only against the user's data by default; no writes to Mail/Calendar/GitHub unless a feature explicitly needs it and Hampus asked for it.

## Rules
- Work ONLY in your own git worktree/branch (see your brief). Never edit other agents' trees or ~/repos/daily*. Keep changes modular (own crate/module; minimal edits to shared files) so merging is easy.
- Gate before you finish a task: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`. Commit often with clear messages. Do NOT git push / merge / rebase, no `gh` writes: the operator merges to main.
- Tests use fixtures/mocks only: never touch the real mailbox/calendar/GitHub in tests; real-data checks only as manual smoke commands (e.g. `cargo run -p mail --example dump`) and print counts/subjects only, never bodies or addresses in logs you keep.
- Secrets: never read/print/log secret files (~/.secrets/**, ~/daily-demo/*password*|*token*|*key*|*secret*, ~/.config/claude, ~/.config/gh, ~/.ssh, ~/.zshenv). Never commit secrets. No Home Assistant token.
- Performance is a feature: avoid allocations on hot paths, virtualised lists, no re-layout storms, release-profile LTO + codegen-units=1 for `release`. Measure cold start (time to first frame) and keep it < 150 ms; report numbers.
- Disk: keep target dirs modest; use a shared CARGO_TARGET_DIR only if your brief says so; delete throwaway outputs.
- macOS permissions: do not try to bypass TCC. If a permission blocks you, write down exactly which permission (Calendar / Full Disk Access / Automation) is needed for which binary and continue with fixtures.
- UI screenshots only if the screen is unlocked; otherwise skip and say so.
- End with a concise summary: what changed, gate result, open issues.

## Theme: CYBERPUNK (Hampus, 2026-12-08 09:52) – supersedes the web app's "Vision UI navy" look and its no-glow rule
- Dark mode only, deep purple base (backgrounds ~#0d0221 / #150734 / surfaces ~#1f0f45), synthwave accents: neon magenta/pink (~#ff2bd6), cyan (~#00f0ff), electric violet (~#8a2bff), a hint of hot orange (~#ff7a1a) for warnings/urgent.
- Subtle neon glow ONLY on focus and active/selected elements and key accents (soft outer glow in the accent colour, low alpha); never on body text or whole cards. Hover = discreet colour/border change ~100 ms. No lift, no scale, no stagger.
- Numbers, times, timestamps, counts and shortcuts use a monospace/techno font (bundle one open-licence mono, e.g. JetBrains Mono or Space Mono; UI text a clean sans, e.g. Inter). Body text must keep strong contrast (WCAG AA at least).
- ALL colours, radii, spacing, font sizes and glow parameters live as design tokens in ONE theme module (`app/src/theme.rs`, or a `theme` crate); no hard-coded colours elsewhere.

## Self-update (Hampus, 2026-12-08 09:56) – part of milestone 1, must exist from the very first build
- Releases: `scripts/release.sh <version>` builds the release, bundles Daily.app (ad-hoc codesign), zips it, writes a SHA256 file (+ detached signature if feasible, e.g. minisign/ed25519 key kept locally, never committed) and prepares assets; the operator publishes them as a GitHub Release on the PUBLIC repo wachtelhund/daily-desktop (`gh release create vX.Y.Z`).
- The app checks for a newer release on launch (after first frame, in the background) and periodically (e.g. every 30 min), over plain HTTPS from the public GitHub Releases API (api.github.com / release asset URLs), with NO auth and no tokens at all (use `gh` only as an optional dev convenience). Compare semver against the build version (Cargo package version).
- Download -> verify SHA256 (and signature if present) -> unpack next to the install -> atomically swap the .app bundle/binary (rename) -> relaunch. Show a small non-blocking "update ready" indicator (cyberpunk style) with a restart action, and auto-restart when idle only if enabled; never block the UI.
- Rollback: keep the previous version; a launch-health marker is written on successful startup; if the new version fails to start (no marker within N seconds / crash loop), the previous version is restored automatically.
- Control surface: `daily update check|install|status|rollback` and in `daily status`.
- Verified end to end on the mini: release v0.0.1, install it, publish v0.0.2, confirm v0.0.1 updates itself to v0.0.2.


## PUBLIC repo rules (Hampus, 2026-12-08 09:57)
- wachtelhund/daily-desktop is PUBLIC on Hampus's personal GitHub. Never commit: tokens/keys/secrets, email addresses, company-internal URLs or names, hostnames, local usernames and absolute paths (use ~ or generic placeholders), personal data or real mail/calendar content in fixtures (fabricate fixtures). No license file unless Hampus asks.
- Do not copy code wholesale from the old private repo wachtelhund/daily; port only what is needed (design tokens, copy strings) and clean it.
- Strict .gitignore: target/, .claude/, BRIEF-*.md, *.sqlite*, *.db, .env*, config/cache dirs, dist/, *.key, *.pem.
- Secret scan (gitleaks over the full history, `gitleaks detect --redact`) runs in `scripts/gate.sh` and before every merge/push; it must be clean.

## Secret protection (Hampus, 2026-12-08 09:57) – three layers
1. A gitleaks pre-commit hook (core.hooksPath, shared by all worktrees) blocks commits with secrets or internal/personal strings. NEVER use --no-verify, never change core.hooksPath. If the hook flags a false positive, fix the content, don't bypass.
2. `scripts/gate.sh` runs `gitleaks detect --redact` over the full history; merges require it clean.
3. GitHub secret scanning + push protection is enabled on the repo.
The app never stores credentials in the repo or in config inside the repo; runtime data lives in ~/Library/Application Support/Daily. If a secret is ever committed, STOP and report to the operator; do not force-push or rewrite history yourself.
