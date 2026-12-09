# Naming: "Quest!" outside, "nod" inside

From v0.9.0 the app is called **Quest!** wherever a person sees its name. Everything
that programs, scripts, agents or installed updaters depend on keeps its old name, so
an installed Nod 0.8.x updates itself to Quest! 0.9.0 with no reinstall and no new
pairing. `scripts/quest-update-e2e.sh` proves this: it builds Nod 0.8.3 from its tag,
pairs a stub agent with it, lets its updater install 0.9.0 and checks that the agent
still works.

## Shown as "Quest!"

The name comes from `daily_core::APP_NAME` in the code and from `display_name` in
`scripts/bundle.sh`.

| Where | How |
|---|---|
| Window title | `daily_core::APP_NAME` |
| Menu bar, About, notifications, System Settings (privacy lists) | `CFBundleName` / `CFBundleDisplayName` in `Info.plist` |
| Finder, Launchpad, Dock | `Contents/Resources/en.lproj/InfoPlist.strings` with `LSHasLocalizedDisplayName` (the folder stays `Nod.app`) |
| The dmg for new installs | `Quest-<version>.dmg`, volume "Quest! <version>" |
| Text in the app and in `nod status` | "Quest!" |

## Kept: do not rename

| Name | Kept as | Why |
|---|---|---|
| Bundle id | `dev.wachtelhund.nod` (and `dev.wachtelhund.daily` for the compatibility asset) | Installed updaters only accept these; macOS ties privacy permissions to the id |
| Bundle folder | `~/Applications/Nod.app` (+ `Daily.app` symlink from 0.5.0) | Install path of every installed updater; permissions in System Settings |
| Executable | `Contents/MacOS/nod`, `daily` alias | Agents, scripts and the watchdog call it by name |
| CLI | `nod` (`daily` still works) | Agents and SETUP.md use it |
| Update feed | GitHub releases of the same repository, `releases/latest` | What 0.8.x checks |
| Update assets | `Nod-<v>-aarch64.zip` + `.sha256` (+ `.minisig`), `Daily-<v>-aarch64.zip` + `.sha256` | Exactly what 0.5–0.8.x (`Nod-`) and 0.4.x (`Daily-`) updaters download |
| Config folder | `~/.nod` (`~/.daily` symlink) | `agent.json`, `pairing.json`, SETUP.md; agents write here |
| Data folder | `~/Library/Application Support/Nod` | Databases and update state |
| Control socket | `nod.sock` (`daily.sock` symlink) | `nod` CLI and the MCP server connect to it |
| Keychain item | service `dev.wachtelhund.nod`, account `agent-webhook` | Holds the paired secret; renaming loses the pairing |
| Webhook headers | `X-Nod-Signature`, `X-Daily-Signature` | Agents verify them |
| Pairing | `NODP-…` codes, `#nod-pair=` link fragment | Agents and copied links parse them |
| Environment | `NOD_*`, `DAILY_*` variables | Scripts and tests |
| Agent protocol text | "Nod" in the MCP instructions, tool descriptions, SETUP.md and `"app": "Nod"` | Agents already set up know the app by this name; changing it is a protocol change |

`crates/updater` has a test (`names_installed_updaters_depend_on_are_kept`) that fails
when one of the update names changes.
