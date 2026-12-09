# Updating from ad-hoc to Developer ID builds (v0.7.1)

Up to 0.7.0, Nod is ad-hoc signed. 0.7.1 is the first release signed with a Developer ID,
notarized and stapled. This note records what the installed updaters check, what changes for
users, and what to verify on the first signed release.

## What the updater checks (0.4.x to 0.7.0, unchanged code)

For `Nod-<v>-aarch64.zip` (0.5.0+) or `Daily-<v>-aarch64.zip` (0.4.x):

1. The latest tag from the `releases/latest` redirect; only newer versions are offered.
2. Download over HTTPS with `/usr/bin/curl`; the `.sha256` file is required and must match.
3. The `.minisig` signature only if the running app was built with `DAILY_UPDATE_PUBKEY`
   (then it is required). This is independent of Apple code signing.
4. `ditto -x -k` unpack: exactly one `.app`; the bundle and its executable must not be
   symlinks; `CFBundleIdentifier` is `dev.wachtelhund.nod` or `dev.wachtelhund.daily`
   (0.4.x: only `dev.wachtelhund.daily`, and the file `Contents/MacOS/daily` must exist);
   `CFBundleShortVersionString` equals the release version.
5. Atomic rename swap, then the health watchdog (from the previous bundle) launches the new
   version with `open -n` and rolls back if it never reports healthy.

There is **no** code-signature check before 0.7.1: no `codesign --verify`, no designated
requirement, no Team ID comparison between the old and new app.

## Is a signed 0.7.1 accepted by an ad-hoc 0.6.x / 0.7.0 updater?

Yes. None of the checks above look at the signature. The signed bundle keeps the same bundle
ids, the same executables (`nod` + the `daily` copy) and the same layout, and `ditto` keeps the
signature and the stapled ticket intact. Files written by `curl` and `ditto` carry no
`com.apple.quarantine` attribute (only `com.apple.provenance`), so Gatekeeper does not assess
the new bundle when the updater launches it. Notarization does not matter on this path. It
matters for downloads from a browser (the dmg and the zips), where it removes the first-open
step. The Daily variant is notarized separately for the same reason: someone may download it by
hand.

After the update, the 0.7.1 updater accepts later signed releases. The checks are the same plus
the new Team ID pin below. Rolling back from 0.7.1 to the kept 0.7.0 bundle works as before.

## New in 0.7.1: Team ID pinning

Once the installed app is signed with a Developer ID, `stage()` also requires the downloaded
bundle to pass `codesign --verify --strict --deep` against the requirement "Developer ID
certificate issued by Apple, leaf subject OU = <the installed app's Team ID>". The Team ID is
read at runtime from the installed bundle (`codesign -dv`), so none is in the repo. An ad-hoc
installation (0.7.0 and earlier, local builds, the e2e) skips this check, which keeps the
0.7.0 -> 0.7.1 step working. Consequence: once a user runs a signed build, an ad-hoc or
foreign-signed release is refused ("not signed by this app's developer"). Do not publish
ad-hoc builds after 0.7.1.

## What users see

- **0.7.0 (or 0.6.x) -> 0.7.1, via the updater:** the update installs and launches like any
  other. macOS asks **once more** for Calendar, Full Disk Access and Automation (Mail). Grants
  are bound to the app's code signature. An ad-hoc signature changes with every build, and the
  Developer ID signature is new. From 0.7.1 on, the designated requirement (bundle id + Team ID)
  stays the same across updates, so later updates do not ask again.
- **0.4.x (Daily.app):** takes the `Daily-<v>` zip (legacy id, signed and notarized
  separately). Same one-time permission prompt. Grants recorded for the legacy id do not carry
  over to the `dev.wachtelhund.nod` id anyway.
- **Keychain:** the agent secret (v0.6.0+) is written and read by `/usr/bin/security`, so its
  access list names `security`, not Nod. A new signature causes no Keychain prompt.
- **New installs from the dmg:** open without the right-click > Open / `xattr` step.

## To verify on the first signed release (needs the Developer ID; not possible in CI)

1. `NOD_SIGN_IDENTITY=... scripts/release.sh 0.7.1` passes all verifications (it fails the
   release otherwise). `scripts/test-release-sign.sh` checks the command sequence in a dry run.
2. On a Mac with 0.7.0 installed: update through the app, confirm 0.7.1 runs, the permission
   prompts appear once, and `nod update rollback` restores 0.7.0.
3. **App Management (macOS 13+), unverified:** macOS can block one app from replacing or
   deleting another app signed by a different team unless it holds "App Management". The
   0.7.0 -> 0.7.1 swap renames an ad-hoc bundle (not protected). A rollback started by the 0.7.0
   watchdog renames the signed 0.7.1 bundle. If macOS blocks that, the rollback fails and
   0.7.1 stays installed (with System Settings > Privacy & Security > App Management naming
   Nod). Later updates, 0.7.1 -> 0.7.2, touch only bundles of the same team. Check this case in
   step 2 (force a failing launch, e.g. `DAILY_HEALTH_GRACE_SECS=1`).
