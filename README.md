# astra-game-launcher

Puts a game-integration mod into a game and launches the game with it. Think
r2modman/Thunderstore, minimal, with no UI: one integration per game, installed from a
verified `astra-gi.zip`, launched with the arguments its manifest declares, and removed
without a trace.

It is a Rust library (`astra_game_launcher`) and a command-line program
(`astra-game-launcher`). **Used by [Astra](https://github.com/mihailinl/Astra)**, the desktop AI
companion, to bring her into games. The manifest format is specified in astra-bepinex's
[`docs/GAME-INTEGRATION-MANIFEST.md`](https://github.com/mihailinl/astra-bepinex/blob/main/docs/GAME-INTEGRATION-MANIFEST.md).

This first version supports **Unity games** (Mono, via BepInEx + Doorstop) on Windows and on
Linux under Steam's Proton. It detects Unity IL2CPP, Unreal and Godot games but installs
nothing engine-specific itself: everything game-specific is data in the manifest.

## Command line

```
astra-game-launcher detect <game-dir> [--hint <rel-exe>] [--appid N] [--steam-root <dir>] [--json]
astra-game-launcher fetch <url> --sha256 <hex> -o <file> [--json]
astra-game-launcher inspect <zip> --sha256 <hex> [--json]
astra-game-launcher plan <zip> --sha256 <hex> --game <dir> --exe <rel> [--appid N]
                         [--proton-prefix P] [--platform windows|linux-proton|linux-native]
                         --profile <dir> [--user-pack-root <dir>] [--json]
astra-game-launcher install <same as plan> --yes [--json]
astra-game-launcher launch --profile <dir> --game <dir> --exe <rel> [--appid N]
                           [--proton-prefix P] [--steam <path>] [--var k=v]… [--vars-stdin]
                           [--dry-run] [--json]
astra-game-launcher uninstall --profile <dir> --game <dir> --exe <rel> [--proton-prefix P] [--json]
astra-game-launcher mods --profile <dir> --game <dir> --exe <rel> [--appid N]
                         [--choose without | --choose with --source <root>] [--json]
```

- `detect --appid N` asks Steam's `appcache/appinfo.vdf` which program Steam launches for the
  app and uses it when it passes the engine rules below; `--hint` names that program directly.
- `plan` prints the consent sheet and changes nothing. `install` needs `--yes`.
- On Linux, a game whose exe ends in `.exe` runs under Proton; its prefix defaults to
  `<library>/steamapps/compatdata/<appid>/pfx`.
- `launch --dry-run` prepares everything (the INI keys, the Proton override) and prints the
  command without starting it. `--vars-stdin` reads `k=v` lines or a JSON object, so a token
  never shows in `ps`.
- A Steam game starts as `steam -applaunch <appid> <args…>`; any other game starts as its exe.
- Every error prints `{"code": …, "params": {…}}` on stdout and exits 1. The codes are stable
  (`astra_game_launcher::codes`); the English text on stderr is for people only.

Example:

```
astra-game-launcher fetch https://github.com/mihailinl/astra-bepinex/releases/download/v0.5.0/astra-gi.zip \
  --sha256 7b58b749517c2ed745b2942f2e860df5f4e5af729185371a7a7aebcb9f25ae67 -o astra-gi.zip
astra-game-launcher plan astra-gi.zip --sha256 7b58b7… --game ~/.steam/steam/steamapps/common/PEAK \
  --exe PEAK.exe --appid 3527290 --profile ~/.local/share/astra/games/3527290
```

## Library

```rust
let pkg = GiPackage::open(&zip_bytes, sha256)?;                  // verify, check, read manifest
let plan = plan_install(&pkg, &game, &profile_dir)?;             // the consent sheet, as data
install(&pkg, &plan, &game, &Ctx::silent())?;                     // exactly the plan, or nothing
let markers = EngineSet::empty();                                 // or the catalogue's markers
let cmd = prepare_launch(&profile_dir, &game, &vars, steam, &markers)?; // anti-cheat again, INI keys, Proton override
launch(&cmd, &StdSpawn, &markers)?;                               // asks again, then the caller's `Spawn`
uninstall(&profile_dir, &game)?;                                  // everything back
restore_game_files(&profile_dir, &game)?;                         // the game's files back, the profile kept
```

HTTP (`Fetch`) and process spawning (`Spawn`) are injected. Build with
`default-features = false` to drop the command line and its HTTP client. Nothing is async.

Every refusal is a `LauncherError { code, params }`; the codes are stable
(`astra_game_launcher::codes`) and a caller puts them in its own words. Added in 0.3.1:

| code | from | params | what the person can do |
|---|---|---|---|
| `switched-off-loader` | `plan_install`, `install` | `file` (the `doorstop_config.ini`), `target` (as that file writes it) | Another mod loader (BepInEx) in the game folder is switched off, but its settings file still switches it on: installing would bring its mods back on every start of the game. Set `enabled = false` in that file, or delete it, then install again. |
| `doorstop3-entry-refused` | `prepare_launch` | `reason`, `path` | A shared Doorstop 3 loader cannot be pointed at Astra's entry shim (the manifest's target is outside the profile or is not `BepInEx.Preloader.dll`, or the shim could not be written), so the game is not started without its mods. |
| `shared-loader-changed` | `prepare_launch` | `file` (the loader proxy), `loader` (`doorstop` or `red4ext`: whose words the refusal speaks in; RED4ext's means the loader beside the program is no longer RED4ext's, or `RED4ext.dll` is gone) | The mod loader shared with another mod manager was replaced by one that does not take this integration's launch options (it used to be `foreign-loader`). Update that mod manager, or remove its loader and install again. |

`foreign-loader` (`file`) now also comes from `plan_install` / `install` for another Doorstop
beside the game under another name than ours (`version.dll`, `winmm.dll`).

Added in 0.5.2 (and `launch` takes the caller's `&EngineSet`, as `prepare_launch` does):

| code | from | params | what the person can do |
|---|---|---|---|
| `game-update-pending` | `prepare_launch`, `launch` | `appid`; `state` (comma-separated: `update-required`, `update-running`, `update-paused`, `update-started`, `reconfiguring`, `adding-files`, `preallocating`, `downloading`, `staging`, `committing`, `update-stopping`; `STEAM_UPDATE_STATES`) | Steam has an update for the game it has not finished, and would install it before starting the game. Let Steam finish updating the game, then play. |

`UninstallReport::kept` can now name a loader proxy we added that another BepInEx runs through,
and `UninstallReport::proton_overrides_kept` the Wine overrides left for it. `Ledger` gains
`loader_baseline` (absent from older ledgers, ignored by older launchers; the schema number does
not change).

Added in 0.5.3: **Steam as Flathub's Flatpak** (`com.valvesoftware.Steam`, no native `steam` on
`PATH`). `prepare_launch` / `prepare_launch_with` take an `Option<&SteamCommand>` instead of a
path: `SteamCommand::native(path)` as before, or `SteamCommand::flatpak(flatpak)`, whose plan is
`flatpak run com.valvesoftware.Steam -applaunch <appid> …`. `find_steam_command()` finds a native
Steam first, then Flathub's (`flatpak info com.valvesoftware.Steam` exits 0); `find_steam()` still
finds a native one only. The command line's `launch` uses `find_steam_command()` when `--steam`
is not given (the system's `/usr/bin/flatpak` first, then one on `PATH`; executables only).
Flathub's Steam cannot see the user's data folder, so a plan for it carries
`ProcessPlan::sandbox_grant`: `<profile>/BepInEx` (`SANDBOX_FOLDER`), never the profile, whose
root holds the ledger and the backups the launcher acts on outside the sandbox. A plan that hands
the game a profile path outside `BepInEx` (an argument, a `[[config_writes]]` file, a mods
chain's `chain.ini`) is refused (`layout`), so on Flathub's Steam an IL2CPP integration
(`${profile}/dotnet`) and the Unreal ones (`${profile}/ue4ss`, `${profile}/astra-reshade.ini`)
do not play. `launch` — after its own checks, right before the spawn — reads Steam's permissions
(`flatpak info --show-permissions`: `network` and `ipc` are both needed, the game reaches the
companion over a localhost WebSocket and a shared-memory ring) and adds `<profile>/BepInEx:rw`
to `[Context] filesystems` in the user's Flatpak overrides (`$FLATPAK_USER_DIR`,
`$XDG_DATA_HOME/flatpak` or `~/.local/share/flatpak`, `overrides/com.valvesoftware.Steam`),
every other byte of that file kept. What it added — the item, the `;` that closed the list, the
line, the group, the file — is recorded in the profile (`flatpak-grant.json`, a reserved profile
name, outside the grant), and `uninstall` takes exactly that out again, so the file comes back
byte for byte; a folder the user had listed already is left to them. `launch_with` and
`uninstall_with` name the overrides file. The `flatpak` module has the rules. Since a program in
Steam's sandbox can then write into `BepInEx`, every read, write and delete the launcher makes
below the profile at Play, install and uninstall (`[[config_writes]]`, `chain.ini`, the profile's
files, the chain's `last-run.txt`) goes through the folder held open by an `openat` walk with
`O_NOFOLLOW` at every step: a file or a folder swapped for a link is refused or removed as a
link, never followed (Unix; Windows keeps its path checks).

Added in 0.5.4: **a Windows game under a Wine or Proton the caller chose** (Heroic Games
Launcher's games on Linux, which Steam does not know). `Platform::LinuxWine { runner: WineRunner }`
(`WineRunner { kind: RunnerKind, bin, prefix, env }`; `RunnerKind` = `Wine`, `Proton`, `Umu`),
serde `kind = "linux-wine"`, `env` optional; a plan or ledger without it reads as before. Its
manifest platform is the same as Proton's (`linux-proton`). Planning, install, uninstall, the
anti-cheat gate, the mods chain and the `prepare_launch` → `launch` gate are those of any Windows
target; it needs no Steam and no appid (an appid beside a runner is ignored for the start: no
Steam command, no `play-arm.json`, no Flatpak grant, whatever `steam` is passed). Doorstop is
armed by command-line options in the Proton flavour (`Z:\…`, backslashes), as for Steam. The
plan's program is `bin` and its arguments are `<exe> <args…>`; for `Proton` `run <exe> <args…>`
(`bin` is the `proton` script); `Umu` is `umu-run <exe> <args…>`.
**Nothing is written into the runner's prefix, and the ledger's Proton records stay Steam-only**:
the integration's Proton overrides are not put into `user.reg`; they ride the spawned process's
`WINEDLLOVERRIDES` (`name=n,b`, `;`-separated), merged with Doorstop's `winhttp=n,b` (added when
the plan loads a Doorstop proxy and the manifest names no `winhttp`) and with any
`WINEDLLOVERRIDES` already in the integration's `[launch] env` or `runner.env`; a DLL both name
takes the integration's value, the rest is kept. `InstallPlan::proton_overrides` is empty for it.
The runner's `env` is carried as given (the caller filters it) over the integration's own
`[launch] env`, plus `WINEPREFIX=<prefix>` unless it sets one. For `Proton`, also
`STEAM_COMPAT_DATA_PATH` unless set: the prefix's parent when the prefix is named `pfx`, else the
prefix itself (Proton makes its own `pfx` inside), and an empty `STEAM_COMPAT_CLIENT_INSTALL_PATH`
when unset (the `proton` script reads the variable). `WineRunner::check(profile, game_dir)` — run by
`prepare_launch` before anything is written, and public for callers that want to ask earlier —
refuses with `runner-invalid`. The play-arm stays Steam-only: a game started by a runner has none.

Round 2 (still 0.5.4), the runner is never trusted beyond its checked fields:
- `WineRunner` gains `compat_data: Option<PathBuf>` (serde default). `WINEPREFIX` is always the
  CHECKED, canonical `prefix`; `STEAM_COMPAT_DATA_PATH` is `compat_data` (required for `Proton`:
  absolute, existing, outside the profile both ways, and the prefix is it or `compat_data/pfx`).
  `runner.env` and the integration's `[launch] env` can set neither, nor `WINELOADER` /
  `WINESERVER`, even to an equal value (`env-key`).
- An integration's `[launch] env` naming a runner-control variable (`LD_*`, `PATH`, `HOME`,
  `XDG_*`, `PYTHON*`, `WINE*` except `WINEDLLOVERRIDES`, `PROTON*`, `STEAM_COMPAT_*`, `UMU_*`,
  `GAMEID`) is refused (`manifest-env-key`, `key`) before anything is written. `runner.env` may
  carry `PROTON*`, `STEAM_COMPAT_*` (not `_DATA_PATH`), `UMU_*` and `GAMEID` but none of the rest.
- `WineRunner::check(profile, game_dir)` also runs right before the spawn (`launch`).
  The prefix and the profile may not hold each other, and `bin` may not lie under the game or the
  profile. `Umu` needs `GAMEID` and a `PROTONPATH` that is an absolute existing folder outside
  the game and the profile (else umu would download a Proton).
- More `runner-invalid` reasons: `bin-in-game`, `bin-in-profile`, `profile-in-prefix`,
  `compat-data-required`, `compat-data-not-absolute`, `compat-data-missing`,
  `compat-data-in-profile`, `profile-in-compat-data`, `compat-data-mismatch`, `umu-protonpath`,
  `protonpath-in-game`, `protonpath-in-profile`, `manifest-env-key`.

Round 3: under `Platform::LinuxWine` an integration's `[launch] env` is an ALLOWLIST: only keys
starting `DOORSTOP_`, `BEPINEX_` or `ASTRA_`, and `WINEDLLOVERRIDES` (merged); any other key is
`manifest-env-key` (a denylist of loader variables has no end, and a relative value resolves
against the game folder, the working directory). `runner.env` keeps the denylist plus: a key
ending `_PATH`, `_DIR`, `_PATHS` or `_MOUNTS` (plural forms `:`-separated) holds only absolute
existing folders away from the game and the profile (`env-path`, `key`, `path`), and
`PROTON_REMOTE_DEBUG_CMD` is refused (`env-key`); the six `WINE*` toggles (`WINEDEBUG`, `WINEESYNC`,
`WINEFSYNC`, `WINE_LARGE_ADDRESS_AWARE`, `WINE_FULLSCREEN_FSR`, `WINE_FULLSCREEN_FSR_STRENGTH`) pass in `runner.env` only.
The plan's program is the CANONICAL `bin` that was checked; `launch` resolves the runner again and
refuses a plan whose program, prefix or compat folder differ (`runner-invalid`, `runner-changed`).
Proton's prefix must be exactly `<compat_data>/pfx` (Wine and umu may use `compat_data` itself).

| code | from | params | what the person can do |
|---|---|---|---|
| `runner-invalid` | `prepare_launch`, `WineRunner::check` | `reason`: `bin-not-absolute`, `bin-not-file` (missing, a folder, or a link that does not end at a file), `bin-not-executable`, `prefix-not-absolute`, `prefix-missing`, `prefix-in-profile` (each with `path`), `env-key` / `env-value` (with `key`; keys are `[A-Z_][A-Z0-9_]*`, values hold no NUL), `umu-gameid` (an `Umu` runner without `GAMEID`, with `path`) | The Wine/Proton the game is set to start with is not usable: pick another runner or fix the game's launcher settings. A link for `bin` or `prefix` is followed, so a distribution's `wine` link works. |

| code | from | params | what the person can do |
|---|---|---|---|
| `steam-flatpak-unusable` | `prepare_launch` (`layout`), `launch` | `reason`: `layout` (with `path`), `permission` (with `missing`: `network`, `ipc` or `network,ipc`), `flatpak-info`, `unparseable`, `path` (with `path`), `denied` (with `path`), `overrides` (with `path`) | Steam is the Flatpak and the integration's folder cannot be shared with it. `permission`: give Steam back network and ipc access (Flatseal, or `flatpak override --user --share=network --share=ipc com.valvesoftware.Steam`). `denied`: the user's own overrides deny that folder; remove that entry. `path`: the profile folder is a link or has a character Flatpak's overrides cannot hold; move Astra's data folder. `overrides`: the overrides file cannot be read or written. `layout`: this integration needs more of its folder than Flathub's Steam is given; play it with a native Steam. |

`UninstallReport::warnings` can now carry `flatpak-revoke-failed` (`FLATPAK_REVOKE_FAILED`): the
entry added for Flathub's Steam could not be taken out of the overrides file again; and
`proton-record-refused` (`PROTON_RECORD_REFUSED`, every build): a Proton record of the ledger
named another prefix than the game's own, or carried a line break or a quote that would have put a
line of its own into `user.reg`; it was not written, and that override is left as it is.

## Astra Link v1: actions in the game, the knowledge base, `work_ended` (0.7.0)

`Manifest::lint` (so `gi-probe check`) answers AstraPlugins #192, #193 and #194 (`manifest.md`
§2.6, `link-v1.md` §5, at AstraPlugins `1ba3fcbc`). A release this adds to was `link-invalid` or
`unknown-key` under 0.6.x:

- **A tool's `danger` may be `"game"`**: an action in the player's own game, when they ask, in a
  world where they are alone (`link_limits::DANGERS`, `DANGER_GAME`). A GI with one declares a tool
  with **`stops = true`**, a boolean, which ends all of her game work and is `danger = "low"`
  (`game-without-stop`, `stops-not-low`).
- **24 tools beside a `game` tool**, 16 otherwise: `link_limits::tools_most(has_game_tool)` is the
  one place the number is chosen, for this lint and, once it reads it, the daemon. 17 to 24 tools
  with no `game` tool is `tools-over-16-without-game`; past 24 is `too-many`, as before (with no
  `game` tool, both).
- **`work_ended`** is the eighth event word (`link_limits::EVENT_WORDS`), declared only beside a
  `game` tool and never with `speaks = true` (`work-ended-misdeclared`).
- **The knowledge base**: `knowledge`, the path of a folder of Markdown files, held to the schema's
  pattern too (at most 4 segments of ASCII letters, digits, `_`, `.` and `-`, none starting with `.`
  or `-`; `not-a-path`, `shape`), and `knowledge_licence`, an SPDX id or text of 1 to 128
  characters, required with it and not empty there (`knowledge-without-licence`, `too-long`,
  `shape`). `Manifest::link_knowledge` returns the folder;
  it is not one of `Manifest::link_files`, which are each one file. `gi-probe check`'s step 3 holds
  the folder in the zip to `link-v1.md` §5 "Knowledge": at most 256 `.md` files of UTF-8 text, each
  at most 256 KiB, together at most 4 MiB, at most 4 folders deep, no link
  (`link-invalid{field=integration.link.knowledge}`, `reason` = `not-in-zip`, `not-a-folder`,
  `not-markdown`, `too-large`, `too-many`, `too-deep`, `not-utf8`, `link`; `path` the entry). An empty
  base is a folder when the zip holds its folder entry. "4 folders deep" is read as 4 folders below
  the base (`<base>/a/b/c/d/x.md` passes); the spec has no vector for it yet.

Each of the spec's semantic rules is a `link-invalid` whose `reason` is the rule's own name. Two
things this release does not do: hold a `work_ended` `data` schema to the work-ended profile (the
same wait as every schema's restricted profile, `link-schemas-unvalidated`), and compute the
knowledge folder's part digest, `link.knowledge_digest`, which the catalogue's ingest computes.

## Astra Link's file in its own folder, granted to Flathub's Steam (0.6.1)

**The link file moved: `<profile>/link/astra-link.json`**, on every platform (0.6.0 wrote
`<profile>/astra-link.json`). Flathub's Steam binds the folders it is granted when its sandbox
starts, long before Play. A grant of the file itself would be skipped while the file is missing
and, once it exists, would pin the file an earlier Play left, so every later Play's new token
(written to a temporary file and renamed over the old one) would be invisible to the game. A
folder's grant sees every rename inside it.

- **For a game integration's author:** look for `<profile>/link/astra-link.json`, or for the path
  in `ASTRA_LINK_FILE` when the launcher starts the game itself (`Z:\…` under Wine or Proton).
  Everything else in the section below holds as it was.
- **For Astra (the library):** `ProcessPlan::link_file()` is the new path, and `launch_with_link`
  writes it there by the same rules (under the profile lock, after every check, atomically
  through a temporary file in `link/`, `0600`; a refused or failed Play leaves no fresh file).
  The folder `link` is the launcher's: every Play makes it under the lock when it is missing, a
  real folder, and leaves it in place. A link or a file named `link` refuses the Play
  (`path-escapes`) before anything is written. Every Play removes a `<profile>/astra-link.json`
  0.6.0 left (a link there is removed as a link; a folder there is left alone). `link` is a
  reserved profile name now (no `[[files]]` or `[[config_writes]]` may place it or anything in
  it); `astra-link.json` stays reserved for one more release. `LINK_FILE_NAME` is still
  `astra-link.json`, the file's name inside `LINK_FOLDER` (`"link"`).
- **Flathub's Steam:** `launch` grants `<profile>/link:ro` beside `<profile>/BepInEx:rw`, in the
  same `[Context] filesystems` of the user's overrides, in one write, and `uninstall` takes both
  out again (`link` first), so the file still comes back byte for byte. Each folder is judged on
  its own: one the user listed already is theirs, one they deny refuses the Play (`denied`) and
  nothing is written. `flatpak-grant.json` records the second entry as
  `FlatpakGrant::link: Option<GrantEntry { entry, preexisting, edit }>`; a record 0.6.0 wrote
  (`BepInEx` alone) is upgraded by the next Play and still revokes cleanly without one.
  `grant_sandbox_access` makes `link` when it is missing, and refuses (`path`) a link or a file
  of that name.
- **One Steam restart, as with `BepInEx`:** Flatpak applies a new grant only to a sandbox started
  after it. The first Play after updating to 0.6.1 adds the `link` grant to a Steam that is
  already running, so the game cannot see `link/` until Steam is restarted once; from then on
  every Play's file is seen.

## Astra Link v1 (0.6.0)

[Astra Link](https://github.com/mihailinl/AstraPlugins/blob/master/spec/games/link-v1.md) is the
socket a game integration's own code speaks to Astra over: tools the AI may call, facts about the
game, triggers. Astra's daemon runs the socket; this launcher writes the file that tells the game
where it is, and holds `[integration.link]` to the spec.

**For a game integration's author: finding the link.** On every Play through Astra of an
integration Astra grants a Link (only one installed from the signed games catalogue), the launcher
writes `<profile>/link/astra-link.json` (0.6.0 wrote `<profile>/astra-link.json`; see 0.6.1 above),
in the `link` folder of the same profile your `${profile}` paths point at:

```json
{"schema":1,"url":"ws://127.0.0.1:<port>/link","token":"…","integration":"<your id>",
 "game":"<key>","issued_unix_ms":…,"expires_unix_ms":…}
```

- `game` is Astra's key for the game, always a string: a Steam appid in digits (`"892970"`),
  `local-<16 hex>` for a game the user added by hand, `epic-<AppName>` for an Epic game.
- When the launcher starts the game itself (not through Steam: a native game, or a Windows game
  under the player's own Wine or Proton), the file's path is also in the environment variable
  **`ASTRA_LINK_FILE`**, in its `Z:\…` form under Wine or Proton. A Steam start passes Steam no
  environment, so look in your profile's `link` folder then. An integration's `[launch] env` cannot set
  `ASTRA_LINK_FILE`: the launcher replaces it, or removes it on a Play without a link.
- **The file may be absent**: an older Astra or launcher writes none, a Play without a Link removes
  the one an earlier Play left, and a Play that was refused or failed leaves none. Run
  presentation-only then; never fail for it.
- The token is good for one `hello`, and unused it expires at `expires_unix_ms` (`link-v1.md`
  §3). Read the file once at start, and again only after `error{not_granted}`.
- It is mode `0600` on Linux; any process of the same user can read it, as on Windows.

**For Astra (the library).** `launch_with_link(&plan, &spawner, &engines, overrides, Some(&link))`
(or `launch_linked(&plan, &spawner, &engines, Some(&link))`, with the user's Flatpak overrides)
writes it from a `LinkFile { url, token, integration, game, issued_unix_ms, expires_unix_ms }`
(`LinkFile::to_json` is its exact bytes, `LINK_FILE_SCHEMA` = 1): under the profile lock, beside
`play-arm.json` and by its rule — after every check `launch` makes again, right before the spawn,
atomically (a temporary file beside it, renamed over it), `0600` on Unix (on Windows the profile
folder's ACL). A link or a folder at the name refuses the Play (`path-escapes`) before anything is
written; a failed play-arm write or spawn removes the file just written. `launch` and
`launch_with` are `launch_with_link(…, None)`: they remove a stale `astra-link.json` (a link in its
place is removed as a link, never followed). `ProcessPlan::link_file()` says where it goes;
`LINK_FILE_NAME` and `LINK_FILE_ENV` (`ASTRA_LINK_FILE`) name it. A plan not made by
`prepare_launch` (read back from JSON) has no profile to write into: with a link it is refused,
`plan-stale` with `detail` = `link-unprepared`. `astra-link.json` is a reserved profile name: no
`[[files]]` or `[[config_writes]]` may place it (`path-escapes`, `reason` = `reserved`).

`running_pids(exe_file) -> Vec<u32>`: the processes `is_running` counts for a program's file name
(the same matcher: on Linux each process's first argument, which under Wine or Proton is the
game's Windows path, so the Wine process running the game is found; on Windows the image name;
this process never), which the daemon holds a Link peer's pid against (`link-v1.md` §3).

**`[integration.link]`** (`Manifest::lint`, so `gi-probe check`; spec `manifest.md` §2.6, at
AstraPlugins `1ba3fcbc`): besides its counts (16 tools, or 24 beside a `danger = "game"` tool; 16
triggers, 32 events), names (`^[a-z][a-z0-9_]{0,31}$`, once each per list) and lengths, `context`
is the path of the context schema (no longer a boolean), `talk` a boolean, `knowledge` the path of
the knowledge base's folder with its `knowledge_licence`; a tool's `result` schema path is
required, its `danger` is `"low"`, `"game"` or `"high"`, and `companion` and `stops` booleans; an
event's `speaks` is a boolean and its `name` one of the eight v1 words (`session_started`,
`session_ended`, `player_hurt`, `player_fell`, `player_died`, `player_revived`, `goal_reached`,
`work_ended`; `link_limits::EVENT_WORDS`). Every path is relative and inside the package. The
rules of 0.7.0 are in its section above. Nothing is read in as a default: an absent key stays
absent, and `link_digest` is of the table as written. `Manifest::link_files` names `context` and
each `result` too, so `gi-probe check` holds them to the zip.

| `link-invalid` `reason` | `field` | what the author can do |
|---|---|---|
| `shape` | `integration.link.context`, `.talk`, `….tools[i].companion`, `….events[i].speaks` | `context` is a path; the others are `true` or `false` |
| `danger` | `….tools[i].danger` | write `"low"`, `"game"` or `"high"` (absent means `"high"`) |
| `missing` | `….tools[i].result` | name the schema of the tool's result |
| `unknown-event` | `….events[i].name` | use one of the eight v1 words |
| `tools-over-16-without-game` | `integration.link.tools` | at most 16 tools, unless one is `danger = "game"` (then 24) |
| `game-without-stop` | `integration.link.tools` | add the tool that ends her game work: `stops = true`, `danger = "low"` |
| `stops-not-low` | `….tools[i].stops` | a `stops` tool is `danger = "low"` |
| `work-ended-misdeclared` | `….events[i]` | declare `work_ended` only beside a `game` tool, and without `speaks` |
| `knowledge-without-licence` | `integration.link.knowledge_licence` | say the knowledge base's licence |

`speaks` on a trigger, or `danger`/`companion` on an event, is `unknown-key`.

## Playing together with the player's own mods (0.4.0)

An integration that declares `[integration.mods]` (astra-bepinex's manifest doc, §7) can run
Astra *beside* the player's own BepInEx — their mod manager's profile or a BepInEx they installed
in the game folder — instead of in Astra's separate one. The table lives inside `[integration]`,
which every launcher reads with no key check, so a launcher before 0.4.0 installs the same
release and plays Astra on its own. This one never refuses a manifest for that table either: one
it cannot use (an unknown key, an unknown loader, a path outside the profile) only means "not
with mods" (`Manifest::mods`).

```rust
let sources = discover_mods(&game, &profile_dir);                 // pure reads, newest first
let pick = default_mods_source(&sources);                         // the newest one offered
set_mods_choice(&profile_dir, Choice { choice: ChoiceKind::With,
    source: pick.map(ChoiceSource::of), added_roots: vec![] })?;  // asked once per game
```

- **Where.** r2modman (`%APPDATA%\r2modmanPlus-local`, `$XDG_CONFIG_HOME` or `~/.config`),
  Thunderstore Mod Manager (`%APPDATA%\Thunderstore Mod Manager\DataFolder`), Gale
  (`%APPDATA%\com.kesomannen.gale`, `$XDG_DATA_HOME` or `~/.local/share`), every Flatpak's
  own `~/.var/app/*/config|data/…`, and folders the player added (`Choice::added_roots`: a
  profile, a folder of profiles, or a manager's custom data folder). The game's folder in each is
  `src/mods/games.tsv` (Steam appid → r2modman's folder, Gale's community), generated from
  Thunderstore's ecosystem schema by `tools/gen-mods-games.py`; for a game newer than the table,
  the Steam install folder's name, or a profile whose `BepInEx/LogOutput.log` names the game's
  program in its first five lines. Never a guess beyond that. `ModsEnv` says which data folders
  are looked in (`discover_mods_in` takes one).
- **What counts** (0.5.1: data). In each of those folders, and the game folder (`manual`), the
  built-in `mods` data (`src/mods/builtin/`, held member for member to the specification's own
  fragments;
  [`docs/ENGINE-DESCRIPTOR.md`](docs/ENGINE-DESCRIPTOR.md), "`mods`") says which loader is there,
  its version, its mods and which are enabled, and how Astra runs beside it
  (`ModSource::coexist`): for Unity, BepInEx 5 (`BepInEx/core/BepInEx.dll` and
  `BepInEx.Preloader.dll`) and BepInEx 6 IL2CPP (with `dotnet/` and `BepInEx/interop/`), each
  in its own flavour of game; for Unreal, UE4SS 3 beside the real program (`ue4ss/UE4SS.dll`,
  chained), UE4SS 2 (shown: Astra cannot run beside it) and the `~mods` paks (shown, run beside
  Astra). Mods are what the data finds enabled in the loader's mods root — for BepInEx each
  folder and each `*.dll` in `BepInEx/plugins` (`*.dll.old` is disabled; a folder r2modman,
  Thunderstore Mod Manager or Gale switched off, its files renamed `*.old`, is read as their own
  state; an entry holding `astra-item.json` is Astra's own); for UE4SS the folders `mods.txt` or
  an `enabled.txt` switches on; the paks present. A source with none is not listed, nor Astra's
  own loader in the game folder. MelonLoader and BepInEx 6 for Mono or CoreCLR are shown and
  never offered, as before. `last_played` is BepInEx's (MelonLoader's) log's modification time.
- **Whether.** `ModSource::playable`: the loader the data recognised, its own `versions` and the
  declaration's — 5.4.x for `bepinex5`, exactly `6.0.0-be.<bepinex_build>` for
  `bepinex6-il2cpp`, never wider than the data's `6.0.0-be.788` — or why the installed
  integration cannot: `IntegrationWithoutMods` (no table: listed, "only without mods for now";
  an Unreal runner, which chains a UE4SS 3 by itself), `NotSupported` (`not-installed`,
  `platform`, …, `over-budget` for a folder past one evaluation's bounds or cut short by the
  discovery's own budget, `outside-versions` for an integration declaring a build the data does
  not hold, which no source can be offered with). A loader Astra cannot
  run beside at all (UE4SS 2) is `LoaderUnsupported` with `need` the loader it can (`UE4SS 3`).
- **The choice.** `<profile>/mods-choice.json`
  (`{"schema":1,"choice":"with"|"without","source":{…},"added_roots":[…]}`), written atomically
  under the profile lock by `set_mods_choice` and `add_mods_root` only; its name is reserved like
  the ledger's. An update keeps it, `uninstall` removes it, so a reinstall asks again. 0.4.1:
  `add_mods_root` remembers a folder the person picked before they answered (`"choice": null`:
  no answer, Play still asks, discovery looks there; launcher 0.4.0 cannot read that file, which
  its own rule makes harmless — an answer it cannot read is no answer), and an answer keeps the
  folders already remembered; past 32 the oldest goes, so adding one never fails. Every folder —
  added, a source's root — must be an absolute drive-letter path on Windows (a mapped network
  drive or `subst` behind the letter is the user's own setting and is followed): a share
  (`\\host\share`, `\\?\UNC\…`), a device (`\\.\pipe\…`) or another verbatim namespace is
  refused (`path-escapes`, `reason` = `unc`, `verbatim-unc`, `device`, `verbatim`,
  `not-absolute`), judged on the spelling given before any filesystem call, since on Windows
  merely asking about a share opens an SMB session with the user's credentials
  (`check_local_path`). Folders are remembered without `\\?\`. The paths in the player's pack's
  `doorstop_config.ini` are judged the same way, by their text as the Windows game reads them
  (`//host/…` and `/\host\…` are shares too): a refused one is left out of the Play, which says
  so with the warning `mods-pack-path-refused`.

- **Play.** `prepare_launch` reads the choice (its signature is unchanged; `prepare_launch_with`
  takes the `ModsEnv`). Not asked yet while something could be played together:
  `mods-choice-needed`. "Without", or an integration with no table: the Play of 0.3.2, argument
  for argument — and an integration with no table never asks and plays Astra alone whatever was
  chosen. "With": the proxy beside the game *now* (ours, shared, or relinked by their
  manager) decides the spelling by its generation — Doorstop 4 `--doorstop-enabled true
  --doorstop-target-assembly <chain>`, Doorstop 3 `--doorstop-enable true --doorstop-target
  <chain>` — followed by their pack's own settings from the source's `doorstop_config.ini` (the
  Mono search path override; `boot_config_override`; for IL2CPP `--doorstop-clr-corlib-dir` and
  `--doorstop-clr-runtime-coreclr-path`, their `dotnet/` by default), a relative path looked up
  below their root and then the game folder, a Windows path passed as written, `Z:\…` under
  Proton; then today's pins (no Mono debugger; `boot.config` when the game folder's ini is not
  ours and theirs sets none). The manifest's own Doorstop options give way; its other arguments
  stay. Each path of theirs is one argv element (`steam -applaunch` is spawned with an argv,
  never a shell string; that Steam hands each one to the game whole is a live-check item, as for
  Astra's own profile path). Then `chain.ini` (`[Chain] target/source/profile`, UTF-8 without a
  BOM) at `[integration.mods].chain_config` — which must be `chain.ini` beside the chain, the one
  file the chain reads — resolved before anything is written and written under the profile lock
  once nothing can refuse the Play: the only file a Play with mods adds. Uninstall removes it and
  the chain's `last-run.txt`. Nothing of theirs is ever written: not their profile, not their
  `doorstop_config.ini`, not their proxy. A `mods-choice.json` that cannot be read (not JSON, too
  new, not a file) is no answer: `mods-choice-needed`, or Astra alone with the warning
  `mods-choice-unreadable`, never a failed Play.
- **Readers.** `mods_last_run` (the chain's `last-run.txt`: `LastRun::Ok`, `Fallback`,
  `HooksFailed`) and `loader_status` (the Unreal loader's `astra-loader-status.json`, typed; a
  `reason` or `armed_by` it does not know is `Other`, never refused).
- **Steam launch options.** `ProcessPlan::warnings` holds `steam-launch-options-doorstop` when a
  Steam user's own launch options for the game pass `--doorstop-…` (`localconfig.vdf`,
  `steam_user_launch_options`): Steam adds them to Astra's start and Doorstop may take them over
  Astra's. Both modes; never a refusal.

| code | from | params | what the person can do |
|---|---|---|---|
| `mods-choice-needed` | `prepare_launch` | `sources` (how many could be played together); `choice_unreadable` when `mods-choice.json` could not be read | Answer once (`set_mods_choice`: with which mods, or without), then Play again. |
| `mods-source-missing` | `prepare_launch` | `profile`, `manager`, `root`; `reason` = `no-preloader` (no loader the data recognises there now), or `file` (their .NET runtime) | Their mod profile is gone or broken: play without mods, or choose another. |
| `mods-loader-unsupported` | `prepare_launch` | `have`, `need` (`5.4`, `6.0.0-be.788`), `profile` | Their BepInEx is too old (update it in their manager), or another build than the integration's: play with Astra alone, or with their mods without Astra. |
| `mods-melonloader` | `prepare_launch` | `profile` | Their mods run through MelonLoader: Astra plays together with BepInEx only. |
| `mods-unsupported` | `prepare_launch` | `reason` = `platform`, `no-doorstop`, `over-budget` (their folder is past one evaluation's bounds), `outside-versions` (the integration declares a build of their loader the built-in data does not hold) | The installed integration declares the table and still cannot play with mods here: choose "without". |

A Play with mods can also answer an existing code: `unknown-key` / `manifest-invalid` /
`path-escapes` for an `[integration.mods]` this launcher cannot use, `needs-reinstall` (`file`)
for a chain loader file that changed, `shared-loader-changed` for a proxy that cannot start the
chain (Doorstop 3 with IL2CPP). The CLI's `mods` command lists the sources and remembers a choice.

## What an older Astra left beside a game (0.4.0)

The Unreal runner 0.2.x (astra-reshade v0.2.0 … v0.2.11) put files beside the game's program that
a lost profile or a deleted ledger no longer names, and that a launcher before 0.4.0 took for the
player's. Each of them is also, byte for byte, an upstream release a player may install, so they
are recognised by exact rules only (`FormerKind`):

1. `dwmapi.dll` with RE-UE4SS 3.0.1-1164's digest (`3f11fad9…e6cc`), only when neither
   `UE4SS.dll` nor `ue4ss/UE4SS.dll` is beside it — the state in which every plain Steam start
   fails with "Failed to load UE4SS.dll". With UE4SS beside it, it is the player's: replaced with
   a backup and put back on uninstall, as always.
2. `dxgi.dll` with ReShade 6.8.0 Addon's digest (`0cee63f9…`), only when an `astra.addon64`
   beside it has the digest of one of the twelve releases' add-ons. Then that `dxgi.dll`, that
   `astra.addon64` and the `astra-reshade/` folder beside them are one set, Astra's — except
   `astra-reshade/AstraPreset.ini` (any letter case), where our add-on points ReShade's
   `PresetPath` and ReShade saves the player's tuning: theirs, like `ReShade.ini`, so it stays and
   keeps the folder. No other DLL name is ever ReShade here; a ReShade beside no add-on of ours
   (or one we never shipped), or a `dxgi.dll` the player updated, is theirs.

The digests' named source is `tests/fixtures/astra-reshade-unreal/`, every release's own
`astra-gi.toml` verbatim from its GitHub release asset (`tools/fetch-astra-reshade-manifests.sh`);
a unit test checks each constant against those files. A file the current ledger names is never
classified: the ledger governs its own files.

- **Install and update.** A game file the package places where one sits is an `add` over it
  (`existing_sha256` = its digest): no backup, and an uninstall puts nothing back. The others are
  listed in `InstallPlan::former_files` (warning `former-astra-files`) and removed by the install.
- **Uninstall.** A `replace` whose backup is one of them (a ledger a launcher before 0.4.0 wrote)
  removes ours and does not put the backup back (`UninstallReport::not_restored`); the ones beside
  the exe the ledger does not name are removed too (`UninstallReport::former_removed`).
- **Every removal** hashes the file (or the folder's whole tree) again right before it and removes
  only what is exactly what was judged (`plan-stale` for an install, left alone by an uninstall);
  nothing larger than 64 MiB is ever one of these.
- **Known limit (order).** Whether a backup is put back is judged beside the file as the
  uninstall finds it at that moment, so a ledger a launcher before 0.4.0 wrote that `replace`d
  `dwmapi.dll` (backup: UE4SS's proxy) AND `add`ed `ue4ss/UE4SS.dll` itself gets an answer that
  depends on the ledger's order (whether its own `UE4SS.dll` is gone yet). No released package
  makes that ledger; it is named here, not fixed.
- **A lost profile or ledger.** Play says `not-installed`. Installing again cleans the files above
  as described; the Unity runner's own `winhttp.dll` and `doorstop_config.ini`, found with our
  very bytes, are reused (`reuse-known-proxy`: never removed, as nothing can tell them from a
  BepInEx's own). The mods choice went with the profile, so the next Play asks again.

## Which program is the game

`detect_with(dir, hint)` (and `detect(dir)`, without a hint) decides by what sits beside a
program, never by which game it is. There is no per-game rule.

1. **Steam's launch config first.** `launch_executable(appinfo, appid, os)` reads the program
   Steam launches from `appinfo.vdf` (v28 and v29; `steam_roots()` says where Steam lives). Given
   as the hint, it wins outright when it is inside the folder and passes rule 2 or 5; otherwise it
   is ignored, and `Detection::hint_used` says which happened.
2. **Unity.** A program with `<stem>_Data/` and `UnityPlayer.dll` (or `.so`) in its own folder:
   `MiSideFull.exe` with `MiSideFull_Data`.
3. **Unity's flavour, from that folder.** `GameAssembly.dll`/`.so` beside it: IL2CPP.
   `<stem>_Data/Managed/Assembly-CSharp.dll`: Mono. The Unity version the game was built with is
   read from the head of `<stem>_Data/globalgamemanagers` (or `data.unity3d`) into
   `Detection::unity_version`, since some loaders break on some Unity lines;
   `unity_version_parts` gives its `(major, minor)`.
4. **Several pass.** The shallowest, then the one Steam launches, then the largest evidence
   folder (a bounded walk).
5. **The same idea per engine.** Unreal: `<Project>/Binaries/Win64/<Name>-Win64-Shipping.exe`
   with `<Project>/Content/Paks/`. A project that ships no `-Win64-Shipping.exe` (GTA III – The
   Definitive Edition: `Gameface/Binaries/Win64/LibertyCity.exe`) has its program in that same
   `Binaries/Win64/`: the one Steam launches when the hint names one, else the largest there
   (`Detection::exe_pick` says which). Only that folder is weighed, so a bootstrapper at the top
   (`PlayGTA3.exe`) or an installer in `Redistributables/` is never the game, and the engine's
   own `Engine/Binaries/Win64/` never counts, but for one shape (after 0.9.1): a game built modular,
   whose program is the engine's own `Engine/Binaries/Win64/<Target>-Win64-Shipping.exe` beside
   the build's module list `<Target>-Win64-Shipping.modules` (Satisfactory). Godot: `<stem>.pck`
   beside the program.

Weaker signs answer at Low confidence: a pre-2017.2 Unity game (no `UnityPlayer`; ranked with
the others by depth), half an Unreal pairing (paks with no program take their build's flavour
from the paks' names: `-WindowsNoEditor.pak` is Windows, `-LinuxNoEditor.pak` Linux), a Godot
pck embedded in the program.
`Detection::evidence` names what decided, relative to the folder: the `_Data` folder, the
Unreal project folder, the `.pck`. [`docs/detection-survey.md`](docs/detection-survey.md) shows
the rules on real Steam libraries (`cargo run --example detection_survey`).

The engine a package is checked against at `plan` is the target program's own, by the same
rules: a launcher beside a Unity game is not a Unity game.

Since 0.5.0 these rules are data: the built-in engine descriptors
[`src/engines/builtin/`](src/engines/builtin) (`unity.toml`, `godot.toml`, `unreal.toml`), read
by the same evaluator as any descriptor below and held to launcher 0.4.1's answers by canary C1.
Where 0.5.0 answers otherwise — it follows no link, waits on no FIFO, and follows no Steam hint
naming a Windows device (`COM¹.exe`), where 0.4.1 did all three — is listed in
[`tests/corpus/divergence.txt`](tests/corpus/divergence.txt).

## Engines learned from data (0.5.0)

An engine the rules above do not know is described by data, an **engine descriptor**
(`astra.engine/1`, `astra_game_launcher::engines`): which program, and what sits beside it.
The descriptor is JSON in the signed games catalogue, or the same object as TOML under a
foundation's `[integration.engine]`; its digest is `sha256(JCS(object))`, so both spellings
have one digest. The format is defined by AstraPlugins' `spec/games/engine-descriptor-v1.md`
at the commit [`docs/ENGINE-DESCRIPTOR.md`](docs/ENGINE-DESCRIPTOR.md) names, which also points
at the worked examples (the built-ins, `src/engines/builtin/*.toml`) and says how this launcher
reads what the specification leaves open.

```rust
let engines = EngineSet::build(offered)                  // (Origin, Descriptor::from_json(..)) pairs
    .with_anti_cheat_markers(markers);                   // the signed index's anticheat[] rows
let d = detect_with_engines(&dir, hint, &engines)?;      // Pass A, then perhaps Pass B
let plan = plan_install_in(&pkg, &game, &profile_dir, &engines, Provenance::Community, pick)?;
install(&pkg, &plan, &game, &Ctx::silent())?;            // plans again with the pinned descriptor
restore_game_files(&profile_dir, &game)?;                // a withdrawn integration: the game's files back
```

**The 0.5.0 API at a glance** (each item is described below):

| what | items |
|---|---|
| detection | `detect_with_engines`, `EngineSet` (`build`, `empty`, `with_anti_cheat_markers`, `skipped`, `descriptors`, `engine_name`), `Descriptor` (`from_json`, `from_toml`, `digest`, `canonical_json`, `codes`, `check_pass_b`), `Origin`, `Moderation`, `AntiCheatMarker`, `AntiCheatMarkerKind`, `EngineCode`, `Detection::{version, engine_candidates, descriptor_sha256, open_to_descriptors, is_ambiguous}`, `ANTI_CHEAT_SIGNATURES`, `ANTI_CHEAT_CODES`, `engines::BUILTIN` |
| planning | `plan_install_in(pkg, game, profile, &EngineSet, Provenance, pick)`, `Provenance::{FirstParty, Community}`, `InstallPlan::{engine_descriptor, provenance}` (`PinnedDescriptor`), `HIJACK_NAMES`, `is_hijack_name`, `Manifest::parse` (`engine-undeclared`), `Manifest::lint(first_party)`, `Manifest::parse_and_lint`, `LoaderDecl`, `FoundationClaim`, `link_limits`, `link_digest` (0.5.1), `toml_newlines` (0.5.1: a TOML text as a digest reads it, CRLF as LF), `KEEP_EXTENSIONS` |
| install and restore | `restore_game_files`, `UninstallReport::{kept_reasons, warnings}`, `KEPT_FOLDER_GAINED_FILES`, `Ledger::{provenance, descriptor_sha256, proxy_folders}`, `LEDGER_SCHEMA` 4 (`restored`) |
| Steam | `store_categories`, `store_categories_of`, `online_game`, `online_codes`, `ONLINE_CATEGORIES`, `VAC_CATEGORY` |
| reserved names | `reserved` (one list, held to the spec's `reserved.yaml`, canary K13): `PROFILE_FILE_NAMES`, `INTEGRATION_ID_PREFIXES` (`astra.`, `minice.`), `INTEGRATION_NAME_SUBSTRINGS`, `INTEGRATION_RESERVED_KEYS` (`uses`), `engine_codes`, `id_is_reserved`, `integration_name_is_reserved`, `profile_name_is_reserved`, `check_identity`; `is_reserved_code`, `is_valid_engine_code` |
| a release's own content | `Manifest::content` (`ContentPart`, `ContentKind`), `GiPackage::content` (a `content::Report`: `content_files`, `parts`, `refusals`, `flags`), `content::{judge, vrm_gate, meta_verdict, class_of, format_problem, is_content_typed, SPEC_CODES, launcher_code, FLAG_VRM_META_UNKNOWN, FLAG_ARCHIVE_UNSCANNED}` (below; 0.5.1 judges every file by its bytes, a game's own archives and every bundle by the content catalogue's code, with its codes: `archive-encrypted`, `archive-link`, `archive-method`, `archive-must-be-stored`, `archive-name-unsafe`, `archive-ratio`, `archive-too-large`, `archive-too-many-entries`, `bundle-file-digest`, `bundle-file-unlisted`, `bundle-manifest`, `content-file-outside-parts`, `content-too-large`, `zip-end-record`, `zip-headers-inconsistent`) |
| new codes (`codes::ALL`) | `anti-cheat-unknown`, `capability-undeclared`, `community-limit`, `content-duplicate`, `content-format`, `content-licence-conflict`, `content-licence-refused`, `content-licence-undeclared`, `content-missing`, `content-undeclared`, `descriptor-duplicate`, `descriptor-first-party-only`, `descriptor-invalid`, `descriptor-mismatch`, `descriptor-over-limit`, `descriptor-schema-unknown`, `descriptor-too-broad`, `descriptor-too-large`, `descriptor-unsupported`, `engine-ambiguous`, `engine-code-reserved`, `engine-code-taken`, `engine-name-reserved`, `engine-undeclared`, `foreign-file`, `kernel-anti-cheat`, `link-invalid`, `listed-anti-cheat`, `loader-policy-conflict`, `loader-undeclared`, `needs-newer-astra`, `reserved-id`, `reserved-name` |
| new warnings | `foreign-loader-in-backup` (a plan), `restore-partial` (an uninstall or restore) |
| `gi-probe` | `compat`, `check`, `validate-descriptor [--corpus]`, `capture`, `pick` (below) |

- `Detection::engine` is an `EngineCode` (`^[a-z][a-z0-9-]{1,31}$`), serialised exactly as the
  old `Engine` was: `"unity-mono"`, `"unity-il2cpp"`, `"unreal"`, `"godot"`, `"unknown"`, or a
  descriptor's code. `engine.builtin()` gives the `Engine` back for the built-in ones.
- **Narrow-only.** Pass A is `detect_with`: the built-in descriptors. Pass B (the descriptors
  in the set) runs only when Pass A says `unknown` with no evidence and no hint used, so a
  descriptor can name a game nothing recognised and never change one that was.
  `detect_with_engines` with an empty set is `detect_with`; both are held to launcher 0.4.1's
  answers by the tests (canary C1).
- Built-in codes, `unknown` and anything that reads as them are reserved
  (`engine-code-reserved`); a code belongs to the first publisher admitted with it
  (`engine-code-taken`); Pass B asks at most 64 descriptors, 4 per publisher, moderated before
  unchecked before local, and a lower standing never replaces or ambiguates a higher one.
  Two of one standing that disagree leave `engine` `unknown` and list
  `Detection::engine_candidates` (`engine-ambiguous`).
- Every community rule names a literal anchor beside the program that is neither a program nor
  a runtime every game ships (`descriptor-too-broad` otherwise); a rule whose anchor is absent
  costs nothing, on Steam's hint as in the folder search. Pass B follows no link and blocks on
  no FIFO; every lookup and byte it makes is counted (64 lookups and 8 probes per descriptor,
  1,024 lookups and 64 KiB per game), choosing its programs is linear in the walk, and over
  budget means no answer, never a slow one. Pass A reads the same way, without the budgets:
  the built-ins are Astra's own, bounded by the walk alone.
- A Pass B answer carries `Detection::descriptor_sha256`, perhaps `Detection::version`, and
  `anti-cheat-unknown` in `anti_cheat` when the walk stopped at its cap or a `*.sys` ships.
  None of these fields appear in a Pass A detection's JSON. Pass B never names a program a
  built-in rule names when asked about it alone (planning asks the built-ins first), nor one
  whose path the launcher refuses on some platform.
- **Planning asks them too: `plan_install_in`.** `[target] engine` = a descriptor's code plans
  where the descriptor Pass B would choose among the game program's own matches names it —
  never in a folder the built-ins decided — asked with the program Steam launches for the
  trusted appid as the hint, as the daemon detects; `engine-mismatch{want, got}` elsewhere. A
  program descriptors of one standing disagree about plans only with the player's `pick` of
  the manifest's code (`engine-ambiguous{want, codes}`). A foundation's own
  `[integration.engine]` must be that very descriptor (`descriptor-mismatch{want, got}`). A
  built-in code is checked as before, whatever the set holds. The plan pins the descriptor
  (`InstallPlan::engine_descriptor`, a `PinnedDescriptor`) and records the `Provenance` the
  caller vouches for (first-party: id and repository in Astra's compiled seed; community:
  anyone else's), and `install` plans again with the pin alone, its digest checked
  (`plan-stale` otherwise); the ledger records both (`provenance`, `descriptor_sha256`).
  `plan_install` is `plan_install_in` with no descriptors, first-party and no pick: 0.4.1's
  planning but for step 10a below, and a first-party plan of a built-in engine's manifest
  serialises exactly as 0.4.1's.
- **Mod loaders, for every game and every integration.** A file beside the game by a name mod
  loaders hijack-load by (`HIJACK_NAMES`: `winhttp`, `version`, `dwmapi`, `dxgi`, `d3d11`,
  `dinput8`, the XInput DLLs, `winmm`, Ultimate ASI Loader's system-DLL names, `opengl32`; or a
  name the manifest's `[integration.loader] proxies` declare) that Astra did not place is never
  replaced: `share-loader` where a Doorstop of ours can run through it, `foreign-loader`
  otherwise. So a player's UE4SS `dwmapi.dll` beside a GTA III or Unreal-runner game is
  `foreign-loader` where 0.4.1 backed it up and replaced it (step 10a); a ledger that already
  holds it as `replace` keeps that on update, with the plan warning `foreign-loader-in-backup`.
  `[integration.loader] keep_if_present` adds config names left alone, for that install only.
  Play, the Doorstop sharing and the BepInEx keep at uninstall still read the four Doorstop
  names alone.
- **What a community integration may do** (`Provenance::Community`, plan B §3): no `replace`
  arm (`foreign-file`); a loader's name only when `[integration.loader] proxies` declares it
  (`loader-undeclared`); game files only beside the program or below a folder named after its
  id, never below `BepInEx/`, `MelonLoader/`, `ue4ss/`, `Mods/`, `~mods/`; a program the built-in
  walk lists; no `[launch] env`; Proton overrides only for DLLs it places, `native,builtin` or
  `n,b`; path arguments only under `${profile}/` or `${game}/` (`community-limit{rule}`); and an
  id and name that are not Astra's (`reserved-id`, `reserved-name`).
- **A loader's identical bytes survive the uninstall.** The install records the listing of the
  folder of each hijack-named file it adds (`Ledger::proxy_folders`, at most 5,000 names);
  the uninstall leaves such a file of ours when its folder gained a name since that the ledger
  does not place and that can carry a loader — a folder, a link, a program, a library, an ASI
  plugin, a ReShade add-on (a UE4SS installed by hand after us ships the very same `dwmapi.dll`)
  — with its Proton override, and says why: `UninstallReport::kept_reasons` =
  `folder-gained-files`. What our own loaders write beside their proxies (ReShade's
  `ReShade.ini`, its log, a screenshot) never counts, and UE4SS's proxy with no UE4SS beside it
  is never kept. A game update that adds a library or a folder there keeps it too.
- **Restores never touch the player's files** (marketplace plan A§4.4, M2). `uninstall` and
  `restore_game_files` undo the game half through one function: a game file is removed or
  restored only while it still has our digest, and a backup goes back only over our file and
  only while it is what was backed up. Anything else (changed since, a link or a folder in its
  place, a proxy kept for another loader, a backup missing or changed) is left as it is and
  named in `UninstallReport::kept`; then `UninstallReport::warnings` says `restore-partial`
  (verify the game's files in Steam), as it does for a file we replaced that is gone.
- **`restore_game_files(&profile_dir, &game)`**, for a withdrawn integration: the game files and
  the Proton override back, the profile kept, `game-running` while the game runs. The ledger is
  left `restored` (schema 4, which launchers 0.3.1 and 0.4.1 refuse as `schema-too-new`): Play is
  `needs-reinstall` (`reason` = `restored`), `uninstall` removes the profile, and an install over
  it is a fresh one.
- **A game integration's own content** (`[[integration.content]]`, AstraPlugins
  `spec/games/manifest.md` §2.7; `astra_game_launcher::content`). A release may ship its own
  animations, characters, art and audio, one entry each (`path`, `kind` = `animations`
  `character` `art` `audio`, `title`, `credit`, `licence`), so its author confirms the rights to
  each at publication. `Manifest::parse` reads the table and refuses a path declared twice
  (`content-duplicate`) and a `builtin:` reference (no `:` in a path); launcher 0.3.1 ignores the
  table. `GiPackage::content` holds the zip to it, which `gi-probe check` (step 8) and a
  catalogue's ingest ask before a release is listed, never an install: every file of it is read
  by its bytes, never its name — a GLB, a text glTF (a UTF-16 one too) or a content bundle under
  another name is `content-format`; every GLB and `.gltf` whole, at most 16 MiB of JSON nested
  at most 128 deep (and 32 MiB in the whole release), its JSON naming no member twice, with no
  external URI, a `.gltf`'s decoded exactly once (`content-format`); a game's own archive (a
  `.jar`, a mod `.zip`) opened one level deep with the content catalogue's own reader — two
  readings of it refused (`zip-headers-inconsistent`, `zip-end-record`), one it cannot open the
  flag `content-archive-unscanned` — whose GLBs, glTFs and bundles are parts declared as
  `<archive>!<inner>`; every file whose extension AND first bytes make it content
  (`.astrapack .astrachar .vrma .glb .vrm .gltf .fbx`, images, audio; code never) one declared
  part (`content-undeclared`, `content-missing`); the VRM licence gate on what its glTF
  extensions make an avatar, never its name, in any part (and a plain glTF in a `character`
  part), every VRM meta read by its own spec's defaults, an unrecognised token unknown and never
  allowed (`content-licence-refused`, `content-licence-conflict`; unknown is the flag
  `content-vrm-meta-unknown`); every `.astrachar` and `.astrapack` judged whole by the content
  catalogue's own code, refused with its codes (`bundle-manifest`, `archive-must-be-stored`, …);
  and a licence for every part, the VRM meta's or the entry's own (`content-licence-undeclared`).
  The codes are the spec's in this launcher's spelling (`content::SPEC_CODES`), held to the
  spec's goldens (`tests/content.rs`).
- **`[[integration.uses]]` is reserved** (spec `manifest.md` §2.8, `reserved.yaml`): a later
  schema's reference to a catalogue item. `Manifest::parse` refuses it whatever its shape
  (`unknown-key{key=integration.uses, reason=reserved}`).
- **A token is the user's alone.** A `[[config_writes]]` entry that sets a caller's variable
  (anything but `${profile}` and `${game}`; today the bridge's port and token) is written mode
  0600 on Unix, and an existing file's looser mode is tightened even when its text is unchanged.

## `gi-probe`: checking a release before anybody installs it (0.5.0)

A second program, built only with `--features gi-probe` (it links launcher 0.3.1, which neither
the CLI nor Astra's daemon ever builds):

```
cargo build --features gi-probe --bin gi-probe
gi-probe compat --zip astra-gi.zip --source astra.unreal --tag v0.2.1 [--asset NAME]
                [--prerelease] [--sha256 HEX] [--previous PREV.zip] [--notes NOTES.md]
gi-probe check astra-gi.zip [--provenance first-party|community] [--foundation F.zip]
               [--previous PREV.zip] [--loaders LOADERS.json]
gi-probe validate-descriptor engine.toml [--first-party] [--corpus RECORDINGS/]
gi-probe capture GAME_DIR --out game.json [--label CODE] [--appid N] [--hint REL]
gi-probe pick --source astra.unreal --listing releases.json [--prerelease]
```

- **`compat`** holds a game integration's release to what Astra 0.2.7 users run: launcher 0.3.1
  and 0.2.7's own rules (`src/bin/gi-probe/v027.rs`, copied from tag v0.2.7 and held to it token
  for token by `tests/gi_probe.rs`). Every first-party release script runs it on the real zip.
  Its six steps:
  1. 0.3.1 opens the zip and parses its manifest, and so does this launcher: a zip it refuses
     as two archives (`zip-inconsistent`, below) fails here, and 0.3.1, whose zip 8 cannot tell,
     never reads it; a zip this launcher refuses for anything else (a reserved
     `[[integration.uses]]`, a content kind it does not know, a pack folder it refuses) fails
     with its refusal (`launcher` = its version), since 0.2.7 would install what the next Astra
     then refuses to Play; `needs-newer-astra{min_astra}` (a `${astra_pack_inbox}` or
     `${astra_accessories}` release) only when this launcher opens the zip;
  2. 0.2.7's `check_manifest` passes for the source (`--source`, an `[integration] id` from
     `src/bin/gi-probe/compat-0.2.7.json`, which canary K4 holds equal to 0.2.7's `pins.rs`):
     its id and repository, a runner's `[target] engine` with no appid or a game's own appid,
     the tag's version; and 0.2.7's tag rule (the source's prefix, an optional `v`, semver,
     stable unless `--prerelease`) and asset (`--asset`, else the zip's file name);
  3. 0.3.1 plans the zip exactly as it plans the zip rebuilt without its `[integration.*]`
     tables (but `[integration.mods]`), on a synthetic Steam game that fits the source — so a
     new table is only ever data 0.3.1 ignores;
  4. 0.3.1 installs that plan and prepares a launch with exactly `{bridge_port, bridge_token}`,
     the variables 0.2.7 passes (a new `${var}` fails here);
  5. with `--previous`: every file under a `**` `[[files]]` entry is the previous release's, or
     the release notes (`--notes`) name each one added or gone;
  6. with `--previous`: what 0.2.7's `consent_needed_for` weighs (id, repository, license,
     authors, `[target]`, `[launch]`, `[[config_writes]]`, the update's game files) is unchanged.
     A change is the notice `consent-sheet-expected`: 0.2.7 will show its sheet again.

  The digest and canonical-URL halves of 0.2.7's choice need GitHub's published asset, so
  `compat` checks the digest only when given `--sha256`. `pick` is that choice over a releases
  listing; `tools/fetch-first-party-manifests.sh` uses it to keep
  `tests/fixtures/first-party/` (each source's manifest as 0.2.7 would install it today) fresh.
- **`check`** is what a catalogue's ingest asks of a release before it is listed (AstraPlugins
  `spec/games/manifest.md` §4), with this launcher's own parser. Its eight steps:
  1. the launcher opens the zip (one archive to every reader, its hygiene, the manifest, every
     file it names, no reserved profile name placed — `src/reserved.rs`, the one list, canary
     K13). A zip refused as two archives (`zip-inconsistent`) is read no further: no later step
     reads anything out of it, and each says so. The manifest is TOML 1.0, as the specification
     parses it (`manifest.md` §2.6.1; the launcher's own `toml` reads TOML 1.1): one that uses
     TOML 1.1 (`\e`, `\xHH`, newlines or a trailing comma in an inline table, a time without
     seconds) or starts with a byte-order mark is `manifest-invalid{reason=toml-1.0}`, and the
     report's digests are `null` — ingest computes none;
  2. `Manifest::lint`: a community release's id and name are not Astra's own (`reserved-id`,
     `reserved-name`) and what it may place and launch (`loader-undeclared`, K18;
     `community-limit`) — `--provenance first-party` skips these —, `${bridge_token}` only with
     `[integration.capabilities] companion = ["presentation"]` (`capability-undeclared`), Astra
     Link v1's counts, names, lengths and keys (`link-invalid`, `unknown-key`; the section
     "Astra Link v1" above), and `[integration.engine]` a
     descriptor Pass B admits. The report's `link.digest` is the link's consent digest
     (`link_digest`: SHA-256 of the RFC 8785 JCS of `[integration.link]` exactly as written, no
     default added; AstraPlugins `manifest.md` §2.6.1), `link` itself `null` with no
     table; a number, float or datetime in the table is no digest and
     `link-invalid{reason=not-digestable}`. A raw CRLF inside a multi-line string is LF in it,
     as §2.6.1 says (and its reference, `tomllib`, reads it): a release checked out with CRLF
     has the LF file's digest (`toml_newlines`, which `Manifest::parse` and
     `Descriptor::from_toml` read through);
  3. every file `[integration.link]` names is in the zip (the `context`, `params`, `result` and
     `data` schemas ≤4 KiB, the skill ≤16 KiB), and the knowledge base's folder within its limits
     (0.7.0 above);
     holding the schemas to `link-v1.md` §6's restricted profile waits for `link-v1` to freeze;
  4. the descriptor claims none of the spec's negative folders (as `validate-descriptor`);
  5. with `--foundation`: `built_on{id, version, verified}`, verified only when every file the
     foundation places this release places alike (destination and digest);
  6. with `--previous`: `code_changed`, every placed code file (`.dll .so .dylib .jar .lua .py
     .js .exe .asi .pyd .pyc`) new or changed;
  7. `loaders`: each game file `none`, `allowlisted` (a loader's name whose digest `--loaders`,
     the catalogue's `loaders[]`, lists as off by default) or `other` (a notice,
     `loader-other`). Labels only: the allowlist never permits what the manifest does not
     declare;
  8. `content`: the release's own animations, characters, art and audio against
     `[[integration.content]]` (`GiPackage::content`, above): every file by its bytes,
     coverage, the format of every GLB and `.gltf`, a game's archives one level deep, every
     bundle by the content catalogue's own code, the VRM licence gate and a licence for every
     part (a notice for `content-vrm-meta-unknown` and `content-archive-unscanned`); `content.parts` is what a
     catalogue entry's `content[]` carries (`sha256`, `licence_source`, `vrm_licence`: the
     schema's `contentPart`, nothing else), and `content.classes` what each glTF part is
     (`avatar`, `animation`, `plain`). A path declared twice is step 1's (`content-duplicate`).

  Given a bare `astra-gi.toml` instead of a zip, it makes the steps that need no zip and says
  so.
  `tests/goldens/astraplugins/` holds the spec's goldens at the pinned commit (`PIN`,
  `SHA256SUMS`; re-pin with `tools/vendor-astraplugins-goldens.sh`), and `tests/goldens.rs` and
  `tests/gi_probe.rs` hold the launcher and `check` to them (K17), every known disagreement in
  one list, `SPEC_DEFECTS_AT_PIN`.
- **`validate-descriptor`** is the lint of the engine descriptor specification
  (AstraPlugins `spec/games/engine-descriptor-v1.md` §5): the descriptor (TOML, JSON, or a
  foundation's `astra-gi.toml` holding `[integration.engine]`) parses, Pass B admits it, and it
  claims none of the spec's negative folders (empty, an exe alone, an exe among bare system
  DLLs, `steam_api64.dll` beside an exe), each detected with it alone — laid as the spec draws
  it and again wherever its rules look for a program (the folder `programs.at` names, holding
  each program its `ext` or `suffix` selects), each place asked with no hint and with Steam's
  hint naming its program (`descriptor-too-broad`, `reason=negative:<folder>`, `program`). With `--corpus`, every recording in
  the folder (below) is laid below `TMPDIR` and detected with the descriptor alone, with no hint
  and with the recording's own: claiming recordings labelled with two or more engines is
  `descriptor-too-broad`, `reason=two-engines` (`unknown` names no engine). The report gives its
  digest, `sha256(JCS(descriptor))`, a raw CRLF read as LF as in `check`; TOML that is not TOML
  1.0 (as in `check`) is `descriptor-invalid{reason=toml-1.0}` at step 1, its digest `null`. Its
  `mods` (the player's own mod loaders, spec §7; see
  [`docs/ENGINE-DESCRIPTOR.md`](docs/ENGINE-DESCRIPTOR.md)) is judged at step 1: everything
  wrong inside it is a finding, `mods-invalid` with its `field` (`mods.loader[1].root`) and the
  spec's `reason` (§7.9), as ingest refuses it, while steps 2 to 4 judge the rest as without it;
  a valid one's loaders are named in `descriptor.mods_loaders`. `check` refuses the same at
  step 2.
- **`capture`** records a real game folder as `astra.list-shape/1` (merged plan R29; the format
  and its replay are `tests/corpus/replay.rs`): every name, kind and size the detection walk and
  the reads near a program list — the walk's folders, then around each program and Steam's hint
  the folder, the three above it and two levels below each — links and FIFOs marked, never
  followed or opened; and only the bytes the rules read: a version header's first 4 KiB, a
  program-like file's first 4 and last 16 bytes. No other content, and no path above the game
  folder. It also records this build's answer for the folder, so a replay is held to it. The
  label defaults to the engine the built-in rules name (`unknown` when none does); `--appid`
  is recorded and, without `--hint`, gives the hint from Steam's `appinfo.vdf`. A recording over
  1 MiB is refused (`recording-too-large`) and nothing is written. Canary C1 replays every
  recording in `tests/corpus/recorded/` (real folders of a Steam library) against launcher 0.4.1;
  `AGL_C1_RECORDED=<folder>[:<folder>…] cargo test --test identity` replays your own captures the
  same way without committing them.

**The report** is one JSON object on stdout:

```json
{"schema": "astra.gi-probe/1",
 "tool": {"version": "0.9.1", "source_tree_sha256": "<hex>"},
 "subcommand": "compat", "verdict": "pass",
 "input": {}, "source": {}, "against": {"astra": {}, "launcher": {}},
 "steps": [{"step": 1, "check": "…", "status": "pass"}],
 "notices": [{"code": "consent-sheet-expected", "step": 6, "detail": "…"}],
 "findings": [{"code": "release-mismatch", "step": 2, "field": "integration.version",
               "detail": "…", "params": {}}]}
```

`verdict` is `pass` or `fail`; a step's `status` is `pass`, `fail`, `notice` or `skipped` (with
its `why`). `step`, `field` and `params` appear where they apply; a finding's `code` is the
launcher's or 0.2.7's own refusal code where one refused. **Exit 0**: no findings (notices
allowed). **Exit 1**: findings. **Exit 2**: a wrong command line or an unreadable file; the
report then carries `error: {code, detail}` instead, and nothing was concluded.

A release that uses something this launcher reads and 0.3.1 refuses as it parses the manifest
(`${astra_pack_inbox}`, `${astra_accessories}`, `${game_root}`, below) fails `compat` at step 1
with `needs-newer-astra` and `params.min_astra`: it must not reach the users of an older Astra, and
its catalogue entry needs that `min_astra` (`0.2.8` for `${astra_pack_inbox}`; `0.2.9` for
`${astra_accessories}`, which launcher 0.7.1, Astra 0.2.8's, refuses too; `0.2.10` for
`${game_root}`, which launcher 0.8.0, Astra 0.2.9's, refuses too — `compat` runs 0.3.1 only,
which refuses every placeholder it does not know, and names the first Astra that reads it).

## A game integration's own animation packs (0.5.0)

An integration may hand the desktop companion its own animation packs (astra-companion
`docs/animation-packs.md` §5 (b)): `.astrapack` archives under the `[[files]]` destination
`${astra_pack_inbox}`, which is `<user root>/inbox/packs/<integration id>/`. `<user root>` is the
companion's user root (`ASTRA_USER_PACK`, Astra's `<config>/companion/pack`), and only the caller
can name it: `plan_install_with_user_pack_root(…, Some(root))`, or `plan --user-pack-root <dir>`.
Without it such a plan is `pack-inbox-unavailable`; the launcher never guesses the folder.

```toml
[[files]]
from = "packs/**"                  # packs/peak-climb.astrapack
to = "${astra_pack_inbox}/"
```

- Only `.astrapack` files, straight in that folder, each read from an entry of the release that
  is itself a content-typed `.astrapack` (that name and a zip at offset 0, so the content check
  sees every pack the companion imports: declare it in `[[integration.content]]`); each one's
  `animpack.toml` (in exactly that letter case) says `[animpack] uid = "<integration id>/<name>"`,
  and the integration id is one the companion reads as a folder (`[a-z0-9._-]`, not dot-led).
  Otherwise `pack-inbox-invalid{reason}`, when the package is opened.
- The companion imports each pack and deletes its file, so Play never asks for one, and the
  ledger records them apart from the profile's files (`pack_inbox`; a ledger with packs is
  schema 5, which launchers 0.3.1 and 0.4.1 refuse).
- Uninstall removes a pack still waiting there with its digest and writes `<name>.remove` (the
  uid's `<name>`, not the archive's file name) into the same folder: the companion trashes the
  pack. An update that hands over the same pack (by uid, whatever its bytes or file name) writes
  none (the companion replaces it by its version); one that drops it does, and so does one that
  stops before its own ledger exists. A runner installed into two games shares one folder: each
  profile leaves a hold there (`.astra-launcher-<key>.holds`), and a pack another profile's live
  install holds is neither removed while it waits nor given a tombstone
  (`UninstallReport::pack_inbox`: `tombstones`, `held`, `removed`, `skipped`).
- Launcher 0.3.1 (Astra 0.2.7) refuses the placeholder (`unknown-placeholder`): a release that
  uses it needs `min_astra` 0.2.8, and `gi-probe compat` says so.

## A game integration's accessory packs (0.8.0)

An integration may bring things a game puts ON the desktop companion by id — armour, a hat
(astra-companion `docs/integration-packs.md` §1, §3): an accessory pack, placed under the
`[[files]]` destination `${astra_accessories}`, which is `<user root>/accessories/`, the same user
root as `${astra_pack_inbox}`'s (`--user-pack-root`). The engine reads
`<user root>/accessories/<pack>/accessories.toml` directly: placing the folder is the install, and
removing it is the uninstall. Without a root such a plan is `accessories-unavailable`.

```toml
[[files]]
from = "accessories/mc/**"         # accessories.toml, iron_helmet.glb, boots/iron_boot.glb
to = "${astra_accessories}/mc/"
```

- The destination is a pack folder, `${astra_accessories}/<pack>/` or
  `${astra_accessories}/<pack>/<file>`, `<pack>` an id the companion reads (`[a-z0-9._-]`, 1–64,
  not dot-led); several `[[files]]` entries may fill one pack, and a release may ship several packs.
- A pack holds `accessories.toml` (at most 256 KiB; TOML with `schema = 1` or newer, and
  `[[items]]` whose every `file` is a relative `.glb`/`.vrm` path placed in the same pack, spelled
  exactly so) and the models those items name — `.glb` or `.vrm`, at most 16 MiB each, each read
  from an entry of the release that is itself a glTF binary of that extension (declare it in
  `[[integration.content]]`). Nothing else: a file no item names, a dot-led name, or a toml
  anywhere but the pack's top is refused, `accessory-pack-invalid{pack, file, reason}`, when the
  package is opened. Bones, offsets and the rest are the companion's to judge when it loads the
  pack.
- A pack folder that exists and is not this integration's (the person's own, a Studio import,
  another integration's) is never written into: `accessory-pack-taken{pack}`, at plan. An update
  of the same integration replaces its own files, and removes one it no longer ships while it
  still has our digest.
- The models are written first and `accessories.toml` last, each through a dot-led temporary file
  and a rename, so the companion never reads a toml naming a model not there yet. The ledger
  records the packs apart from the profile's files (`accessories`; a ledger with packs is schema
  6, which every older launcher refuses rather than uninstall leaving them on her).
- A runner installed into two games shares one pack folder: each profile leaves a hold there
  (`.astra-launcher-<key>.holds`, which the companion never reads). An uninstall leaves a pack
  another profile's live install holds; the last one removes every file that still has our digest
  (one the person changed stays), then the folder once it is empty
  (`UninstallReport::accessories`: `removed`, `kept`, `held`, `packs_removed`, `skipped`). A
  folder something stays in keeps a hold that names the integration
  (`.astra-launcher-left.holds`), so a later install of it takes the folder back. An update
  removes a model it no longer ships only after its own `accessories.toml` is in place.
- The pack folder is claimed by creating it, so two integrations installing one pack id at once
  never both write into it. An `accessories` folder that is itself a link or a junction is refused
  (`path-escapes{reason=accessories-folder-is-a-link}`).
- Every launcher before 0.8.0 refuses the placeholder (`unknown-placeholder`): launcher 0.7.1 is
  Astra 0.2.8's, so a release that uses it needs `min_astra` 0.2.9, and `gi-probe compat` says so.

## Files at the game's install folder: `${game_root}` (0.9.0)

`${game}` is the folder of the game's program; many games keep it deeper than their install
folder (Cyberpunk 2077: `<install>/bin/x64/`; The Witcher 3: `<install>/bin/x64_dx12/`) and read
mods at the top (`<install>/red4ext/plugins/`, `<install>/mods/`). `${game_root}` names the
install folder itself — `GameTarget::dir`, the folder the caller scans (for Steam,
`steamapps/common/<installdir>`); Astra passes nothing new.

```toml
[[game_files]]
from = "mods/modAstra/content/blob0.bundle"
to = "${game_root}/mods/modAstra/content/blob0.bundle"
```

- It goes exactly where `${game}` may: a `[[game_files]]` destination, under the same rules (the
  path jail, a link on the way refused, a player's file backed up and put back — `replace` — for
  Astra's own integrations and `foreign-file` for a community one, the community folder rule read
  from the install folder: `${game_root}/<name>` or `${game_root}/<id>/…`). A community
  integration's own `<id>` folder, below `${game}` or `${game_root}`, is claimed whole: it must be
  absent or already its own (`game-folder-taken{folder}`, in any letter case), since an id may be a
  folder the game has (Cyberpunk 2077's `r6`, Palworld's `Pal`). Never a `[[files]]`
  destination (`path-escapes{reason=files-go-into-the-profile}`) and never a launch argument,
  environment value or `[[config_writes]]` value
  (`unknown-placeholder{name=game_root, reason=a-game-files-destination-only}`).
- The program's folder is always inside the install folder: one reached through a link out of it
  is refused before anything is planned (`path-escapes{path, reason=program-outside-game-root}`).
  Uninstall and the restore refuse it too, where 0.8.0 went ahead in such a folder.
- **One file, one spelling.** A `${game_root}` path that lies in the program's folder (compared on
  disk, never by spelling) is that `${game}` file: the plan and the ledger record it below the
  program's folder, as before. Anything else is recorded as `${game_root}/<path>`
  (`GameFileAction::rel_path`, `LedgerGameFile::rel`, `UninstallReport`'s lists), and the plan
  names the folder (`InstallPlan::game_root`; absent when no file is there, so such a plan
  serialises as 0.8.0's). A package naming one file both ways is
  `manifest-invalid{key=game_files, detail}`.
- A ledger with a `${game_root}` file is schema 7: an older launcher would look for it below the
  program's folder, find nothing, and leave it in the game at uninstall, so it refuses the ledger
  (`schema-too-new`) instead. So is one with a file recorded as a known loader's (below). Its backups go below `astra-launcher-backup/game-root/`.
- Every launcher before 0.9.0 refuses the placeholder (`unknown-placeholder`): launcher 0.8.0 is
  Astra 0.2.9's, so a release that uses it needs `min_astra` 0.2.10, and `gi-probe compat` says so.

## A RED4ext the player already has is shared (0.9.0)

Like another mod manager's Doorstop, a loader the player installed themselves is shared rather
than refused or replaced: one table of known loaders (`src/known_loader.rs`) — Doorstop as
before, and RED4ext (Cyberpunk 2077's plugin loader: `winmm.dll` beside the program loads
`<install>/red4ext/RED4ext.dll`, which loads `<install>/red4ext/plugins/`).

```toml
[[game_files]]
from = "winmm.dll"
to = "${game}/winmm.dll"
[[game_files]]
from = "red4ext/RED4ext.dll"
to = "${game_root}/red4ext/RED4ext.dll"
[[game_files]]
from = "AstraRED4/AstraRED4.dll"
to = "${game_root}/red4ext/plugins/AstraRED4/AstraRED4.dll"
```

- Shared when BOTH: the `winmm.dll` beside the program is RED4ext's loader for the program's
  machine — a PE image whose version resource's `FileDescription` names RED4ext ("The loader for
  RED4ext.", as RED4ext's own build writes it) — and `${game_root}/red4ext/RED4ext.dll` is a file
  (no link on the way). The package's own `winmm.dll` must be RED4ext's loader too. Then its
  `winmm.dll` and `RED4ext.dll` are `share-loader` (never written, backed up or removed; their
  digests not pinned) and only the plugin is placed. Which RED4ext version is not the launcher's
  question: RED4ext refuses a plugin built for another one itself.
- Without a RED4ext, the package's loader files are placed as ours and removed at uninstall, as any
  game file. A `winmm.dll` that is not RED4ext's, or RED4ext's loader with no `RED4ext.dll`, is
  `foreign-loader{file}` as before. A package ships RED4ext only with BOTH files (its loader, which
  must be RED4ext's, and `RED4ext.dll`): one with a `winmm.dll` alone is never shared with anybody's
  RED4ext.
- The plan records which files are RED4ext's (`GameFileAction::loader`, `LedgerGameFile::loader` =
  `red4ext`; absent for every other file — a Doorstop is judged by its bytes as before), and Play
  and uninstall read that record, never the file's name again.
- **Ours stays while their plugins load through it.** At uninstall, a RED4ext we placed stays —
  both files, listed in `kept` with `kept_reasons` = `serves-other-plugins` — once
  `${game_root}/red4ext/plugins/` holds anything that is not one of the install's own plugin
  folders (the player's ArchiveXL, TweakXL…), or once one of the two is no longer ours. Never one
  without the other.
- Play checks the player's RED4ext is still whole: its loader gone or no longer RED4ext's, or
  `RED4ext.dll` gone, is `shared-loader-changed{file=winmm.dll}`. A RED4ext the player installs
  over ours (both files) is theirs from that Play on, and uninstall leaves it.
- **The plugin's folder is claimed.** A folder the package's files go in directly below a known
  loader's plugin folder (`${game_root}/red4ext/plugins/<name>/`) that exists, in any letter case,
  and is not this integration's (no file of its installed ledger below it, no hold of it inside)
  is `game-folder-taken{folder}` (the folder as the plan spells it); the install claims it by
  creating it. The last uninstall removes the folder once nothing is left in it; one something
  stays in (a file the plugin wrote) keeps `.astra-launcher-left.holds` naming the integration, so
  a later install of it takes the folder back and no other integration's can — the accessory
  packs' rule, one helper for both (`companion_root`). A link on the way is never acted through.

## 0.9.1: three leftovers of 0.9.0

- `shared-loader-changed` carries `loader` (`doorstop` or `red4ext`, from the file's recorded
  `loader`). `doorstop` keeps today's words (the Doorstop proxy shared with another mod manager
  cannot take this integration's launch options). `red4ext`: the RED4ext the player has changed
  since the install, so the game was not started without its plugins: the loader beside the
  program is no longer RED4ext's (or not for the program's architecture), or `RED4ext.dll` is
  gone. `file` is unchanged.
- Uninstall removes the folders a removed `${game_root}` file leaves empty, walking up and
  stopping at the first folder that holds anything, at the program's folder, and at
  `${game_root}` (never removed). Never through a link. A claimed folder keeps its own
  leave/hold rule. The ledger does not record which folders existed before the install, so
  "empty now" is the rule. `${game}` files' folders are left as 0.8.0 left them.
- A claimed folder that exists in another letter case (case-sensitive file systems) is written
  into: the plan and the ledger spell the on-disk folder, and no second folder of the package's
  spelling appears. Windows and Wine see one folder: nothing changes there.

## Astra Link's file rewritten for a running game (unreleased)

- **For Astra (the library):** `relink(profile, &LinkFile)` writes `<profile>/link/astra-link.json`
  for a game that is already running, when the daemon that minted its Play's token restarted
  while the game ran (that token and its port are gone). It writes by `launch_with_link`'s rules:
  under the profile lock, through the `link` folder held open (made when missing; a link or a file
  named `link` refuses, `path-escapes`), a link or a folder at the file's name refused
  (`path-escapes`), atomically through a temporary file in `link/`, `0600` on Unix. No plan, no
  check of the game, nothing started.
- **For a game integration's author:** a Link-capable integration that rereads the file while the
  game runs (after its socket closes or a token is refused) reaches the restarted Astra with the
  new `url` and `token`. The file's JSON is unchanged.

## A modular Unreal game is detected (unreleased)

A game built modular (its engine and its project as separate libraries) runs the engine's own
program: Satisfactory's `Engine/Binaries/Win64/FactoryGameSteam-Win64-Shipping.exe`. Every rule
skipped `Engine/`, so detection found the project's paks and no program, and Astra said the
game's program was not found. The built-in Unreal descriptor's new rule takes a
`-Win64-Shipping.exe` in exactly `Engine/Binaries/Win64/` when the build's module list
`<stem>.modules` sits beside it (UnrealBuildTool writes it for a modular build only), at High
confidence, with the module list as `evidence`. Canary C1's declared exception
`unreal-modular` (`tests/corpus/divergence.txt`).

## Safety rules the code enforces

- **Verified input.** A zip is used only when its SHA-256 matches the one the caller expects.
  A game file the manifest pins by digest must match it too.
- **One archive to every reader.** Before anything is read out of a zip, it must read the same
  through its central directory (zip 9's way) and through its local headers (a streaming
  reader's, a catalogue ingest's): every local header agrees with its record, the entries run
  from offset 0 to the central directory with not one byte before, between or after them, no
  Unicode Path field renames an entry, every non-ASCII name is flagged UTF-8, every deflate
  stream ends exactly where its record does with the declared size and CRC, a data descriptor
  sits, signed, exactly at its entry's end, and a stored entry with one holds no descriptor
  signature in its data. Otherwise
  `zip-inconsistent` ("zip cloaking"; `src/zip_consistency.rs`, AstraPlugins'
  `testdata/zip-cloaking/` vectors, vendored at the pinned commit in
  `tests/goldens/astraplugins/`).
- **The zip.** At most 256 MiB compressed, 1 GiB uncompressed (counting what an install unpacks
  of every pack inside it for the companion too, each held to the same rules; the content check
  holds each bundle and archive inside it to the content catalogue's own limits), 20 000
  entries. Symbolic links,
  absolute paths, `..`, drive letters, encrypted entries and duplicate names are refused
  outright, whether the manifest names them or not. Only the files the manifest names are
  extracted, and an entry is never read past the size it declares.
- **The manifest.** An unknown key in a section that acts (`[target]`, `[[files]]`,
  `[[game_files]]`, `[launch]`, `[[config_writes]]`, or a new top-level section) is refused, so a
  newer feature is never silently ignored. A newer schema is refused with its own code.
- **The path jail.** Files go only to `${profile}/…`, `${game}/…` (the exe's folder) and
  `${game_root}/…` (the install folder that holds it), and an
  integration's own animation packs to `${astra_pack_inbox}/` (the companion's inbox) and its
  accessory packs to `${astra_accessories}/<pack>/`, both below a user root the caller names
  (absolute, local, judged by its text as Windows reads it on every machine, never overlapping
  the game),
  relative, with no `..`, no drive or stream colon and no Windows device name. The jail is checked
  again on disk: parent folders are created one by one, a link anywhere on the way is refused,
  and the resolved folder must still be inside the root. Every write is a temporary file plus a
  rename. `[[config_writes]]` may only write inside the profile; a caller's variable can never
  choose a path.
- **Beside the exe.** A file already there with our digest is reused and never rewritten. A
  `doorstop_config.ini` or `ReShade.ini` (any letter case) we did not write is left as it is, and
  uninstall neither removes nor restores it: ReShade rewrites its INI while the game runs, so
  ours becomes the user's settings the first time it is saved. A foreign `winhttp.dll`,
  `version.dll`, `dxgi.dll` or `d3d11.dll` is another mod loader, and it is never replaced. When
  it is a Unity Doorstop that loads into the game's process (same PE machine as the exe) and
  understands every `--doorstop-*` option the manifest's launch passes — an option that switches
  it on and one that names the target, so the command line alone decides what it loads — it is
  **shared** (`share-loader`): the game runs through it, it is never written, backed up or
  removed, and Play checks again that the one there then still does the job rather than pinning
  its digest, since the mod manager that owns it (r2modman, Thunderstore Mod Manager) relinks it
  whenever it likes (the same holds for a `reuse-known-proxy` loader, one that was there before
  us with our very bytes). A Doorstop 3 proxy (Thunderstore's BepInExPack 5.4.2100) is shared
  too: a plain Play speaks the manifest's options in its generation (`--doorstop-enable`,
  `--doorstop-target`), and a manifest with a CLR option, which Doorstop 3 lacks, is not shared
  with it. A Doorstop 3 host calls `*:Main` of its target, which BepInEx 5.4.23's preloader (a
  Doorstop 4 build) has not, so a v3 launch is pointed at the entry shim `Astra.Doorstop3Entry.dll`
  (`assets/doorstop3-entry/`), written beside the preloader in the profile and removed at uninstall;
  a target outside the profile, or one that is not `BepInEx.Preloader.dll`, is
  `doorstop3-entry-refused`. Gone: `needs-reinstall`, and installing again adds ours. Still there
  and no longer able: `shared-loader-changed` (installing again would answer `foreign-loader`,
  so Play does not send the person there). r2modman and Gale copy their profile's proxy and
  `doorstop_config.ini` over the ones WE added at every modded start, and ReShade saves the
  player's settings into the `ReShade.ini` we added: Play then records the proxy as shared when
  the one there does the job (`shared-loader-changed` when it does not; only for an integration
  that launches through Doorstop, so a changed ReShade `dxgi.dll` of ours is `needs-reinstall`),
  and a changed `doorstop_config.ini` or `ReShade.ini` we added or found with our very bytes as
  theirs (`keep-existing`, never rewritten), each with
  the digest there now, so uninstall leaves them and Play never asks for an install that would
  only write ours back. A Doorstop config that is theirs is kept out of the session by the
  options below; `ReShade.ini` has no say in those. Any other file we added that changed, or
  that is gone, is `needs-reinstall`. This is how those
  managers run every profile through one proxy, and it puts no new code into the game: Windows
  loads that DLL on every start of the game anyway. A foreign proxy that cannot do the job is
  refused (`foreign-loader`). Any other existing file is backed up into the profile
  and replaced. Uninstall removes or restores a file only while it still has our digest; a file
  the game updated since is the game's.
- **Someone else's BepInEx.** A BepInEx installed by hand after ours puts the very same
  `winhttp.dll` there, so a digest cannot tell whose it is. The ledger therefore keeps, for each
  Doorstop proxy we add, what sat beside it before Astra first added it (`loader_baseline`: the
  `doorstop_config.ini`'s digest and the `BepInEx/core` names, carried unchanged by every update).
  Uninstall leaves our proxy (and says so in `kept`) only when something not in that baseline and
  not ours sits beside it: another `doorstop_config.ini`, or a `BepInEx/core` name. A BepInEx the
  person had switched off before we came is in the baseline, so our proxy never stays behind for
  it; one they switch back on (its config changed) does run through ours, and keeps it. Under
  Proton the Wine override that loads a kept proxy stays too (`proton_overrides_kept`). An update
  removes our proxy and places the new one, so it stays our `add`; an install that fails takes
  back what it placed, unless another loader runs through it. A ledger from before 0.3.1 has no
  baseline: then every config and `BepInEx/core` entry that is not ours counts as theirs.
- **Their loader switched off.** A plan that would ADD our Doorstop beside a mod loader of the
  person's is refused. Another Doorstop in that folder under another name (BepInEx as
  `version.dll` or `winmm.dll`, judged by its bytes) is `foreign-loader`, naming it. A
  `doorstop_config.ini` we do not write that switches Doorstop on with a target that exists is
  `switched-off-loader`: a mod loader the person switched off by removing its proxy, whose mods
  ours would load again on every plain start of the game. The file is read as Doorstop reads it
  (`GetPrivateProfileString`: a missing `enabled` is `true`, a missing target `Doorstop.dll`); a
  relative target is looked up below the game's folder in any letter case, an absolute one
  through Proton's drive letters. A target that cannot be looked up counts as there: the check
  fails closed, with a refusal the person can lift by switching that file off. A target that is
  not there (r2modman's and Thunderstore Mod Manager's file names one in their own profile)
  loads nothing and is no reason to refuse. Windows and Proton only: a native Linux game loads no
  proxy. A proxy of ours already there (an update) changes nothing about how the game starts, and
  is not refused.
- **Doorstop's settings in the session.** A launch whose manifest passes Doorstop 4's
  `--doorstop-enabled` and `--doorstop-target-assembly` also passes
  `--doorstop-mono-debug-enabled false` and `--doorstop-mono-debug-suspend false`, so a
  `doorstop_config.ini` that is not ours cannot hold the game at a debugger. When the config where
  the game starts is not our own unchanged one, it also passes
  `--doorstop-boot-config-override <exe name>_Data/boot.config`: the game's own file, relative to
  the working folder exactly as Doorstop compares it, which it then redirects to itself. Not
  otherwise, since on 4.3+ naming an existing file switches Doorstop's file-open hooks on for the
  whole session. None of these is passed when the manifest sets it, and none is asked of a shared
  loader: each value is Doorstop's own default, and a Doorstop that does not know an option
  ignores it and reads no such setting from its file either (boot-config came to both in 4.3).
  `dll_search_path_override` is left to that file: it has no neutral value (the game's own
  `Managed` folder is not one: Doorstop would then load each assembly from disk instead of the
  bytes the game hands Mono). These are the launcher's, not the integration's: the plan's
  `launch_args` stay the manifest's. Every argument is one argv element, never a shell string: a
  path with spaces is one element and carries no quotes (Rust quotes it for `steam -applaunch` on
  Windows just as r2modman and Thunderstore Mod Manager do).
- **Steam's appinfo.** `appinfo.vdf` is someone else's binary file, often 100+ MB: it is read
  buffered, skipping to the one app by its size fields, with every length and the nesting depth
  bounded; anything corrupt answers `None`, never a panic. What it names is only a hint, which
  detection checks against the folder (relative, no `..`, no link on the way).
- **Anti-cheat.** A game folder carrying EasyAntiCheat, BattlEye, GameGuard, XIGNCODE, HoYoverse
  protection, EA Javelin, ACE (Anti-Cheat Expert), EQU8 or Denuvo Anti-Cheat (one table of names,
  `ANTI_CHEAT_SIGNATURES`) is refused, and so is a manifest whose `anti_cheat` is not `"none"`.
  So is a game a marker of the signed catalogue's `anticheat[]` names
  (`EngineSet::with_anti_cheat_markers`: a folder, a file, or a service whose image is in the
  game's folder; `listed-anti-cheat`), and, on Windows, one whose folder a kernel-mode driver
  service is installed from (`kernel-anti-cheat`; a system-wide driver elsewhere ties to no
  game). These apply to every game, whatever engine detection found, and are checked before the
  engine; every code is `ANTI_CHEAT_CODES`. **Play asks them all again** (0.5.2): `prepare_launch`
  takes the caller's `EngineSet` (the catalogue's markers as they are at Play; a caller holding no
  catalogue, such as the command line, passes `EngineSet::empty()`, and the signatures and kernel
  drivers are checked all the same) and refuses `anti-cheat{kind}` exactly as planning does,
  through the one gate both ask, once the game is the install's own and before anything about the
  install itself, writing nothing. A game that gained an anti-cheat after it was installed (an
  update added one, a driver was installed) never starts with the integration. For a Steam app
  the programs its launch entries name (`launch_programs`: every entry of a game's kind for the
  game's OS, in every `appinfo.vdf` read for VAC; an entry tied to beta branches only when the
  app's manifest says it is on one of them, `steam_app_branches`, the `BetaKey` under
  `UserConfig` or `MountedConfig`, and every one when no manifest is found) are held to the same
  names and markers
  (`anti_cheat_in_paths`): Steam rewrites them before it downloads an update, so an update that
  points the game at `start_protected_game.exe`, `EAAntiCheat.GameServiceLauncher.exe` or a
  `BEService*.exe` is refused as that anti-cheat before its files land (one pass over each
  file, about 40 µs for this desk's 2 MB `appinfo.vdf`). And Play refuses `game-update-pending`
  while Steam has an update for the game it has not finished (the app's `StateFlags` in its
  library's `appmanifest_<appid>.acf`, `steam_app_state`, carry an update bit,
  `STEAM_UPDATE_STATES`; never "fully installed", a stale "app running", a validation or a
  leftover byte count; the library is looked up from the game folder as the caller names it
  before the folder resolved, so a library folder linked to another disk is still in its
  library): Steam would install it before it starts the game, so what Play checked
  would not be what starts. `launch` asks the anti-cheat gate (with the caller's markers then)
  and Steam's state again, under the profile lock, right before it spawns; a refusal there starts
  nothing and writes no play-arm. An update Steam has not learned of when it is asked to start
  the game is not seen (docs/ENGINE-DESCRIPTORS-DEBT.md row 56). A Steam app is also refused
  (`anti-cheat`, kind `valve-anti-cheat`) when Steam's `appinfo.vdf` lists store category 8 ("Valve
  Anti-Cheat enabled") in its `common/category`, at plan time and again at every launch. Steam's
  other store categories are read too (`store_categories`, `online_game`: Online PvP 36, PvP 49,
  MMO 20), but never refuse here: an online game is the frontend's offer rule. EVERY
  appinfo that answers is read (`GameTarget::steam_appinfo`, then every Steam install), and any
  one flagging VAC refuses. The game counts as checked only for a TRUSTED appid: the caller's, or
  the one the game folder proves through its library's `steamapps/appmanifest_*.acf` whose
  `installdir` is this folder (both present and different: `game-mismatch`; for a folder several
  apps share, such as GoldSrc's `common/Half-Life`, the caller's appid must be one of them). The integration
  manifest's `steam_appid` can only refuse (a mismatch, or that app is VAC), never clear. When no
  trusted appid is known or nothing answers, the plan is not refused on that ground alone, but
  `InstallPlan::vac_checked` is false, it warns `vac-unchecked`, and `install` refuses with
  `vac-unchecked` unless the caller passes `Accept { vac_unchecked: true }` (the CLI's
  `--accept-vac-unchecked`; `--yes` alone does not cover it). The ledger records that acceptance;
  a launch whose check is still unread is refused without it. A launch is also refused unless the
  game folder and program are the ones the ledger recorded.
- **Proton.** Every Wine DLL override in `[launch].proton_dll_overrides` (as many as the game
  needs, e.g. `{ dxgi = "n,b", d3d11 = "n,b" }`) goes into `<prefix>/user.reg`, in the game's own
  `AppDefaults\<exe>\DllOverrides` section only, in key order, in one atomic write with every
  other byte kept; what was there before is recorded per DLL and put back on uninstall. The
  ledger learns of the change before `user.reg` is written, and `user.reg` is read back after.
  Two spellings of one prefix (`~/.steam/steam/...`, `~/.local/share/Steam/...`) are one prefix
  (canonical path); records of another prefix or section are kept and restored too, and
  a value counts as the launcher's only through its own record of that prefix, section and DLL:
  a user's identical value is recorded and restored as theirs. Nothing is applied or restored
  while a wineserver serves the prefix (`game-running`, reason `wineserver`: a `wineserver`
  process in `/proc` whose working directory is `server-<dev>-<ino>` of the prefix, which also
  finds one with a private `/tmp`), since Wine writes its registry back over the file when it
  exits. It fails closed: an unreadable `/proc`, or a `wineserver` of this user whose working
  directory cannot be read, counts as running. A ledger with several records is written as schema 2, which
  an older launcher refuses with `schema-too-new`. A Steam
  launch carries no environment, so the registry is the mechanism; the plan also shows the same
  set as one `WINEDLLOVERRIDES` value (`d3d11=n,b;dxgi=n,b`, same order) for anyone who has to
  paste it. A DLL name is a bare name (letters, digits, `_ - .`, starting with a letter or digit,
  at most 64), never a path, and a name may appear once whatever its letter case; a value is one
  of `native`, `builtin`, `native,builtin`, `builtin,native`, their one-letter forms, or empty
  (disabled). Nothing is installed, launched
  or uninstalled while a process with the game's exe name runs (a best-effort check).
- **The ledger.** `<profile>/astra-launcher-ledger.json` records every file placed, its digest
  and what it replaced. It is written before the first file is placed, under a file lock; an
  install that fails or is cancelled is rolled back. Install re-plans under the lock and refuses
  with `plan-stale` when the game folder changed since the plan was shown. A ledger is written as
  the lowest schema that carries it (3 when a loader is shared) and its schema is read before its
  shape, so from this version on a ledger newer than the launcher is `schema-too-new` rather than
  a parse failure.
- **The play-arm file.** `launch` writes `<profile>/play-arm.json` atomically, under the profile
  lock, immediately before it asks Steam to start a game:
  `{"schema":1,"appid":<steam appid>,"started_unix_ms":<ms since the UNIX epoch>}`. Steam starts
  the game, so this is how the runner tells a start Astra asked for (and when) from any other.
  `started_unix_ms` is when Astra asked, not when the game's process started (Steam may update
  the game first, an update it did not know of when asked). `prepare_launch` writes none, so a
  refusal between the two leaves no fresh arm;
  a failed write fails the launch before anything starts, and a failed spawn puts back what was
  there. A game without a Steam appid gets none. It is not a file of the ledger's, uninstall
  leaves it (removing the profile folder is the caller's; the one deletion is
  `remove_play_arm_if_older`, below), and like the ledger, its lock and the
  backups its name is reserved: no manifest file may be named `play-arm.json`. Known gap, shared
  by all four names: a Windows 8.3 short name (`PLAY-A~1.JSO`) is not recognised as one of them.
  `remove_play_arm_if_older(profile, decided_unix_ms)` (0.4.1) is the one way to take an arm
  away: under the profile lock, read without following a link or waiting on a FIFO, removed only
  when its `started_unix_ms` is older than `decided_unix_ms`; a link in its place (on Windows a
  directory link or junction too) is removed as a link. An arm it cannot parse stays (`false`);
  one it cannot read for any other reason is an error, never a silent `false`.
- **What Play records.** It is written to the ledger last, once nothing can refuse the Play any
  more: a refused Play records nothing. Uninstall keeps the Proton override that loads a shared
  proxy (`share-loader`) still beside the game, as it does for a proxy kept for another loader.
- **Nothing runs.** The launcher never elevates, never runs a program from a package, and passes
  launch arguments as an argv array, never through a shell.

## Building and testing

```
cargo build
cargo test        # every fixture is built by the tests; the first build fetches launcher
                  # 0.4.1 (main 73bf11e), the dev-dependency canary C1 compares against
cargo test --all-features   # also gi-probe and its tests (canary K4); what scripts/release.sh runs
```

## Verifying a release against what Astra compiles in

Astra does not bundle a binary of this crate: `astra-daemon/Cargo.toml` pins it as a
git dependency by commit (`rev = "<sha>"`), and Cargo builds it into the daemon from source at
that exact commit. So the comparable thing between "what Astra built" and "what GitHub built
from source" is not a binary hash — it's a hash of the **source tree**, which anyone can
recompute from a clone.

Every build computes `SOURCE_TREE_SHA256` (`build.rs`, see its doc comment for the exact
algorithm) and bakes it in:

```
astra-game-launcher --version
# astra-game-launcher 0.9.1 (source tree sha256 <hex>)
```

Astra's own release notes / About screen show the same hash for the commit it pinned. A GitHub
release of this repo (`scripts/release.sh`) publishes it too, alongside the commit SHA, so three
things can be compared: the hash Astra shipped with, the hash the tagged release published, and
a hash you compute yourself. Recompute it from a clone of a tag with one line (requires `git`
and `sha256sum`; `scripts/tree-hash.sh` is this same command, runnable against any directory):

```bash
V=0.9.1 REPO=https://github.com/mihailinl/astra-game-launcher
rm -rf /tmp/astra-gl-verify && mkdir -p /tmp/astra-gl-verify && \
git clone --quiet --depth 1 --branch "v$V" "$REPO" /tmp/astra-gl-verify/src && \
cd /tmp/astra-gl-verify/src && git archive "v$V" | tar -x -C /tmp/astra-gl-verify && \
cd /tmp/astra-gl-verify && \
find . -mindepth 1 \( -name .git -o -name .cargo-ok -o -name target \) -prune -o -type f -print \
  | sed 's|^\./||' | LC_ALL=C sort \
  | while IFS= read -r f; do sha256sum -- "$f"; done | sha256sum | cut -d' ' -f1
```

If that hex matches the `SOURCE_TREE_SHA256` the release published (and the one Astra's build
shows for the commit it pinned), the three agree: what you cloned, what the tag names, and what
got compiled in are the same bytes.

**A local edit and the build not noticing:** `build.rs` watches every top-level file and
directory that existed at the last build (so any edit inside `src/`, `tests/`, `docs/`,
`examples/`, … is always picked up). The one case it cannot see is a brand-new file or directory
dropped directly at the repo root — nothing was watching that spot before it existed. If
`--version` still shows the old hash after adding one, run `cargo clean -p astra-game-launcher`.

## License

[Mozilla Public License 2.0](LICENSE).
