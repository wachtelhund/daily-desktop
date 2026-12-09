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

Unless the release says it is notarized, macOS does not know the developer and blocks the
first open with "Nod cannot be opened because the developer cannot be verified" (or "Apple
could not verify Nod is free of malware"). Use **one** of these, once:

- **Right-click → Open.** In Finder, open Applications, right-click (or Control-click)
  **Nod**, choose **Open**, then **Open** again in the dialog.
- **System Settings.** Try to open Nod once, then go to **System Settings → Privacy &
  Security**, scroll to the message about Nod and click **Open Anyway**. Confirm with your
  password or Touch ID.
- **Terminal.** Remove the download quarantine flag:

  ```sh
  xattr -dr com.apple.quarantine /Applications/Nod.app
  ```

After that, Nod opens normally, and updates install themselves in the background.

## 4. Connect your agent

On first open Nod shows its onboarding. Nod does nothing on its own: your own agent (for
example Claude or Grok Bot) fetches your mail, calendar and other sources and tells Nod what
is going on, and Nod sends your requests back to it.

1. Name your agent.
2. Enter your agent's webhook URL (your agent's setup tells you which one), for example
   `https://example.invalid/hook`.
3. Choose how Nod signs requests: **HMAC** (Nod can generate the secret; copy it into your
   agent once) or **Header** (a header name and value your agent gave you).
4. Click **Test connection**. Your agent should answer and do nothing else.
5. Click **Done**.

The secret is kept in your macOS Keychain, never in a file. See `docs/agent-protocol.md`
and the guides under `integrations/` for setting up the agent side.

### macOS permissions

Nod asks only for what a source you enable needs: **Notifications** (banners when your
agent finishes something), and, only if you use the local mail or calendar reader instead
of your agent, **Calendars** and **Full Disk Access**. Grant them in **System Settings →
Privacy & Security** when Nod or your agent asks.

## Uninstall

Quit Nod, drag `/Applications/Nod.app` to the Trash, and if you want to remove its data:
`~/Library/Application Support/Nod` and `~/.nod`. The Keychain item is named
`dev.wachtelhund.nod` (Keychain Access → search "nod").

---

## For maintainers: signing and notarizing a release

`scripts/release.sh <version>` builds `Nod.app`, the updater zips and `Nod-<version>.dmg`
(via `scripts/make-dmg.sh`), each with a `.sha256`.

- **Ad-hoc (default).** Without a Developer ID identity the app is ad-hoc signed. It runs on
  other Macs after the first-open step above. macOS may ask again for permissions after an
  update, because every ad-hoc build has a new signature.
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
