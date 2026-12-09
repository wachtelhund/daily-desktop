# Daily Desktop – common rules for every agent (read first)

## Product (Hampus, 2026-12-08)
Daily is a LOCAL macOS desktop app in PURE RUST with a native GPU UI (default: `iced`; the lead may choose `gpui` only if clearly faster). No webview, no Tauri, no Electron, no server, no deploy, no tunnel. The web app (Next.js, ~/repos/daily) is CANCELLED; it is only a design/UX spec (read-only reference, never edit it): overview, mail with AI priority/insight/drafts, week calendar, GitHub PRs/issues, command palette, AI sheet ("Let AI fix it"). English UI (see Language below). Do not port server/auth/MCP-for-tenants. Do NOT add anything Hampus did not ask for (no Home Assistant, no multi-tenant, no login).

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

## Theme: calm (v0.5.2, Hampus 2026-12-09) – SUPERSEDES every theme, glow and motion-effect rule below
- Premium, restrained tool feel (Linear, Things, Raycast). Neutral greys + ONE accent (violet `color::ACCENT`); state colours (`OK`, `URGENT`) only as small text/pill tints. Tokens in `crates/app/src/theme.rs` only.
- No shadows, glows or gradients anywhere, for any status. Nothing grows, shrinks, lifts or moves on hover or press: hover = a small lightness step and/or a lighter neutral border (120 ms ease, instant under Reduce motion); press = a tint. Plain ease-out, no overshoot.
- One radius scale 4/6/8 (`ROUND` for circles only), three type sizes (12/14/24; hierarchy by weight and colour), 4 px spacing scale, no decorative glyphs or icons. Primary button: solid accent.
- Enforced by `scripts/check-calm.sh` (run by `scripts/gate.sh`; `--self-test` too) and the theme unit tests: it fails on any shadow literal, gradient, removed hover knob, transform/lift/glow in `ui/press.rs`, scale/translate/shadow in Hovered/Pressed style code, and box-shadow/transform in CSS :hover/:active rules. Details: ARCHITECTURE.md, "Theme: calm".

## Theme: calm dark (v0.5.1, Hampus 16:17) – superseded by v0.5.2 above
- No glow: no box shadows, no neon or gradient borders on cards, badges, pills, chips or buttons. Flat surfaces, 1 px hairline borders, restrained accents (state colours tint borders/fills at low alpha only; tokens `theme::tone`, `theme::stroke`). The only lit accents: the selected nav item's bar and the focus ring.
- Motion stays (owner daily-ui3, v0.5.1): 150-300 ms ease-out springs, shared motion tokens, reduce motion honoured.

## Theme: CYBERPUNK (Hampus, 2026-12-08 09:52) – palette still current; its glow rules are superseded by v0.5.1 above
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

## v0.2.0 REDESIGN + provider architecture (Hampus, 2026-12-08 11:33-11:36) – TOP PRIORITY, overrides older UI notes
Hampus: the current UI "looks like crap" (plain centered text list, no hierarchy, no glow). Build a PREMIUM cyberpunk/synthwave desktop app. Think Linear/Raycast polish with a synthwave skin.

### Language: ENGLISH ONLY
ALL text is English, no Swedish anywhere: UI labels, setup/first-run screen, CLI output (`daily status`, errors, hints), notifications, SETUP.md/setup prompts, AI prompts and AI outputs (instruct `claude -p` to ALWAYS answer in English), dates and numbers (English locale: e.g. "Tue 8 Dec", 24 h time is fine, `.` decimals, `,` thousands), release notes, README, code comments. The AI must still understand and summarise Swedish emails, but outputs English. Add a check: `scripts/gate.sh` runs `scripts/check-english.sh`, which greps source/docs for the Swedish letters a-ring, a-umlaut and o-umlaut and for common Swedish UI words, and fails. The only allowed Swedish is minimal test input that proves the AI or the mail parser handles Swedish mail; each such line carries the marker `english-check: allow-swedish-fixture`.

### Visual spec
- Palette (tokens in the one theme module): near-black purple base (~#0a0414 / #100620), panels (~#170a2e / #1d0f3a), subtle gradient borders (violet->magenta->cyan at low alpha), text (#f2eaff primary, #b9a8d9 secondary), neon magenta #ff2bd6, cyan #00f0ff, electric violet #8a2bff, hot orange #ff7a1a only for urgent/errors. Glow ONLY on focus, active/selected, status dots, key numbers/CTAs (soft, low alpha, in the accent colour); never on body text or whole cards.
- Typography: Inter-like UI font (bundled Inter), JetBrains Mono for ALL numbers, times, dates, counters, shortcuts. Clear hierarchy: large page titles (28-32 px), section headings, 13-14 px body, small caps labels. Strong 8 px grid, generous spacing (16/24/32), rounded cards (12-16 px radius).
- Real app shell: left sidebar (logo, Overview, Mail, Calendar, GitHub, AI; source status dots with glow; update pill; Cmd+K hint) + top bar (page title, search/palette trigger, sync indicator). Smooth, subtle transitions (colour/opacity ~100-150 ms, no lift/scale/stagger). Respect reduced motion.
- Overview dashboard (layout reference: old private web app wachtelhund/daily, ~/repos/daily, information architecture only, never copy code): header with greeting + date; AI summary card ("Today in brief"); today's agenda timeline; priority mail list with AI priority badge; PRs needing review / my open PRs with CI dots; stats row with big mono numbers (unread, events today, PRs to review).
- Mail: 3-pane (list / thread / AI insight panel with priority reason, summary, draft reply). Calendar: week grid with now-line, event blocks coloured by calendar, day agenda. GitHub: PRs/issues tabs, review state, CI dots. Command palette (Cmd+K) centered glass panel with glow input. AI sheet ("Let AI fix it"). First-run screen: ONE button "Connect your local agent" only, centered on an atmospheric background (grid/horizon glow), then the live setup checklist with neon status dots and glowing counter.
- Empty/error/loading states are designed too (skeleton shimmer allowed, never blocking spinners). Fixtures for screenshots must look realistic (fabricated people/projects, English text).

### Screenshots (agents must judge their own work visually)
`scripts/snap.sh` renders EVERY screen headlessly with fixture data to PNGs in `snap/` (gitignored), e.g. first-run, setup-progress, overview, mail, mail-thread, calendar, github, palette, ai-sheet, update-pill, at 1440x900 @2x. Use iced offscreen/headless rendering (iced_tiny_skia / `iced::window::screenshot` / wgpu offscreen; works while the mini screen is locked). Agents Read the PNGs, critique harshly, iterate until it looks genuinely great. Keep a `snap/INDEX.md` listing screens.

### Data providers (no Google OAuth flow in the app)
Hampus does NOT want the Mac's Mail/Calendar apps. Mail and calendar come from Gmail/Google Calendar via the user's agent. Make sources PLUGGABLE behind a provider trait in core (mail provider, calendar provider). Providers: `agent-bridge` (DEFAULT; accepts data pushed by the agent over the local unix socket / CLI: `daily ingest mail --json <file|->`, `daily ingest calendar --json <file|->`, JSON-RPC `ingest.mail` / `ingest.calendar`, documented schema versioned `v1`: mail items {id, thread_id, from{name,email}, to, subject, snippet, body_text, date, unread, starred, labels}, events {id, calendar, title, start, end, all_day, location, attendees_count, meeting_url, color}; idempotent upserts by id, optional `source` field e.g. gmail/gcal, `replace`/`merge` mode, tombstones), `macos-local` (existing Mail store / EventKit providers, kept but DISABLED by default, enable explicitly with `daily sources enable mail --provider macos-local`). Status and SETUP.md tell the agent how to push (what to fetch from Gmail/Calendar with its own connections, how often, schema). No credentials ever enter Daily.

### Release
v0.2.0 only after: gate green (fmt, clippy -D warnings, test, gitleaks, English check), snap review by the operator, and self-update from installed v0.1.0 verified.

### MOTION (Hampus, 11:41) – RICH animation, SUPERSEDES every earlier "subtle only / no stagger / no glow-lift" rule
Never hurts speed: 60/120 fps on the GPU, animation runs from a single frame clock (iced subscription on window frames, redraw only while something animates, idle = zero redraws), never blocks or delays the first frame, never delays data (cached data is visible instantly; animations are overlays on already-correct state). A `motion` module (tween + spring + easing, timeline, `Animated<T>` helpers) lives next to the theme module; all durations/curves are tokens; a global "Reduce motion" toggle (settings + respects macOS Reduce Motion) turns everything into instant or simple opacity fades.
Required:
1. Boot sequence: cached data appears instantly; a quick neon scanline sweep / short glitch reveal plays over it (<= 600 ms total, non-blocking).
2. Staggered card entrances (cascade 30-50 ms apart, fade + rise) and a smooth spring transition between views (shared-axis slide/fade with spring settle).
3. New items that stream in slide in and give a brief neon pulse (accent colour ring/glow that decays).
4. Glowing hover and focus states; an animated gradient border (slowly rotating/flowing violet-magenta-cyan) on the active/selected card.
5. Shimmer skeletons only where data is truly missing (first ever launch / before first ingest), never over cached data.
6. Command palette opens with scale + fade (spring), results animate in; count-up numbers (mono) on stats when values change/appear.
7. Setup checklist dots: pulse while waiting, pop to cyan with a ring burst when ok; the 0/4 counter glows and ticks up.
8. Ambient background motion: slow synthwave perspective grid / horizon gradient drift, very low contrast and cheap (pre-rendered shader or few primitives), pausable, off when Reduce motion or when the window is unfocused/occluded.
Show it: `scripts/snap.sh --frames` renders key animations as frame sequences at fixed timestamps (e.g. t = 0, 80, 160, 320, 600 ms) into snap/anim-<name>-NN.png plus contact sheets; if feasible `scripts/snap.sh --video` assembles an mp4/gif (ffmpeg if installed, else skip). Also a `--bench-anim` mode printing frame time p50/p99 while animating (budget: p99 < 8 ms on the mini).
