// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A mod loader the player already has beside the game, shared instead of refused: the package's
//! own copy of it is not written ([`crate::GameAction::ShareLoader`]), Play checks the player's
//! still does the job, and uninstall leaves it exactly as it is. The one table, [`KnownLoader`]:
//!
//! - **Doorstop** ([`crate::doorstop`]): another mod manager's Unity Doorstop proxy, by any
//!   hijack-loaded name, shared when it honours every Doorstop option the launch passes — judged
//!   from its bytes against ours ([`crate::doorstop::stands_in`]).
//! - **RED4ext** (0.9.0; WopsS/RED4ext): Cyberpunk 2077's plugin loader. Its loader
//!   `winmm.dll` beside the program finds the game's install folder from the program's path and
//!   loads `<install folder>/red4ext/RED4ext.dll`, which loads every plugin in
//!   `<install folder>/red4ext/plugins/`. Shared when BOTH: the `winmm.dll` beside the program is
//!   RED4ext's loader ([`is_red4ext_loader`]) for the program's machine, and
//!   `${game_root}/red4ext/RED4ext.dll` is a file. Then the package's own `winmm.dll` and
//!   `RED4ext.dll` there are shared, and only its plugin is placed. Ours must be RED4ext's loader
//!   too, as with Doorstop: a package shipping another `winmm.dll` never stands in for theirs.
//!   Which RED4ext version: not the launcher's question — RED4ext refuses a plugin built for
//!   another one itself.
//!
//! **Recorded at plan time** (`GameFileAction::loader`, `LedgerGameFile::loader`): a file of a
//! package that ships RED4ext — its loader AND RED4ext itself — is recorded as RED4ext's, and Play
//! and uninstall read that record, never the file's name again (a Doorstop may go by `winmm.dll`
//! too). Doorstop is not recorded: launchers before 0.9.0 recorded nothing, and Play and uninstall
//! judge a Doorstop by its bytes as they always did, so such a plan and ledger stay byte for byte
//! 0.8.0's.
//!
//! **Uninstall keeps a RED4ext of ours that serves other plugins**: once
//! `${game_root}/red4ext/plugins/` holds anything that is not one of the install's own plugin
//! folders (the player's ArchiveXL, TweakXL…), RED4ext is theirs to keep: both files stay (in
//! `kept`, [`KEPT_SERVES_OTHER_PLUGINS`]), never one without the other ([`keep_red4ext`]).
//!
//! A known loader may name a **plugin folder** ([`KnownLoader::plugins`]): a package's files in a
//! folder directly below it are claimed whole ([`crate::game_folders`]).

use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::digest::sha256_hex;
use crate::doorstop;
use crate::error::Result;
use crate::game_dirs::GameDirs;
use crate::ledger::Ledger;
use crate::package::{GiPackage, PackFile};
use crate::paths::{Root, find_any_case};

/// A loader a player may already have, which an install shares rather than replaces; recorded on
/// a game file (`GameFileAction::loader`, `LedgerGameFile::loader`) for RED4ext's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KnownLoader {
    Doorstop,
    Red4ext,
}

impl KnownLoader {
    /// The word `shared-loader-changed`'s `loader` parameter carries.
    pub(crate) fn param(self) -> &'static str {
        match self {
            KnownLoader::Doorstop => "doorstop",
            KnownLoader::Red4ext => "red4ext",
        }
    }
}

/// RED4ext's loader, beside the program.
const RED4EXT_PROXY: &str = "winmm.dll";
/// RED4ext itself, below the install folder.
const RED4EXT_CORE: &[&str] = &["red4ext", "RED4ext.dll"];
/// RED4ext's plugin folder, below the install folder.
const RED4EXT_PLUGINS: &[&str] = &["red4ext", "plugins"];
/// What RED4ext's loader writes in its version resource's `FileDescription` ("The loader for
/// RED4ext.", `src/loader/Resource.rc` and `cmake/ConfigureResourceRc.cmake` alike).
const RED4EXT_MARK: &str = "red4ext";

impl KnownLoader {
    pub(crate) const ALL: [KnownLoader; 2] = [KnownLoader::Doorstop, KnownLoader::Red4ext];

    /// The plugin folder its plugins go in, below the install folder: each folder below it a
    /// package places files in is claimed whole ([`crate::game_folders`]).
    pub(crate) fn plugins(self) -> Option<&'static [&'static str]> {
        match self {
            KnownLoader::Doorstop => None,
            KnownLoader::Red4ext => Some(RED4EXT_PLUGINS),
        }
    }
}

/// The spelling ([`GameDirs::spelling`]) of a path below the install folder.
pub(crate) fn spelled(dirs: &GameDirs, below_root: &[&str]) -> String {
    let rel: Vec<String> = below_root.iter().map(|c| (*c).to_owned()).collect();
    dirs.spelling(Root::Install, &rel)
}

/// The spellings of RED4ext's two files: its loader beside the program, and itself.
fn red4ext_files(dirs: &GameDirs) -> [String; 2] {
    [RED4EXT_PROXY.to_owned(), spelled(dirs, RED4EXT_CORE)]
}

/// Whether `rel` (a spelling) is one of RED4ext's two files, in any letter case.
fn is_red4ext_file(dirs: &GameDirs, rel: &str) -> bool {
    red4ext_files(dirs)
        .iter()
        .any(|f| f.eq_ignore_ascii_case(rel))
}

/// Whether `bytes` is RED4ext's loader: a PE image whose version resource's `FileDescription`
/// names RED4ext. A cheap content check is enough: sharing only means the launcher does not touch
/// that file, and a file that merely claims the name loads nothing of ours.
pub(crate) fn is_red4ext_loader(bytes: &[u8]) -> bool {
    doorstop::pe_machine(bytes).is_some()
        && crate::engines::mods::pe::version_value_of_bytes(bytes, "FileDescription")
            .is_some_and(|d| d.to_ascii_lowercase().contains(RED4EXT_MARK))
}

/// The player's RED4ext, as it is now: the digest of the loader beside the program (from the bytes
/// judged), when it is RED4ext's for `exe_machine` and RED4ext itself is a file below the install
/// folder. `None` otherwise. Nothing is followed through a link.
fn red4ext_present(dirs: &GameDirs, exe_machine: Option<u16>) -> Option<String> {
    let proxy = find_any_case(dirs.exe(), &[RED4EXT_PROXY])?;
    let bytes = doorstop::read_proxy(&proxy)?;
    if !is_red4ext_loader(&bytes)
        || exe_machine.is_none()
        || doorstop::pe_machine(&bytes) != exe_machine
    {
        return None;
    }
    let core = find_any_case(dirs.root(), RED4EXT_CORE)?;
    let below = core.strip_prefix(dirs.root()).ok()?;
    // Every folder on the way a real folder, the file a real file.
    let mut cur = dirs.root().to_path_buf();
    for c in below.components() {
        cur.push(c);
        let m = std::fs::symlink_metadata(&cur).ok()?;
        if m.file_type().is_symlink() {
            return None;
        }
    }
    std::fs::symlink_metadata(&core)
        .is_ok_and(|m| m.is_file())
        .then(|| sha256_hex(&bytes))
}

/// Planning: whether the package ships RED4ext — a game file at RED4ext's loader's place that IS
/// RED4ext's loader, and one at RED4ext's own place. Only then are those two files RED4ext's
/// ([`loader_of`]), shared with the player's or placed as ours; a package with a `winmm.dll` alone
/// is no RED4ext, whatever that file is.
pub(crate) fn ships_red4ext(pkg: &GiPackage, dirs: &GameDirs) -> Result<bool> {
    let named = |want: &str| {
        pkg.game_files
            .iter()
            .find(|g| dirs.spelling(g.root, &g.rel).eq_ignore_ascii_case(want))
    };
    let (Some(proxy), Some(_)) = (named(RED4EXT_PROXY), named(&spelled(dirs, RED4EXT_CORE))) else {
        return Ok(false);
    };
    Ok(is_red4ext_loader(&pkg.read(&mut pkg.archive()?, proxy)?))
}

/// The known loader a package's game file spelled `rel` belongs to, as planning records it:
/// RED4ext's for its two files in a package that ships it (`red4ext`, [`ships_red4ext`]); `None`
/// otherwise (Doorstop is never recorded).
pub(crate) fn loader_of(dirs: &GameDirs, rel: &str, red4ext: bool) -> Option<KnownLoader> {
    (red4ext && is_red4ext_file(dirs, rel)).then_some(KnownLoader::Red4ext)
}

/// Planning: the digest of the file already at `path` — where the package's game file `f`, of
/// `loader` ([`loader_of`]), goes — when it is part of a known loader the player has that does
/// what ours was shipped to do: then it is shared, never written. `None`: not shared. `hijack`:
/// the name is one a loader hijack-loads by ([`crate::plan::LoaderPolicy::hijack`]): only then
/// is it asked as a Doorstop.
pub(crate) fn share(
    pkg: &GiPackage,
    f: &PackFile,
    loader: Option<KnownLoader>,
    path: &Path,
    dirs: &GameDirs,
    exe_machine: Option<u16>,
    hijack: bool,
) -> Result<Option<String>> {
    if loader == Some(KnownLoader::Red4ext) {
        let Some(proxy) = red4ext_present(dirs, exe_machine) else {
            return Ok(None);
        };
        let is_proxy = dirs
            .spelling(f.root, &f.rel)
            .eq_ignore_ascii_case(RED4EXT_PROXY);
        return Ok(if is_proxy {
            Some(proxy)
        } else {
            read_file(path).map(|b| sha256_hex(&b))
        });
    }
    if !hijack {
        return Ok(None);
    }
    let Some(theirs) = doorstop::read_proxy(path) else {
        return Ok(None);
    };
    let ours = pkg.read(&mut pkg.archive()?, f)?;
    let args = &pkg.manifest().launch.args;
    Ok(doorstop::stands_in(&ours, &theirs, exe_machine, args).then(|| sha256_hex(&theirs)))
}

/// A plain file's bytes (a link is never followed), at most [`MAX_SHARED_BYTES`].
fn read_file(path: &Path) -> Option<Vec<u8>> {
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let mut buf = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_SHARED_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    (buf.len() as u64 <= MAX_SHARED_BYTES).then_some(buf)
}

/// The most of a shared loader's file read to hash it (RED4ext's own DLL is a few MB).
const MAX_SHARED_BYTES: u64 = 64 * 1024 * 1024;

/// Play: whether the file of the install of `loader` (its record) — shared, reused, or ours
/// relinked — still does the job. RED4ext's: the player's RED4ext is still there
/// ([`red4ext_present`]); any other: `doorstop` of the proxy's bytes, as read now.
pub(crate) fn still_serves(
    dirs: &GameDirs,
    loader: Option<KnownLoader>,
    path: Option<&Path>,
    exe_machine: Option<u16>,
    doorstop: &dyn Fn(&[u8]) -> bool,
) -> bool {
    if loader == Some(KnownLoader::Red4ext) {
        return red4ext_present(dirs, exe_machine).is_some();
    }
    path.and_then(doorstop::read_proxy)
        .is_some_and(|bytes| doorstop(&bytes))
}

/// [`crate::UninstallReport::kept_reasons`]: a RED4ext we placed that the plugin folder's other
/// plugins (the player's) load through now.
pub const KEPT_SERVES_OTHER_PLUGINS: &str = "serves-other-plugins";

/// Uninstall: whether the RED4ext `ledger` placed stays — BOTH files, never one without the other
/// (a loader with no RED4ext, or RED4ext with no loader, is a broken RED4ext for the player):
/// RED4ext's plugin folder holds something that is not one of the ledger's own plugin folders (a
/// plugin the player installed through ours; a link or a file in its place counts too), or one
/// of our two files is no longer ours (the player put their own RED4ext over half of it).
/// `also_ours` (folders below the install folder, as components) are the ledger's third parties
/// that go with it or are carried over ([`crate::third_party`]): a plugin folder among them is
/// the ledger's own too, while one it keeps for another mod is someone else's.
pub(crate) fn keep_red4ext(dirs: &GameDirs, ledger: &Ledger, also_ours: &[Vec<String>]) -> bool {
    let ours: Vec<&crate::ledger::LedgerGameFile> = ledger
        .game_files
        .iter()
        .filter(|g| g.loader == Some(KnownLoader::Red4ext) && g.action == crate::GameAction::Add)
        .collect();
    if ours.is_empty() {
        return false;
    }
    let changed = ours.iter().any(|g| {
        GameDirs::checked(&g.rel)
            .and_then(|c| dirs.existing_target(&c))
            .ok()
            .flatten()
            .and_then(|p| crate::paths::file_state(&p).ok())
            .is_some_and(|s| {
                s != crate::paths::FileState::Absent
                    && s != (crate::paths::FileState::File {
                        sha256: g.sha256.clone(),
                    })
            })
    });
    if changed {
        return true;
    }
    let plugins = spelled(dirs, &[RED4EXT_PLUGINS[0], RED4EXT_PLUGINS[1], "x"]);
    let Ok(probe) = GameDirs::checked(&plugins) else {
        return false;
    };
    let dir = match dirs.existing_target(&probe) {
        Ok(Some(p)) => p.parent().map(Path::to_path_buf),
        Ok(None) => return false,
        // A link on the way: not ours to judge, so not ours to take away.
        Err(_) => return true,
    };
    let Some(dir) = dir else {
        return false;
    };
    let third = also_ours.iter().filter_map(|f| match f.as_slice() {
        [a, b, name]
            if a.eq_ignore_ascii_case(RED4EXT_PLUGINS[0])
                && b.eq_ignore_ascii_case(RED4EXT_PLUGINS[1]) =>
        {
            Some(name.clone())
        }
        _ => None,
    });
    let own: Vec<String> =
        crate::game_folders::claimed(dirs, ledger.game_files.iter().map(|g| g.rel.as_str()), None)
            .into_iter()
            .filter_map(|f| f.last().cloned())
            .chain(third)
            .collect();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return std::fs::symlink_metadata(&dir).is_ok();
    };
    entries.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        !own.iter().any(|o| o.eq_ignore_ascii_case(&name))
    })
}
