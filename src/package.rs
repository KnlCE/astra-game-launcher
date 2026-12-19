// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `astra-gi.zip`: verified against its SHA-256, every entry checked, the manifest read, and
//! the files the manifest names resolved. Only those files are ever extracted.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

use serde::Serialize;
use zip::ZipArchive;

use crate::digest::{normalize_hex, sha256_hex};
use crate::error::{LauncherError, Result, codes};
use crate::manifest::{
    FromPattern, IntegrationInfo, MANIFEST_FILE, Manifest, Target, from_pattern, safe_component,
};
use crate::paths::{Root, is_reserved, parse_jailed};

/// The caps a package must stay under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    pub max_zip_bytes: u64,
    pub max_uncompressed_bytes: u64,
    pub max_entries: usize,
    pub max_manifest_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_zip_bytes: 256 * 1024 * 1024,
            max_uncompressed_bytes: 1024 * 1024 * 1024,
            max_entries: 20_000,
            max_manifest_bytes: 1024 * 1024,
        }
    }
}

/// One file of the package and where it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PackFile {
    pub index: usize,
    pub entry: String,
    /// The folder `rel` is below: the profile, a companion folder, or for a game file the
    /// program's folder (`${game}`) or the install folder (`${game_root}`).
    pub root: Root,
    /// Destination components below `root`.
    pub rel: Vec<String>,
    pub size: u64,
    pub sha256: String,
}

impl PackFile {
    pub fn rel_string(&self) -> String {
        self.rel.join("/")
    }

    /// A game file's destination as the manifest names it, without the game's folders at hand:
    /// below `${game}` as it is, below `${game_root}` as `${game_root}/…` (planning, which knows
    /// the folders, spells it once more: [`crate::game_dirs::GameDirs::spelling`]).
    pub(crate) fn named(&self) -> String {
        match self.root {
            Root::Install => format!("{}/{}", crate::game_dirs::DESTINATION, self.rel_string()),
            _ => self.rel_string(),
        }
    }
}

/// One file a package places ([`GiPackage::placed_files`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlacedFile {
    /// Where it goes: `${profile}/…`, `${game}/…` (beside the exe) or `${game_root}/…` (below the
    /// game's install folder), as the manifest names it.
    pub dest: String,
    /// The zip entry it is read from.
    pub entry: String,
    pub size: u64,
    pub sha256: String,
}

/// A verified package: its manifest and the files that manifest names.
pub struct GiPackage {
    zip: Vec<u8>,
    sha256: String,
    manifest: Manifest,
    manifest_text: String,
    pub(crate) profile_files: Vec<PackFile>,
    pub(crate) game_files: Vec<PackFile>,
    /// `${astra_pack_inbox}`'s packs, each with its uid ([`crate::pack_inbox`]).
    pub(crate) inbox_files: Vec<crate::pack_inbox::InboxPack>,
    /// `${astra_accessories}`'s packs, each checked whole ([`crate::accessories`]).
    pub(crate) accessory_packs: Vec<crate::accessories::AccessoryPack>,
    /// Every file of the zip, folders left out: (index, name, size), in the zip's order.
    entries: Vec<(usize, String, u64)>,
}

impl std::fmt::Debug for GiPackage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GiPackage")
            .field("sha256", &self.sha256)
            .field("integration", &self.manifest.integration.id)
            .finish_non_exhaustive()
    }
}

pub(crate) fn unsafe_entry(entry: &str, reason: &str) -> LauncherError {
    LauncherError::new(codes::ZIP_UNSAFE_ENTRY)
        .with("entry", entry)
        .with("reason", reason)
}

/// Normalizes an entry name and refuses absolute paths, `..`, drive letters and the like.
/// Returns the `/`-joined name without a trailing slash, and whether it is a folder.
fn entry_name(name: &str) -> Result<(String, bool)> {
    let n = name.replace('\\', "/");
    if n.starts_with('/') {
        return Err(unsafe_entry(name, "absolute"));
    }
    let is_dir = n.ends_with('/');
    let body = n.strip_suffix('/').unwrap_or(&n);
    if body.is_empty() {
        return Err(unsafe_entry(name, "empty"));
    }
    for c in body.split('/') {
        if c == ".." {
            return Err(unsafe_entry(name, "parent"));
        }
        if !safe_component(c) {
            return Err(unsafe_entry(name, "name"));
        }
    }
    Ok((body.to_owned(), is_dir))
}

const S_IFMT: u32 = 0o170000;
const S_IFREG: u32 = 0o100000;
const S_IFDIR: u32 = 0o040000;
const S_IFLNK: u32 = 0o120000;

/// What `inspect` prints: the manifest as a consent sheet would show it, before any game is named.
#[derive(Debug, Clone, Serialize)]
pub struct PackageSummary {
    pub sha256: String,
    pub schema: u32,
    pub integration: IntegrationInfo,
    pub target: Target,
    pub profile_files: u32,
    pub profile_bytes: u64,
    pub game_files: Vec<SummaryGameFile>,
    pub launch_args: Vec<String>,
    pub env: Vec<String>,
    /// Every Proton override, (dll, value), in the manifest's key order.
    pub proton_overrides: Vec<(String, String)>,
    pub config_writes: Vec<SummaryConfigWrite>,
    pub variables: Vec<String>,
    /// The packs it hands the desktop companion (`${astra_pack_inbox}`), in the manifest's order.
    /// Absent when none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pack_inbox: Vec<SummaryPack>,
    /// The accessory packs it places where the desktop companion reads them
    /// (`${astra_accessories}`), in the manifest's order. Absent when none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub accessories: Vec<SummaryAccessoryPack>,
}

/// One accessory pack a package places.
#[derive(Debug, Clone, Serialize)]
pub struct SummaryAccessoryPack {
    pub pack: String,
    /// Below the pack's folder, in the order they are written (`accessories.toml` last).
    pub files: Vec<String>,
}

/// One pack a package hands the desktop companion.
#[derive(Debug, Clone, Serialize)]
pub struct SummaryPack {
    pub name: String,
    pub sha256: String,
    /// `[animpack] uid`: `<integration id>/<tail>`.
    pub uid: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SummaryGameFile {
    pub rel_path: String,
    pub sha256: String,
    pub pinned: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SummaryConfigWrite {
    pub file: String,
    pub section: String,
    pub keys: Vec<String>,
}

impl GiPackage {
    /// Verifies the zip against `expected_sha256` and the default [`Limits`], then reads it.
    pub fn open(zip: &[u8], expected_sha256: &str) -> Result<GiPackage> {
        GiPackage::open_with_limits(zip, expected_sha256, &Limits::default())
    }

    pub fn open_with_limits(
        zip: &[u8],
        expected_sha256: &str,
        limits: &Limits,
    ) -> Result<GiPackage> {
        if zip.len() as u64 > limits.max_zip_bytes {
            return Err(LauncherError::new(codes::TOO_LARGE)
                .with("bytes", zip.len().to_string())
                .with("limit", limits.max_zip_bytes.to_string()));
        }
        let got = sha256_hex(zip);
        let want = normalize_hex(expected_sha256);
        if want.as_deref() != Some(got.as_str()) {
            return Err(LauncherError::new(codes::DIGEST_MISMATCH)
                .with("want", expected_sha256)
                .with("got", got));
        }

        let CheckedZip {
            mut ar,
            entries,
            mut budget,
        } = checked_zip(zip, limits)?;
        let files: Vec<(usize, String, u64)> = entries
            .into_iter()
            .filter(|e| !e.is_dir)
            .map(|e| (e.index, e.name, e.size))
            .collect();

        let Some(&(mi, _, msize)) = files.iter().find(|(_, n, _)| n == MANIFEST_FILE) else {
            return Err(LauncherError::new(codes::MANIFEST_MISSING));
        };
        if msize > limits.max_manifest_bytes {
            return Err(LauncherError::new(codes::TOO_LARGE)
                .with("entry", MANIFEST_FILE)
                .with("limit", limits.max_manifest_bytes.to_string()));
        }
        let manifest_bytes = read_entry(&mut ar, mi, MANIFEST_FILE, msize)?;
        let manifest_text = String::from_utf8(manifest_bytes)
            .map_err(|_| LauncherError::new(codes::MANIFEST_INVALID).with("detail", "not UTF-8"))?;
        let manifest = Manifest::parse(&manifest_text)?;

        let not_in_zip = |key: String| {
            LauncherError::new(codes::MANIFEST_INVALID)
                .with("key", key)
                .with("detail", "not in the zip")
        };

        let mut profile_files: Vec<PackFile> = Vec::new();
        // `${astra_pack_inbox}`'s and `${astra_accessories}`'s: the companion's, never the
        // profile's.
        let mut inbox: Vec<PackFile> = Vec::new();
        let mut accessories: Vec<PackFile> = Vec::new();
        for (n, rule) in manifest.files.iter().enumerate() {
            let dest = parse_jailed(&rule.to)?;
            let into = match dest.root {
                Root::PackInbox => &mut inbox,
                Root::Accessories => &mut accessories,
                Root::Profile | Root::Game | Root::Install => &mut profile_files,
            };
            let before = into.len();
            match from_pattern(&rule.from, &format!("files[{n}].from"))? {
                FromPattern::Exact(p) => {
                    let &(index, ref entry, size) = files
                        .iter()
                        .find(|(_, e, _)| *e == p)
                        .ok_or_else(|| not_in_zip(format!("files[{n}].from")))?;
                    let mut rel = dest.rel.clone();
                    if dest.is_dir {
                        rel.push(entry.rsplit('/').next().unwrap_or(entry).to_owned());
                    }
                    into.push(PackFile {
                        index,
                        entry: entry.clone(),
                        root: dest.root,
                        rel,
                        size,
                        sha256: String::new(),
                    });
                }
                FromPattern::Below(prefix) => {
                    for (index, entry, size) in &files {
                        if entry == MANIFEST_FILE {
                            continue;
                        }
                        if let Some(rest) = entry.strip_prefix(prefix.as_str()) {
                            let mut rel = dest.rel.clone();
                            rel.extend(rest.split('/').map(str::to_owned));
                            into.push(PackFile {
                                index: *index,
                                entry: entry.clone(),
                                root: dest.root,
                                rel,
                                size: *size,
                                sha256: String::new(),
                            });
                        }
                    }
                }
            }
            if into.len() == before {
                return Err(not_in_zip(format!("files[{n}].from")));
            }
        }
        // One `.astrapack` straight in the inbox folder, each (a `**` expansion included).
        for f in &inbox {
            crate::pack_inbox::check_placed(f)?;
        }

        let mut game_files: Vec<PackFile> = Vec::new();
        for (n, rule) in manifest.game_files.iter().enumerate() {
            let dest = manifest.game_file_dest(n);
            let FromPattern::Exact(p) = from_pattern(&rule.from, &format!("game_files[{n}].from"))?
            else {
                unreachable!("checked at parse");
            };
            let &(index, ref entry, size) = files
                .iter()
                .find(|(_, e, _)| *e == p)
                .ok_or_else(|| not_in_zip(format!("game_files[{n}].from")))?;
            game_files.push(PackFile {
                index,
                entry: entry.clone(),
                root: dest.root,
                rel: dest.rel,
                size,
                sha256: String::new(),
            });
        }

        // A `**` mapping joins the zip's own names to the folder: check the joined result, so no
        // entry can land on the ledger, its lock or the backups.
        for f in &profile_files {
            if f.rel.first().is_some_and(|c| is_reserved(c)) {
                return Err(LauncherError::new(codes::PATH_ESCAPES)
                    .with("path", format!("${{profile}}/{}", f.rel_string()))
                    .with("reason", "reserved"));
            }
        }

        for set in [&profile_files, &game_files, &inbox, &accessories] {
            let mut dests: HashSet<String> = HashSet::new();
            for f in set {
                // A game file below either game folder: named with its root, so one below each
                // is two (planning, which knows the folders, makes one file of the same path).
                if !dests.insert(f.named().to_lowercase()) {
                    return Err(LauncherError::new(codes::MANIFEST_INVALID)
                        .with("key", "files")
                        .with("detail", format!("two sources for {}", f.named())));
                }
            }
        }

        // Read every named file once: the CRC and the real size are checked, and the digest kept.
        for f in profile_files.iter_mut().chain(game_files.iter_mut()) {
            let bytes = read_entry(&mut ar, f.index, &f.entry, f.size)?;
            f.sha256 = sha256_hex(&bytes);
        }
        // A pack's uid is read once, here: what its tombstone is named after at uninstall.
        let mut inbox_files: Vec<crate::pack_inbox::InboxPack> = Vec::new();
        for mut f in inbox {
            let bytes = read_entry(&mut ar, f.index, &f.entry, f.size)?;
            f.sha256 = sha256_hex(&bytes);
            let (uid, tombstone) = crate::pack_inbox::read_uid(
                &f.entry,
                &bytes,
                &manifest.integration.id,
                &mut budget,
            )?;
            if inbox_files.iter().any(|p| p.uid == uid) {
                return Err(LauncherError::new(codes::PACK_INBOX_INVALID)
                    .with("reason", "uid-twice")
                    .with("file", f.entry.clone())
                    .with("uid", uid));
            }
            inbox_files.push(crate::pack_inbox::InboxPack {
                file: f,
                uid,
                tombstone,
            });
        }
        // Each accessory pack read whole: its files, and what its `accessories.toml` names.
        let accessory_packs = crate::accessories::read_packs(accessories, |f| {
            read_entry(&mut ar, f.index, &f.entry, f.size)
        })?;
        for (n, f) in game_files.iter().enumerate() {
            if let Some(pinned) = &manifest.game_files[n].sha256
                && normalize_hex(pinned).as_deref() != Some(f.sha256.as_str())
            {
                return Err(LauncherError::new(codes::DIGEST_MISMATCH)
                    .with("file", f.rel_string())
                    .with("want", pinned.clone())
                    .with("got", f.sha256.clone()));
            }
        }

        Ok(GiPackage {
            zip: zip.to_vec(),
            sha256: got,
            manifest,
            manifest_text,
            profile_files,
            game_files,
            inbox_files,
            accessory_packs,
            entries: files,
        })
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The manifest exactly as the zip carries it.
    pub fn manifest_text(&self) -> &str {
        &self.manifest_text
    }

    /// The zip's SHA-256, lowercase hex.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// Every file an install of this package places: the `[[files]]` into the profile, the packs
    /// it hands the desktop companion (`${astra_pack_inbox}/…`), its accessory packs
    /// (`${astra_accessories}/<pack>/…`, each pack's `accessories.toml` after its models), then the
    /// `[[game_files]]` (`${game}/…`, `${game_root}/…`), each with the digest read at
    /// [`GiPackage::open`].
    pub fn placed_files(&self) -> Vec<PlacedFile> {
        let place = |root: &str, f: &PackFile| PlacedFile {
            dest: format!("${{{root}}}/{}", f.rel_string()),
            entry: f.entry.clone(),
            size: f.size,
            sha256: f.sha256.clone(),
        };
        self.profile_files
            .iter()
            .map(|f| place("profile", f))
            .chain(
                self.inbox_files
                    .iter()
                    .map(|p| place(crate::pack_inbox::VARIABLE, &p.file)),
            )
            .chain(
                self.accessory_packs
                    .iter()
                    .flat_map(|p| &p.files)
                    .map(|f| place(crate::accessories::VARIABLE, f)),
            )
            .chain(self.game_files.iter().map(|f| match f.root {
                Root::Install => place(crate::game_dirs::VARIABLE, f),
                _ => place("game", f),
            }))
            .collect()
    }

    pub fn summary(&self) -> PackageSummary {
        let m = &self.manifest;
        PackageSummary {
            sha256: self.sha256.clone(),
            schema: m.schema,
            integration: m.integration.clone(),
            target: m.target.clone(),
            profile_files: self.profile_files.len() as u32,
            profile_bytes: self.profile_files.iter().map(|f| f.size).sum(),
            game_files: self
                .game_files
                .iter()
                .enumerate()
                .map(|(n, f)| SummaryGameFile {
                    rel_path: f.named(),
                    sha256: f.sha256.clone(),
                    pinned: m.game_files[n].sha256.is_some(),
                })
                .collect(),
            launch_args: m.launch.args.clone(),
            env: m.launch.env.keys().cloned().collect(),
            proton_overrides: m.proton_overrides(),
            config_writes: m
                .config_writes
                .iter()
                .map(|c| SummaryConfigWrite {
                    file: c.file.clone(),
                    section: c.section.clone(),
                    keys: c.set.keys().cloned().collect(),
                })
                .collect(),
            variables: m.variables().into_iter().collect(),
            pack_inbox: self
                .inbox_files
                .iter()
                .map(|p| SummaryPack {
                    name: p.name().to_owned(),
                    sha256: p.file.sha256.clone(),
                    uid: p.uid.clone(),
                })
                .collect(),
            accessories: self
                .accessory_packs
                .iter()
                .map(|p| SummaryAccessoryPack {
                    pack: p.pack.clone(),
                    files: p.files.iter().map(|f| f.rel[1..].join("/")).collect(),
                })
                .collect(),
        }
    }

    /// `[[integration.content]]` against this release's files ([`crate::content::judge`]): every
    /// file of the zip, read by its bytes — the first of them for all, the whole file where the
    /// rules need it (a GLB, a `.gltf`, an archive, a JSON text), and each declared part. Never
    /// asked by an install: what a catalogue's ingest and `gi-probe check` ask before a release is
    /// listed.
    pub fn content(&self) -> Result<crate::content::Report> {
        let mut ar = self.archive()?;
        let files: Vec<(String, u64)> = self
            .entries
            .iter()
            .map(|(_, n, size)| (n.clone(), *size))
            .collect();
        let by_name: HashMap<&str, (usize, u64)> = self
            .entries
            .iter()
            .map(|(i, n, size)| (n.as_str(), (*i, *size)))
            .collect();
        crate::content::judge(self.manifest.content(), &files, |path, at_most| {
            let &(index, size) = by_name
                .get(path)
                .ok_or_else(|| unsafe_entry(path, "missing"))?;
            match at_most {
                None => read_entry(&mut ar, index, path, size),
                Some(n) => {
                    let f = ar
                        .by_index(index)
                        .map_err(|e| unsafe_entry(path, "corrupt").with("detail", e.to_string()))?;
                    let mut head = Vec::with_capacity(n.min(size as usize));
                    f.take(n as u64)
                        .read_to_end(&mut head)
                        .map_err(|e| unsafe_entry(path, "corrupt").with("detail", e.to_string()))?;
                    Ok(head)
                }
            }
        })
    }

    pub(crate) fn archive(&self) -> Result<ZipArchive<Cursor<&[u8]>>> {
        ZipArchive::new(Cursor::new(self.zip.as_slice()))
            .map_err(|e| unsafe_entry("", "not-a-zip").with("detail", e.to_string()))
    }

    /// Reads one named file again and checks it against the digest taken at `open`.
    pub(crate) fn read(&self, ar: &mut ZipArchive<Cursor<&[u8]>>, f: &PackFile) -> Result<Vec<u8>> {
        let bytes = read_entry(ar, f.index, &f.entry, f.size)?;
        if sha256_hex(&bytes) != f.sha256 {
            return Err(LauncherError::new(codes::DIGEST_MISMATCH).with("file", f.rel_string()));
        }
        Ok(bytes)
    }
}

/// One entry of a [`CheckedZip`].
pub(crate) struct ZipEntry {
    pub index: usize,
    /// `/`-joined, no trailing `/`, every component one a manifest may name.
    pub name: String,
    /// The size its central record declares (what [`read_entry`] holds it to).
    pub size: u64,
    /// A folder entry (a trailing `/`, or a Unix folder mode).
    pub is_dir: bool,
}

/// A zip whose every entry passed [`checked_zip`]: the archive, its entries in the zip's order,
/// and what is left of the budget its consistency check spent.
pub(crate) struct CheckedZip<'z> {
    pub ar: ZipArchive<Cursor<&'z [u8]>>,
    pub entries: Vec<ZipEntry>,
    pub budget: crate::zip_consistency::Budget,
}

/// Opens `zip` and checks every entry, extracted or not, before anything is read out of it: at
/// most `limits.max_entries`; one archive to every reader ([`crate::zip_consistency::check`],
/// charged to one budget of `limits.max_uncompressed_bytes`); each name relative, with no `..`,
/// no drive, no NUL and no component a manifest may not name (`zip-unsafe-entry{entry, reason}`:
/// `absolute`, `empty`, `parent`, `name`); no link or special file (`symlink`, `special-file`);
/// none encrypted or of another method than Stored and Deflated; no two names that one file
/// system folding letter case takes for one (`duplicate`); declared sizes together at most
/// `limits.max_uncompressed_bytes` (`too-large`). What a release ([`GiPackage::open`]) and a
/// third party's archive ([`crate::third_party`]) are both held to, in one place.
pub(crate) fn checked_zip<'z>(zip: &'z [u8], limits: &Limits) -> Result<CheckedZip<'z>> {
    let mut ar = ZipArchive::new(Cursor::new(zip))
        .map_err(|e| unsafe_entry("", "not-a-zip").with("detail", e.to_string()))?;
    if ar.len() > limits.max_entries {
        return Err(LauncherError::new(codes::ZIP_TOO_MANY_ENTRIES)
            .with("entries", ar.len().to_string())
            .with("limit", limits.max_entries.to_string()));
    }
    // Before anything is read out of it, or decided from it: the zip is one archive to every
    // reader (`zip_consistency`), so what is checked below is what a reader of local headers,
    // the catalogue's ingest among them, would read too. The entry cap above bounds its work.
    // One budget for this zip and every pack inside it that is read later.
    let mut budget = crate::zip_consistency::Budget::new(limits.max_uncompressed_bytes);
    crate::zip_consistency::check(&mut ar, zip, &mut budget)?;

    // Every entry is checked, extracted or not.
    let mut entries: Vec<ZipEntry> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut total: u64 = 0;
    for i in 0..ar.len() {
        let f = ar
            .by_index_raw(i)
            .map_err(|e| unsafe_entry("", "corrupt").with("detail", e.to_string()))?;
        let raw_name = f
            .name()
            .map_err(|e| unsafe_entry("", "name").with("detail", e.to_string()))?
            .into_owned();
        if f.name_raw().contains(&0) {
            return Err(unsafe_entry(&raw_name, "name"));
        }
        let (name, mut is_dir) = entry_name(&raw_name)?;
        if let Some(mode) = f.unix_mode() {
            match mode & S_IFMT {
                S_IFLNK => return Err(unsafe_entry(&raw_name, "symlink")),
                S_IFDIR => is_dir = true,
                0 | S_IFREG => {}
                _ => return Err(unsafe_entry(&raw_name, "special-file")),
            }
        }
        if f.is_symlink() {
            return Err(unsafe_entry(&raw_name, "symlink"));
        }
        if let Some(reason) = crate::zip_consistency::unreadable(f.encrypted(), f.compression()) {
            return Err(unsafe_entry(&raw_name, reason));
        }
        if !seen.insert(name.to_lowercase()) {
            return Err(unsafe_entry(&raw_name, "duplicate"));
        }
        total = total.saturating_add(f.size());
        if total > limits.max_uncompressed_bytes {
            return Err(LauncherError::new(codes::TOO_LARGE)
                .with("uncompressed", "true")
                .with("limit", limits.max_uncompressed_bytes.to_string()));
        }
        entries.push(ZipEntry {
            index: i,
            name,
            size: f.size(),
            is_dir,
        });
    }
    Ok(CheckedZip {
        ar,
        entries,
        budget,
    })
}

/// Reads one entry, never more than it declares: a header that lies about its size is refused.
pub(crate) fn read_entry(
    ar: &mut ZipArchive<Cursor<&[u8]>>,
    index: usize,
    name: &str,
    declared: u64,
) -> Result<Vec<u8>> {
    let f = ar
        .by_index(index)
        .map_err(|e| unsafe_entry(name, "corrupt").with("detail", e.to_string()))?;
    let mut buf = Vec::with_capacity(declared.min(64 * 1024 * 1024) as usize);
    f.take(declared.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| unsafe_entry(name, "corrupt").with("detail", e.to_string()))?;
    if buf.len() as u64 != declared {
        return Err(unsafe_entry(name, "size"));
    }
    Ok(buf)
}
