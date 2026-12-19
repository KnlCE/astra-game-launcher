// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `<profile>/astra-launcher-ledger.json`: what was placed, where, with which digest, and what it
//! replaced. Uninstall acts on the ledger and nothing else. Every change happens under a file lock.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::accessories::LedgerAccessories;
use crate::error::{LauncherError, Result, codes};
use crate::manifest::IntegrationInfo;
use crate::pack_inbox::LedgerPackInbox;
use crate::paths::{LEDGER_FILE, LOCK_FILE, check_regular_or_absent, write_atomic};
use crate::plan::{GameAction, Provenance};
use crate::third_party::LedgerThirdParty;

/// The newest ledger schema this launcher reads. A ledger is WRITTEN as the lowest schema that
/// carries it: 1, or 2 for a `proton` array (several overrides), or 3 for a game file shared with
/// another mod manager (`share-loader`) — shapes an older launcher cannot parse — or 4 for a
/// `restored` one, which an older launcher must not take for an install it could play or
/// uninstall by its game files, or 5 for one that handed the desktop companion packs
/// (`pack_inbox`), which an older launcher would uninstall without the tombstones that take them
/// out of the companion again, or 6 for one that placed accessory packs (`accessories`), which
/// an older launcher would uninstall leaving the pack on her and its folder held by nobody — so
/// that no later install could ever take it back (`accessory-pack-taken`), or 7 for one with a
/// game file below the game's install folder outside the program's (`${game_root}/…`,
/// [`crate::game_dirs`]), which an older launcher would look for below the program's folder,
/// find missing, and so leave in the game for good at uninstall — or with a game file of a known
/// loader recorded (`LedgerGameFile::loader`), whose uninstall an older launcher would not keep
/// for the player's plugins that run through it (it reads no such field), or 8 for one that
/// placed a third party's mod in the game (`third_party`, [`crate::third_party`]), which an older
/// launcher would uninstall leaving the mod behind with no record of it. [`read`] judges the
/// schema before the shape, so from this launcher on a newer ledger is `schema-too-new` rather
/// than a parse failure (launchers 0.3.1 and 0.4.1 already do: both refuse a schema-4 to 8
/// ledger so); a launcher from before schema 3 parsed the shape first and fails on a schema-3
/// ledger with an `io` error naming the unknown action.
pub const LEDGER_SCHEMA: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LedgerState {
    /// Written before the first file is placed; a crash leaves this, and uninstall rolls it back.
    Installing,
    Installed,
    /// [`crate::restore_game_files`] put the game's files back and kept the profile: no Proton
    /// records left, and no game files but the `replace`s it could not put back whose backup it
    /// keeps (the player's file, while the profile lasts); Play refused (`needs-reinstall`,
    /// `reason` = `restored`), uninstall undoes what is left and removes the profile's files, and
    /// installing over it is a fresh install. Always written as schema 4, or 5 when it still
    /// records packs handed to the desktop companion (`pack_inbox`, which a restore keeps), or 6
    /// when it still records accessory packs (`accessories`, kept the same way).
    Restored,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerSource {
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerGame {
    pub dir: PathBuf,
    pub exe: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerFile {
    /// Below the profile, `/`-separated (below the pack's folder for an accessory pack's file,
    /// below its folder for a third party's).
    pub rel: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerBackup {
    /// Below the profile, `/`-separated.
    pub rel: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerGameFile {
    /// Below the exe's folder, `/`-separated; or `${game_root}/…` below the game's install folder
    /// outside the exe's (schema 7, [`crate::game_dirs`]).
    pub rel: String,
    /// Ours, or (for `keep-existing` and `share-loader`) the file that was left alone, as it was
    /// at install, or when Play found one we added rewritten by someone else.
    pub sha256: String,
    pub action: GameAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup: Option<LedgerBackup>,
    /// The known loader this file is part of, as the plan recorded it
    /// (`GameFileAction::loader`): what Play and uninstall judge it as. Absent otherwise; a ledger
    /// with one is schema 7.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loader: Option<crate::known_loader::KnownLoader>,
}

/// What sat beside a Doorstop proxy before Astra first added it to this game: the yardstick for
/// "someone else's loader runs through ours now" ([`crate::plan`]'s `kept_for_their_loader`).
/// Recorded by the install that first adds the proxy and carried, unchanged, by every update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoaderBaseline {
    /// The proxy, below the exe's folder, `/`-separated.
    pub proxy: String,
    /// The digest of the `doorstop_config.ini` beside it then; `None`: there was none.
    #[serde(default)]
    pub ini_sha256: Option<String>,
    /// The names in the `BepInEx/core` beside it then (a BepInEx the person had switched off).
    #[serde(default)]
    pub bepinex_core: Vec<String>,
}

/// What sat in the folder of a hijack-named file (`crate::plan`'s `HIJACK_NAMES`, or the
/// manifest's `[integration.loader] proxies`) before Astra first added it to this game: the
/// yardstick for "someone else's loader may run through ours now" (plan B §3, merged plan R42;
/// `crate::plan`'s `proxy_folder_gained`). Recorded by the install that first adds the file and
/// carried, unchanged, by every update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyFolder {
    /// The file, below the exe's folder, `/`-separated.
    pub proxy: String,
    /// The names in its folder then, sorted, without the replaced integration's additions. Empty
    /// when `capped`.
    #[serde(default)]
    pub names: Vec<String>,
    /// The folder held more than 5,000 names: none are kept, and the uninstall always leaves the
    /// file.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub capped: bool,
}

/// The Wine DLL override written into a Proton prefix's `user.reg`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtonRecord {
    pub prefix: PathBuf,
    /// The registry key, unescaped: `Software\Wine\AppDefaults\<exe>\DllOverrides`.
    pub section: String,
    pub dll: String,
    pub value: String,
    /// The value text that was there before (after `=`), or none.
    pub previous: Option<String>,
    /// The section did not exist; uninstall removes it when it is empty again.
    pub section_created: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ledger {
    pub schema: u32,
    pub state: LedgerState,
    pub integration: IntegrationInfo,
    pub source: LedgerSource,
    pub game: LedgerGame,
    /// The manifest text, read again at every launch.
    pub manifest: String,
    pub files: Vec<LedgerFile>,
    pub game_files: Vec<LedgerGameFile>,
    /// One record per DLL override, in the order they were applied. On disk one record is an
    /// object, exactly as a launcher that knew one override wrote it, and several are an array.
    #[serde(default, skip_serializing_if = "Vec::is_empty", with = "one_or_many")]
    pub proton: Vec<ProtonRecord>,
    /// The person installed although Steam's VAC flag could not be read (`Accept::vac_unchecked`
    /// on an unchecked plan). Without it, a Play whose VAC check is still unread is refused.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vac_unchecked_accepted: bool,
    /// One per Doorstop proxy this integration added. Absent from a ledger written before 0.3.1,
    /// which a launcher before it ignores (no schema change): without one, everything beside the
    /// proxy that is not ours counts as someone else's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loader_baseline: Vec<LoaderBaseline>,
    /// Who vouched for the integration at install ([`crate::plan_install_in`]). Absent when
    /// first-party, and from every ledger written before 0.5.0: a launcher before it ignores the
    /// key (no schema change).
    #[serde(default, skip_serializing_if = "Provenance::is_first_party")]
    pub provenance: Provenance,
    /// The digest of the engine descriptor that named the game's engine at install
    /// ([`crate::InstallPlan::engine_descriptor`]). Absent for a built-in engine, and from every
    /// ledger written before 0.5.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub descriptor_sha256: Option<String>,
    /// One per hijack-named file this integration added. Absent when there is none, and from
    /// every ledger written before 0.5.0 (whose uninstall then never keeps a file for its folder):
    /// a launcher before it ignores the key (no schema change).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proxy_folders: Vec<ProxyFolder>,
    /// The packs this integration handed the desktop companion (`${astra_pack_inbox}`,
    /// [`crate::pack_inbox`]) and the user root they went below: never among `files`, since the
    /// companion imports each one and deletes its file. Absent when there are none; a ledger
    /// with them is schema 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_inbox: Option<LedgerPackInbox>,
    /// The accessory packs this integration placed where the desktop companion reads them
    /// (`${astra_accessories}`, [`crate::accessories`]) and the user root they went below: never
    /// among `files`. Absent when there are none; a ledger with them is schema 6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accessories: Option<LedgerAccessories>,
    /// The mods by others this install placed in the game ([`crate::install_third_party`]), each
    /// file with its digest; a player's own copy it used is never here. Absent when there are
    /// none; a ledger with one is schema 8.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub third_party: Vec<LedgerThirdParty>,
}

/// `proton` is an object when there is one record (every ledger written before several overrides
/// existed) and an array when there are more.
mod one_or_many {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::ProtonRecord;

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(ProtonRecord),
        Many(Vec<ProtonRecord>),
    }

    pub fn serialize<S: Serializer>(v: &[ProtonRecord], s: S) -> Result<S::Ok, S::Error> {
        match v {
            [one] => one.serialize(s),
            many => many.serialize(s),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<ProtonRecord>, D::Error> {
        Ok(match Option::<OneOrMany>::deserialize(d)? {
            None => Vec::new(),
            Some(OneOrMany::One(r)) => vec![r],
            Some(OneOrMany::Many(v)) => v,
        })
    }
}

pub(crate) fn ledger_path(profile: &Path) -> PathBuf {
    profile.join(LEDGER_FILE)
}

/// Reads the ledger of a profile, if there is one.
pub(crate) fn read(profile: &Path) -> Result<Option<Ledger>> {
    let p = ledger_path(profile);
    check_regular_or_absent(&p)?;
    let text = match fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(LauncherError::io_at(&e, &p)),
    };
    let malformed = |e: serde_json::Error| {
        LauncherError::io(format!("ledger: {e}")).with("path", p.display().to_string())
    };
    // The schema first, on its own: a newer ledger's shape is exactly what this launcher cannot
    // parse, so judging it after the whole parse would report the shape instead of the schema.
    #[derive(Deserialize)]
    struct Schema {
        schema: u32,
    }
    let Schema { schema } = serde_json::from_str(&text).map_err(malformed)?;
    if schema > LEDGER_SCHEMA {
        return Err(LauncherError::new(codes::SCHEMA_TOO_NEW)
            .with("schema", schema.to_string())
            .with("file", LEDGER_FILE));
    }
    let ledger: Ledger = serde_json::from_str(&text).map_err(malformed)?;
    Ok(Some(ledger))
}

/// The schema a ledger is written as: the lowest that can carry it.
fn schema_for(ledger: &Ledger) -> u32 {
    if !ledger.third_party.is_empty() {
        8
    } else if ledger
        .game_files
        .iter()
        .any(|g| crate::game_dirs::below_game_root(&g.rel) || g.loader.is_some())
    {
        7
    } else if ledger.accessories.is_some() {
        6
    } else if ledger.pack_inbox.is_some() {
        5
    } else if ledger.state == LedgerState::Restored {
        4
    } else if ledger
        .game_files
        .iter()
        .any(|g| g.action == GameAction::ShareLoader)
    {
        3
    } else if ledger.proton.len() > 1 {
        2
    } else {
        1
    }
}

pub(crate) fn write(profile: &Path, ledger: &Ledger) -> Result<()> {
    let mut on_disk = ledger.clone();
    on_disk.schema = schema_for(ledger);
    let text = serde_json::to_string_pretty(&on_disk).map_err(LauncherError::io)?;
    write_atomic(&ledger_path(profile), text.as_bytes())
}

pub(crate) fn remove(profile: &Path) -> Result<()> {
    let p = ledger_path(profile);
    match fs::remove_file(&p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(LauncherError::io_at(&e, &p)),
    }
}

/// An exclusive lock on a profile, held for a whole install, uninstall or launch preparation.
pub(crate) struct ProfileLock {
    file: File,
}

impl ProfileLock {
    /// Waits up to five seconds for another launcher to finish with the profile.
    pub fn acquire(profile: &Path) -> Result<ProfileLock> {
        let p = profile.join(LOCK_FILE);
        check_regular_or_absent(&p)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&p)
            .map_err(|e| LauncherError::io_at(&e, &p))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(ProfileLock { file }),
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(TryLockError::WouldBlock) => {
                    return Err(
                        LauncherError::io("the profile is in use by another launcher")
                            .with("path", p.display().to_string()),
                    );
                }
                Err(TryLockError::Error(e)) => return Err(LauncherError::io_at(&e, &p)),
            }
        }
    }
}

impl Drop for ProfileLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}
