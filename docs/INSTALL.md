# Installing Quest! on a Mac

Quest! runs on Apple silicon Macs (M1 or later) with macOS 14 Sonoma or later. It is one app: no
server, no account, no login.

## 1. Download

From the project's GitHub Releases page, download **`Quest-<version>.dmg`** for the latest
release. Optionally check it against the `.sha256` file next to it:

```sh
shasum -a 256 ~/Downloads/Quest-<version>.dmg
cat ~/Downloads/Quest-<version>.dmg.sha256
```

The two hashes must match. (The `Nod-<version>-aarch64.zip` and `Daily-…zip` assets are
for the built-in updater; you do not need them. They keep their old names so that installed
copies keep updating themselves.)

Quest! was called Nod until 0.8.x. Only the visible name changed: the `nod` command, `~/.nod`
and everything agents use keep the name `nod` (see `docs/NAMING.md`).

## 2. Install

1. Open the dmg (double-click it).
2. Drag **Nod** onto the **Applications** folder in the window. (The app file keeps the name
   `Nod.app`, so updates from earlier versions keep working; it shows as Quest! when it runs.)
3. Eject the dmg.

## 3. First open

The release notes say how a release is signed.

**Signed with a Developer ID and notarized:** open **Nod** from Applications. macOS only shows
its usual one-time question for apps from the internet ("Quest! is an app downloaded from the
Internet. Are you sure you want to open it?"). Click **Open**. Nothing else is needed.

**Ad-hoc signed** (no Developer ID): macOS blocks the first open with "Nod cannot be opened
because the developer cannot be verified". Use **one** of these, once: in Finder, right-click
(or Control-click) **Nod** in Applications and choose **Open**, then **Open** again; or try to
open it, then click **Open Anyway** in **System Settings → Privacy & Security**; or run
`xattr -dr com.apple.quarantine /Applications/Nod.app` in Terminal.

Either way, updates install themselves in the background afterwards.

## 4. Connect your agent

On first open Quest! shows its onboarding. Quest! does nothing on its own: your own agent (for
example Claude or Grok Bot) fetches your mail, calendar and other sources and tells Quest! what
is going on, and Quest! sends your requests back to it.

1. Click **Copy connection link** (onboarding, or later **Settings → Agent**).
2. Paste the link to your agent in a chat. It reads the setup page the link points to,
   connects itself and starts syncing. The link is valid for 15 minutes and works once.
3. Quest! shows **Connected: <agent name>** when the agent is paired.

The link holds no secret: it is a one-time pairing code. The long-lived secret is created by
Quest!, kept in your macOS Keychain and handed to the agent once on your Mac. See
`docs/agent-setup.md` (what the agent does, and the security model) and
`docs/agent-protocol.md`. You can also connect manually in **Settings → Agent** (webhook URL,
HMAC or header auth, **Test connection**).

### macOS permissions

Quest! asks only for what a source you enable needs: **Notifications** (banners when your
agent finishes something), and, only if you use the local mail or calendar reader instead
of your agent, **Calendars** and **Full Disk Access**. Grant them in **System Settings →
Privacy & Security** when Quest! or your agent asks.

The first update from an ad-hoc build to a Developer ID signed one changes Quest!'s signature, so
macOS asks **once more** for permissions Quest! already had. After that, signed updates keep them.
Ad-hoc builds have a new signature every time, so macOS may ask again after each update.

## Uninstall

Quit Quest!, drag `/Applications/Nod.app` to the Trash, and if you want to remove its data:
`~/Library/Application Support/Nod` and `~/.nod`. The Keychain item is named
`dev.wachtelhund.nod` (Keychain Access → search "nod").

---

## For maintainers: signing and notarizing a release

`scripts/release.sh <version>` builds `Nod.app`, the updater zips and `Quest-<version>.dmg`
(via `scripts/make-dmg.sh`), each with a `.sha256`.

- **Ad-hoc (fallback).** Without a Developer ID identity the app is ad-hoc signed. It runs on
  other Macs only after the older-build first-open step above, and macOS may ask again for
  permissions after each update, because every ad-hoc build has a new signature.
- **Developer ID.** Set `NOD_SIGN_IDENTITY="Developer ID Application: <name> (<team id>)"`
  (a certificate in the login keychain). Each bundle (Nod, and Daily with the legacy id) is
  signed with the hardened runtime and `packaging/Nod.entitlements` (Calendars, Apple Events),
  inner executable first. Without `NOD_SIGN_IDENTITY` the build is ad-hoc.
- **Notarization** (no first-open step for users) is required with a Developer ID: each app and
  the dmg are notarized, stapled and verified, and any failed step fails the release. It needs
  an App Store Connect credential stored once in the keychain:

  ```sh
  xcrun notarytool store-credentials nod-notary \
    --apple-id <apple id> --team-id <team id> --password <app-specific password>
  NOD_SIGN_IDENTITY="Developer ID Application: <name> (<team id>)" scripts/release.sh <version>
  ```

  `NOD_NOTARY_PROFILE` names another profile (default `nod-notary`). The Apple ID, team id and
  app-specific password live only in the keychain profile; never put them in the repo, in
  scripts or in CI logs. `NOD_SIGN_DRYRUN=1` prints the Apple commands without running them;
  `scripts/test-release-sign.sh` checks them. Updating from ad-hoc to signed builds:
  `docs/UPDATING-SIGNED.md`.

`scripts/test-make-dmg.sh` checks the dmg layout on a dummy bundle (no build, no identity).
