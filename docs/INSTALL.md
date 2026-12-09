# Installing Nod on a Mac

Nod runs on Apple silicon Macs (M1 or later) with macOS 14 Sonoma or later. It is one app: no
server, no account, no login.

## 1. Download

From the project's GitHub Releases page, download **`Nod-<version>.dmg`** for the latest
release. Optionally check it against the `.sha256` file next to it:

```sh
shasum -a 256 ~/Downloads/Nod-<version>.dmg
cat ~/Downloads/Nod-<version>.dmg.sha256
```

The two hashes must match. (The `Nod-<version>-aarch64.zip` and `Daily-…zip` assets are
for the built-in updater; you do not need them.)

## 2. Install

1. Open the dmg (double-click it).
2. Drag **Nod** onto the **Applications** folder in the window.
3. Eject the dmg.

## 3. First open

Open **Nod** from Applications. Releases from 0.7.1 on are signed with a Developer ID and
notarized by Apple, so macOS only shows its usual one-time question for apps from the
internet ("Nod is an app downloaded from the Internet. Are you sure you want to open it?").
Click **Open**. No other step is needed, and updates install themselves in the background.

### If you have an older, unsigned build (0.7.0 or earlier)

macOS blocks the first open of those builds with "Nod cannot be opened because the developer
cannot be verified". Use **one** of these, once: in Finder, right-click (or Control-click)
**Nod** in Applications and choose **Open**, then **Open** again; or try to open it, then
click **Open Anyway** in **System Settings → Privacy & Security**; or run
`xattr -dr com.apple.quarantine /Applications/Nod.app` in Terminal. Updating to a signed
release removes the need for this.

## 4. Connect your agent

On first open Nod shows its onboarding. Nod does nothing on its own: your own agent (for
example Claude or Grok Bot) fetches your mail, calendar and other sources and tells Nod what
is going on, and Nod sends your requests back to it.

1. Click **Copy connection link** (onboarding, or later **Settings → Agent**).
2. Paste the link to your agent in a chat. It reads the setup page the link points to,
   connects itself and starts syncing. The link is valid for 15 minutes and works once.
3. Nod shows **Connected: <agent name>** when the agent is paired.

The link holds no secret: it is a one-time pairing code. The long-lived secret is created by
Nod, kept in your macOS Keychain and handed to the agent once on your Mac. See
`docs/agent-setup.md` (what the agent does, and the security model) and
`docs/agent-protocol.md`. You can also connect manually in **Settings → Agent** (webhook URL,
HMAC or header auth, **Test connection**).

### macOS permissions

Nod asks only for what a source you enable needs: **Notifications** (banners when your
agent finishes something), and, only if you use the local mail or calendar reader instead
of your agent, **Calendars** and **Full Disk Access**. Grant them in **System Settings →
Privacy & Security** when Nod or your agent asks.

Updating from an unsigned build (0.7.0 or earlier) to a signed one changes Nod's signature, so
macOS asks **once more** for permissions Nod already had. After that, signed updates keep them.

## Uninstall

Quit Nod, drag `/Applications/Nod.app` to the Trash, and if you want to remove its data:
`~/Library/Application Support/Nod` and `~/.nod`. The Keychain item is named
`dev.wachtelhund.nod` (Keychain Access → search "nod").

---

## For maintainers: signing and notarizing a release

`scripts/release.sh <version>` builds `Nod.app`, the updater zips and `Nod-<version>.dmg`
(via `scripts/make-dmg.sh`), each with a `.sha256`.

- **Ad-hoc (fallback).** Without a Developer ID identity the app is ad-hoc signed. It runs on
  other Macs only after the older-build first-open step above, and macOS may ask again for
  permissions after each update, because every ad-hoc build has a new signature.
- **Developer ID.** If the login keychain has a *Developer ID Application* certificate
  (from an Apple Developer Program membership), `release.sh` uses it automatically, or set
  `NOD_SIGN_IDENTITY="Developer ID Application: <name> (<team id>)"`. The app is signed
  with the hardened runtime and `packaging/Nod.entitlements` (Calendars, Apple Events).
  `NOD_ADHOC=1` forces ad-hoc.
- **Notarization** (no first-open step for users). Needs the Developer ID identity and an
  App Store Connect credential stored once in the keychain:

  ```sh
  xcrun notarytool store-credentials nod-notary \
    --apple-id <apple id> --team-id <team id> --password <app-specific password>
  NOD_NOTARY_PROFILE=nod-notary scripts/release.sh <version>
  ```

  `release.sh` then notarizes and staples the app inside the updater zips (the `Nod` and the
  legacy `Daily` variant, each signed separately because their bundle ids differ) and the
  dmg, verifies them (`codesign --verify --deep --strict`, `spctl`, `xcrun stapler
  validate`), and fails the release on any failed step. `NOD_NOTARY_PROFILE` defaults to
  `nod-notary`. The Apple ID, team id and app-specific password live only in the keychain
  profile; never put them in the repo, in scripts or in CI logs. See
  `docs/UPDATING-SIGNED.md` for how installed updaters handle the switch to a signed build.

`scripts/test-make-dmg.sh` checks the dmg layout on a dummy bundle (no build, no identity).
