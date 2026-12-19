// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Folders below the game that one integration claims whole (0.9.0):
//!
//! - a folder directly below a known loader's plugin folder that its game files go in
//!   (`${game_root}/red4ext/plugins/<name>/`, [`crate::known_loader`]);
//! - a community integration's own folder, `${game}/<id>/` or `${game_root}/<id>/` (plan B §3's
//!   folder rule, `crate::plan::community_limits`). Its id may well be a folder the game already
//!   has (Cyberpunk 2077's `r6`, `archive`, `bin`; Palworld's `Pal`), so an existing folder is
//!   never taken for its own.
//!
//! A claimed folder that exists and is not this integration's — no file of its installed ledger
//! below it, no hold of it inside, and something in it but empty folders — is
//! `game-folder-taken{folder}`, compared in any letter case
//! (Windows and Wine see `ArchiveXL` and `archivexl` as one folder). The install claims it by
//! creating it; the last uninstall removes it once empty, or leaves a hold naming the
//! integration so that a later install of it takes it back: [`crate::companion_root`]'s one set of
//! rules for a claimed folder, the accessory packs' too. Never through a link.

use std::path::{Path, PathBuf};

use crate::companion_root::{LeftHold, claim_folder, held_by, leave_folder, take_back};
use crate::error::{LauncherError, Result, codes};
use crate::game_dirs::{DESTINATION, GameDirs, below_game_root};
use crate::known_loader::{KnownLoader, spelled};
use crate::ledger::Ledger;
use crate::paths::make_folders;

fn taken(folder: &[String]) -> LauncherError {
    LauncherError::new(codes::GAME_FOLDER_TAKEN).with("folder", folder.join("/"))
}

fn same(a: &[String], b: &[&str]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.eq_ignore_ascii_case(y))
}

/// The folders `rels` (spellings, [`GameDirs::spelling`]) place files in that are claimed whole,
/// as spellings' components, once each in any letter case: each a known loader's plugin folder's
/// child, and for a community integration (`community_id`) its `<id>` folder below either game
/// folder.
pub(crate) fn claimed<'a>(
    dirs: &GameDirs,
    rels: impl Iterator<Item = &'a str>,
    community_id: Option<&str>,
) -> Vec<Vec<String>> {
    let roots: Vec<Vec<String>> = KnownLoader::ALL
        .iter()
        .filter_map(|l| l.plugins())
        .map(|p| {
            // The spelling of a file two below it: what precedes those two is the folder's own.
            let mut probe: Vec<&str> = p.to_vec();
            probe.extend(["x", "y"]);
            let s = spelled(dirs, &probe);
            let mut comps: Vec<String> = s.split('/').map(str::to_owned).collect();
            comps.truncate(comps.len() - 2);
            comps
        })
        .collect();
    let mut out: Vec<Vec<String>> = Vec::new();
    for rel in rels {
        let comps: Vec<&str> = rel.split('/').collect();
        let mut found: Vec<&[&str]> = Vec::new();
        for root in &roots {
            if comps.len() > root.len() + 1
                && root
                    .iter()
                    .zip(&comps)
                    .all(|(a, b)| a.eq_ignore_ascii_case(b))
            {
                found.push(&comps[..=root.len()]);
            }
        }
        if let Some(id) = community_id {
            let at = usize::from(comps.first() == Some(&DESTINATION));
            if comps.len() > at + 1 && comps[at].eq_ignore_ascii_case(id) {
                found.push(&comps[..=at]);
            }
        }
        for f in found {
            if !out.iter().any(|o| same(o, f)) {
                out.push(f.iter().map(|c| (*c).to_owned()).collect());
            }
        }
    }
    out
}

/// The community id whose folders a ledger or plan of `provenance` claims.
pub(crate) fn community_id(provenance: crate::Provenance, id: &str) -> Option<&str> {
    (provenance == crate::Provenance::Community).then_some(id)
}

/// The folder `folder` (a spelling's components) as it is on disk, in any letter case: `None`
/// when it or a folder on the way is absent; `path-escapes` for a link on the way or in its
/// place.
fn on_disk(dirs: &GameDirs, folder: &[String]) -> Result<Option<PathBuf>> {
    let Some(target) = dirs.existing_target(folder)? else {
        return Ok(None);
    };
    let (Some(parent), Some(name)) = (target.parent(), folder.last()) else {
        return Ok(None);
    };
    let no_link = |p: PathBuf| -> Result<Option<PathBuf>> {
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(LauncherError::new(codes::PATH_ESCAPES)
                .with("path", p.display().to_string())
                .with("reason", "link"));
        }
        Ok(Some(p))
    };
    // The exact spelling first: on a case-sensitive file system both `someone.mod/` and the
    // player's `Someone.Mod/` may be there, and only the former is ours to act on.
    if std::fs::symlink_metadata(&target).is_ok() {
        return no_link(target);
    }
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Ok(None);
    };
    for e in entries.flatten() {
        if e.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
            return no_link(e.path());
        }
    }
    Ok(None)
}

/// Whether `dir` holds nothing but folders that hold nothing but folders (recursively; no file,
/// no link): what a launcher before 0.9.0, whose uninstall removed no folder, leaves of a
/// community integration's own folder. Unclaimed, as if absent (review R1). Also what a third
/// party's folder may hold and still be placed into (`crate::third_party`).
pub(crate) fn only_empty_folders(dir: &Path) -> bool {
    if !std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().all(|e| only_empty_folders(&e.path()))
}

/// Whether `ledger` places a game file below `folder`.
fn places_below(ledger: &Ledger, folder: &[String]) -> bool {
    ledger.game_files.iter().any(|g| {
        let comps: Vec<&str> = g.rel.split('/').collect();
        comps.len() > folder.len()
            && folder
                .iter()
                .zip(&comps)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
    })
}

/// Planning: each of `folders` is absent, holds nothing but empty folders (what an uninstall
/// before 0.9.0 left behind: unclaimed), or this integration's — `here` (the installed ledger,
/// when its files are in these folders) places a file below it, or a hold in it names
/// `integration`. `game-folder-taken{folder}` otherwise.
pub(crate) fn check(
    dirs: &GameDirs,
    folders: &[Vec<String>],
    here: Option<&Ledger>,
    integration: &str,
) -> Result<()> {
    for folder in folders {
        let Some(dir) = on_disk(dirs, folder)? else {
            continue;
        };
        let held =
            std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) && held_by(&dir, integration);
        if !held && !only_empty_folders(&dir) && !here.is_some_and(|l| places_below(l, folder)) {
            return Err(taken(folder));
        }
    }
    Ok(())
}

/// Install, before the game files are placed: each of `folders` is claimed — created now, or this
/// integration's already (a hold of it inside: the replaced install's undoing left it so).
/// `game-folder-taken{folder}` for one someone made meanwhile.
pub(crate) fn claim(dirs: &GameDirs, folders: &[Vec<String>], integration: &str) -> Result<()> {
    for folder in folders {
        let (base, rel) = dirs.locate(folder);
        let Some((name, parents)) = rel.split_last() else {
            continue;
        };
        let parent = make_folders(base, parents)?;
        // There already, in any letter case: ours by a hold of ours, or unclaimed when it holds
        // nothing but empty folders (an older launcher's uninstall left it so).
        let ours = match on_disk(dirs, folder)? {
            Some(dir) => held_by(&dir, integration) || only_empty_folders(&dir),
            None => claim_folder(&parent, name, integration, false)?,
        };
        if !ours {
            return Err(taken(folder));
        }
    }
    Ok(())
}

/// Install, once the game files are in place: a hold a last uninstall left in each of `folders`
/// has done its job — the ledger holds the folder now. Best effort.
pub(crate) fn take_back_all(dirs: &GameDirs, folders: &[Vec<String>]) {
    for folder in folders {
        if let Ok(Some(dir)) = on_disk(dirs, folder) {
            let _ = take_back(&dir);
        }
    }
}

/// Uninstall, once the game files are undone: each folder `ledger` claimed goes when nothing but
/// empty folders is left in it; otherwise it stays with a hold naming the integration. Reached
/// only through real folders: a link on the way or in its place is left exactly as it is, and
/// nothing behind it is touched. Best effort: the files are undone already.
pub(crate) fn leave(dirs: &GameDirs, ledger: &Ledger) {
    let folders = claimed(
        dirs,
        ledger.game_files.iter().map(|g| g.rel.as_str()),
        community_id(ledger.provenance, &ledger.integration.id),
    );
    for folder in folders {
        let Ok(Some(dir)) = on_disk(dirs, &folder) else {
            continue;
        };
        if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        remove_empty(&dir);
        let hold = LeftHold {
            schema: 1,
            integration: ledger.integration.id.clone(),
            profile: None,
            left: true,
        };
        // Into the folder found on disk, by its own spelling.
        if let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) {
            let name = name.to_string_lossy().into_owned();
            let _ = leave_folder(parent, &[name], &dir, &hold);
        }
    }
}

/// Removes every empty folder below `dir` (deepest first), never following a link.
pub(crate) fn remove_empty(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
            remove_empty(&p);
            let _ = std::fs::remove_dir(&p);
        }
    }
}

/// Uninstall, once the files are undone and [`leave`] has run: the folders `removed` (recorded
/// spellings) were in, below `${game_root}` outside the program's folder, go when empty now —
/// each one's parent in turn, up to the first folder that is not empty, the program's folder, or
/// `${game_root}` itself (never removed). A claimed folder keeps [`leave`]'s own rule (a hold
/// inside it is a file, so it stops the walk). Nothing through a link. The ledger does not record
/// which folders existed before the install, so "empty now" is the rule. Best effort.
pub(crate) fn remove_emptied_parents(dirs: &GameDirs, ledger: &Ledger, removed: &[String]) {
    let claimed: Vec<PathBuf> = claimed(
        dirs,
        ledger.game_files.iter().map(|g| g.rel.as_str()),
        community_id(ledger.provenance, &ledger.integration.id),
    )
    .iter()
    .filter_map(|f| on_disk(dirs, f).ok().flatten())
    .collect();
    for rel in removed.iter().filter(|r| below_game_root(r)) {
        let Ok(comps) = GameDirs::checked(rel) else {
            continue;
        };
        // The deepest folder of the file's that is still there (a folder `leave` took is gone).
        let mut dir = None;
        for n in (1..comps.len()).rev() {
            match dirs.existing_target(&comps[..n]) {
                Ok(Some(d)) => {
                    dir = Some(d);
                    break;
                }
                Ok(None) => {}
                Err(_) => break,
            }
        }
        let mut cur = dir;
        while let Some(d) = cur {
            if d == dirs.root()
                || d == dirs.exe()
                || !d.starts_with(dirs.root())
                || claimed.contains(&d)
                || !std::fs::symlink_metadata(&d).is_ok_and(|m| m.is_dir())
                || std::fs::remove_dir(&d).is_err()
            {
                break;
            }
            cur = d.parent().map(Path::to_path_buf);
        }
    }
}

/// Planning, once [`check`] has passed: a claimed folder found on disk in another letter case
/// (a case-sensitive file system) is this integration's to write into, so the recorded
/// spelling of every game file below it is the on-disk one — the install then places the files
/// there rather than in a second folder of the package's spelling. A folder in the package's own
/// spelling, absent, or on a file system that sees one folder is left as it is.
pub(crate) fn respell(dirs: &GameDirs, folders: &[Vec<String>], rels: &mut [String]) {
    for folder in folders {
        let Ok(Some(dir)) = on_disk(dirs, folder) else {
            continue;
        };
        let (Some(real), Some(last)) = (
            dir.file_name().map(|n| n.to_string_lossy().into_owned()),
            folder.last(),
        ) else {
            continue;
        };
        if real == *last {
            continue;
        }
        for rel in rels.iter_mut() {
            let mut comps: Vec<&str> = rel.split('/').collect();
            if comps.len() > folder.len()
                && folder
                    .iter()
                    .zip(&comps)
                    .all(|(a, b)| a.eq_ignore_ascii_case(b))
            {
                comps[folder.len() - 1] = &real;
                *rel = comps.join("/");
            }
        }
    }
}
