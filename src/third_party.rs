// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `[[integration.third_party]]`: a free mod by someone else that one feature of an integration
//! needs, downloaded from its author's own GitHub release and put in the game folder exactly as
//! the author ships it (the Cyberpunk 2077 integration's petting needs psiberx's Codeware;
//! everything else works without it).
//!
//! **Why a download, and why only from the author.** Whoever hands out a copy distributes it. A
//! copy in Astra's own release, on a mirror, in a cache or a CDN would be Astra handing it out; a
//! copy the player's machine fetches from the author's release page is the author's. So the
//! source is ONE URL, `https://github.com/<owner>/<repo>/releases/download/<tag>/<file>`, its
//! size and SHA-256 pinned in the manifest: no mirror, no fallback, no other host. When it cannot
//! be had, the player is told and given the author's page to install it by hand. The real mod is
//! never in this repository or its tests: they build a fake archive.
//!
//! - **Read** by [`crate::Manifest::parse`] (`read_table`; [`crate::Manifest::third_party`]).
//!   The table is below `[integration]` on purpose: a launcher from before it ignores it and
//!   installs the integration without the mod (the feature that needs it stays off). Here it
//!   acts, so a key it does not know is `unknown-key`, as in `[integration.loader]`. Every entry
//!   is `{id, name, author, license, page, url, version, sha256, size, folder, keep_if_others_in,
//!   why}`, all required: `id` an identifier (`[a-z0-9._-]{1,64}`, not dot-led) named once;
//!   `url` the author's release asset and `page` a page of the same repository
//!   (`third-party-source{field, reason}`); `sha256` 64 hex digits; `size` 1 byte to
//!   [`MAX_DOWNLOAD_BYTES`]; `folder` and each `keep_if_others_in` a relative path below
//!   `${game_root}` (`path-escapes` for `..`, a drive, a root, a `\`, a placeholder); no two
//!   folders one inside the other, and no `[[game_files]]` destination below a `folder`; `why`
//!   one sentence per language tag, `en` among them. Anything else is `manifest-invalid{key}`.
//! - **Planned** (`plan`): [`crate::InstallPlan::third_party`] says what a consent sheet shows
//!   beside "Install" — what, whose, which licence, from where, why — and whether the player has
//!   it already ([`ThirdPartyPlan::present`]). A community integration's plan is refused
//!   (`community-limit{rule=third-party}`, `crate::plan`'s `community_limits`): Astra's own only,
//!   until a review says otherwise.
//! - **Placed** by [`install_third_party`], a step of its own the caller runs right after a
//!   successful [`crate::install`], never inside it: the integration is installed and works
//!   whatever happens here. Per entry ([`ThirdPartyOutcome`]): the folder already holds something
//!   (in any letter case, through links, as the game would see it) — the player's own copy is
//!   used and nothing is downloaded or recorded (`theirs`); else the archive is fetched through
//!   the caller's [`Fetch`] (its URL checked again first) and checked against its size and digest
//!   before a byte of it is read, its entries held to the release's own zip hygiene
//!   (`crate::package`'s `checked_zip`), every file below `folder` and every folder entry on
//!   the way to it or below it (`zip-unsafe-entry{reason=outside-folder}` otherwise), unpacked as
//!   it is (licence files included) into a temporary folder beside `folder`, recorded in the
//!   ledger, then moved into place (`placed`). Nothing is ever written over: `folder` must be
//!   absent or an empty folder. Any failure leaves nothing behind — the temporary folder and every
//!   folder made on the way go — and the entry says why (`unavailable`, with the author's page).
//! - **Recorded** in the ledger ([`crate::Ledger::third_party`]: each file below `folder` with its
//!   digest). A ledger with one is schema 8, which an older launcher refuses (`schema-too-new`)
//!   rather than uninstall leaving the mod in the game with no record of it.
//! - **Undone** by [`crate::uninstall`] (and [`crate::restore_game_files`], which puts the game
//!   folder back as it was before Astra): kept whole while another mod may need it — a
//!   `keep_if_others_in` folder holds an entry that is neither one of this install's own
//!   placements nor a third party it placed ([`KEPT_OTHERS_IN_FOLDER`]) — else the files that
//!   still have our digest go (one the player changed stays, [`KEPT_CHANGED`]), then the folders
//!   they leave empty. A RED4ext the install placed counts a third party it removes as its own
//!   plugin, and one it keeps as someone else's (`crate::known_loader`).
//! - **Updated**: an install over a ledger that recorded the same entry (id, digest and folder)
//!   carries the record over: nothing is removed or downloaded again. One the new manifest drops
//!   or changes is undone by the rule above.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::companion_root::folder_id_ok;
use crate::ctx::Ctx;
use crate::digest::{normalize_hex, sha256_hex};
use crate::error::{LauncherError, Result, codes};
use crate::fetch::{Fetch, MAX_DOWNLOAD_BYTES, fetch_verified};
use crate::game::GameTarget;
use crate::game_dirs::{DESTINATION, GameDirs};
use crate::ledger::{self, Ledger, LedgerFile, LedgerState, ProfileLock};
use crate::manifest::{Manifest, invalid, string_list};
use crate::package::{CheckedZip, Limits, checked_zip, read_entry, unsafe_entry};
use crate::paths::{
    FileState, JailPath, Root, canonical_dir, checked_rel, existing_target, file_state,
    find_any_case, make_folders, plain, temp_name,
};
use crate::plan::InstallPlan;
use crate::running::refuse_if_running;

/// The key of the table below `[integration]`: the one place it is spelled, so a rename by the
/// specification is one line.
pub const TABLE: &str = "third_party";

/// The hosts a third party's archive may come from: `github.com`, which every `url` names, and
/// the two GitHub sends a release asset's download on to. The launcher hands the caller's
/// [`Fetch`] the `github.com` URL and cannot see a redirect: the caller's `Fetch` must follow one
/// only to these (Astra's catalogue downloads already hold to the same three).
pub const DOWNLOAD_HOSTS: &[&str] = &[
    GITHUB,
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

/// [`ThirdPartyKept::reason`]: a `keep_if_others_in` folder ([`ThirdPartyKept::others_in`]) holds
/// an entry that is neither one of the install's own placements nor a third party it placed —
/// another mod may need this one, so all of it stays.
pub const KEPT_OTHERS_IN_FOLDER: &str = "others-in-folder";

/// [`ThirdPartyKept::reason`]: a file of ours changed since it was placed (the player's now), or
/// a link or a folder stands in its place: it stays, while the files that still have our digest
/// go.
pub const KEPT_CHANGED: &str = "changed";

/// `zip-unsafe-entry`'s `reason` for an entry of a third party's archive that would land outside
/// its `folder`.
const OUTSIDE_FOLDER: &str = "outside-folder";

/// The only host a `url` or a `page` may name.
const GITHUB: &str = "github.com";

/// [`crate::Progress::stage`] for [`install_third_party`].
const STAGE: &str = "third-party";

/// The keys an entry has, every one required.
const KEYS: &[&str] = &[
    "id",
    "name",
    "author",
    "license",
    "page",
    "url",
    "version",
    "sha256",
    "size",
    "folder",
    "keep_if_others_in",
    "why",
];

/// One `[[integration.third_party]]` entry, as [`crate::Manifest::parse`] checked it (the module
/// docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThirdParty {
    pub id: String,
    pub name: String,
    pub author: String,
    pub license: String,
    /// The author's page for this version: what the consent sheet links, and where the player
    /// installs it by hand when the download fails.
    pub page: String,
    /// The release asset: `https://github.com/<owner>/<repo>/releases/download/<tag>/<file>`.
    pub url: String,
    pub version: String,
    /// The archive's SHA-256, lower-case hex.
    pub sha256: String,
    /// The archive's size in bytes: the most the download may be.
    pub size: u64,
    /// Below `${game_root}`, `/`-separated: every file of the archive lands below it.
    pub folder: String,
    /// Folders below `${game_root}` whose entries are judged at uninstall ([`KEPT_OTHERS_IN_FOLDER`]).
    pub keep_if_others_in: Vec<String>,
    /// Why the integration needs it: one sentence per language tag, `en` among them.
    pub why: BTreeMap<String, String>,
}

/// One third party as the consent sheet shows it: [`crate::InstallPlan::third_party`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThirdPartyPlan {
    pub id: String,
    pub name: String,
    pub author: String,
    pub license: String,
    pub page: String,
    pub url: String,
    pub version: String,
    pub sha256: String,
    pub size: u64,
    /// Below `${game_root}`, `/`-separated.
    pub folder: String,
    pub why: BTreeMap<String, String>,
    /// The folder holds something already (in any letter case, through links, as the game sees
    /// it) that no install in this profile put there: the player's own copy, used as it is —
    /// nothing is downloaded. Judged again when [`install_third_party`] runs.
    pub present: bool,
}

impl ThirdPartyPlan {
    fn of(t: &ThirdParty, present: bool) -> ThirdPartyPlan {
        ThirdPartyPlan {
            id: t.id.clone(),
            name: t.name.clone(),
            author: t.author.clone(),
            license: t.license.clone(),
            page: t.page.clone(),
            url: t.url.clone(),
            version: t.version.clone(),
            sha256: t.sha256.clone(),
            size: t.size,
            folder: t.folder.clone(),
            why: t.why.clone(),
            present,
        }
    }
}

/// A third party an install placed: [`crate::Ledger::third_party`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerThirdParty {
    pub id: String,
    pub name: String,
    pub version: String,
    /// The archive's SHA-256.
    pub sha256: String,
    /// Below `${game_root}`, `/`-separated.
    pub folder: String,
    /// As the manifest said when it was placed or last carried over: the uninstall reads this,
    /// never the manifest.
    pub keep_if_others_in: Vec<String>,
    /// Each file it placed, `rel` below `folder`, with its digest.
    pub files: Vec<LedgerFile>,
}

impl LedgerThirdParty {
    /// Whether this record is the entry `id` of digest `sha256` in `folder`: what an update
    /// carries over.
    fn is(&self, id: &str, sha256: &str, folder: &str) -> bool {
        self.id == id && self.sha256 == sha256 && self.folder.eq_ignore_ascii_case(folder)
    }
}

/// What [`install_third_party`] did, one entry per `[[integration.third_party]]`, in the
/// manifest's order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ThirdPartyReport {
    pub entries: Vec<ThirdPartyEntry>,
}

/// One third party, and what became of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThirdPartyEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    /// The author's page: where the player gets it by hand when it is [`ThirdPartyOutcome::Unavailable`].
    pub page: String,
    /// Below `${game_root}`.
    pub folder: String,
    #[serde(flatten)]
    pub outcome: ThirdPartyOutcome,
}

/// What became of one third party (`outcome` in the JSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "kebab-case")]
pub enum ThirdPartyOutcome {
    /// Ours, in place and recorded: downloaded now, or (`downloaded` false) placed by the install
    /// this one updated and carried over.
    Placed { files: u32, downloaded: bool },
    /// The folder holds the player's own copy: used as it is, nothing downloaded or recorded.
    Theirs,
    /// Not placed, and nothing of it left behind: the download failed, or the archive was not
    /// what the manifest pins, or could not be unpacked (`error`). The integration is installed
    /// and works without it; the player can install it by hand from the entry's `page`.
    Unavailable { error: LauncherError },
}

/// A third party an uninstall left in the game: [`crate::UninstallReport::kept_third_party`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThirdPartyKept {
    pub id: String,
    pub name: String,
    /// Where it stays, below `${game_root}`: what the player removes by hand if they wish.
    pub folder: String,
    /// [`KEPT_OTHERS_IN_FOLDER`] or [`KEPT_CHANGED`].
    pub reason: String,
    /// The `keep_if_others_in` folder that holds someone else's entry ([`KEPT_OTHERS_IN_FOLDER`]
    /// only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub others_in: Option<String>,
}

fn source(field: &str, reason: &str) -> LauncherError {
    LauncherError::new(codes::THIRD_PARTY_SOURCE)
        .with("field", field)
        .with("reason", reason)
}

/// One path segment of a GitHub URL a manifest may write: ASCII letters, digits, `.`, `_`, `+`,
/// `-`, never `.` or `..` alone. No `%` (an escape could spell a `..` or a `/`), `?`, `#`, `@`,
/// `:` or anything else a URL could be bent with.
fn is_url_segment(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.len() <= 255
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

/// The path segments of `url` when it is `https://github.com/<segments>`, every segment one
/// [`is_url_segment`] allows; the refusal's `reason` otherwise.
fn github_segments(url: &str) -> std::result::Result<Vec<&str>, &'static str> {
    let Some(rest) = url.strip_prefix("https://") else {
        return Err("not-https");
    };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if host != GITHUB {
        return Err("host");
    }
    let segments: Vec<&str> = path.split('/').collect();
    if !segments.iter().all(|s| is_url_segment(s)) {
        return Err("path");
    }
    Ok(segments)
}

/// `(owner, repo)` of a release asset's URL,
/// `https://github.com/<owner>/<repo>/releases/download/<tag>/<file>`; the refusal's `reason`
/// otherwise.
fn release_asset(url: &str) -> std::result::Result<(&str, &str), &'static str> {
    match github_segments(url)?.as_slice() {
        [owner, repo, "releases", "download", _tag, _file] => Ok((owner, repo)),
        _ => Err("path"),
    }
}

/// A page of the repository `owner/repo`: `https://github.com/<owner>/<repo>[/…]` (GitHub reads
/// an owner and a repository in any letter case); the refusal's `reason` otherwise.
fn check_page(page: &str, owner: &str, repo: &str) -> std::result::Result<(), &'static str> {
    match github_segments(page)?.as_slice() {
        [o, r, ..] if o.eq_ignore_ascii_case(owner) && r.eq_ignore_ascii_case(repo) => Ok(()),
        [_, _, ..] => Err("other-repo"),
        _ => Err("path"),
    }
}

/// A language tag `why` may key a sentence by: `en`, `ru`, `pt-BR`, `zh-Hans` — two or three
/// lower-case letters, then subtags of 1 to 8 letters or digits.
fn is_language_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let first = parts.next().unwrap_or_default();
    (2..=3).contains(&first.len())
        && first.bytes().all(|b| b.is_ascii_lowercase())
        && parts.all(|p| (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// A folder below `${game_root}` as a manifest writes it (`key` names it): its checked
/// components, or `path-escapes{path, key}` for an empty path, a root, `..`, a drive, a `\`, a
/// component no platform keeps as written, or a placeholder.
fn folder_components(folder: &str, key: &str) -> Result<Vec<String>> {
    if folder.contains("${") {
        return Err(LauncherError::new(codes::PATH_ESCAPES)
            .with("path", folder)
            .with("key", key));
    }
    checked_rel(folder).map_err(|e| e.with("key", key))
}

/// Whether one of the folders `a` and `b` (components) is the other or inside it, in any letter
/// case.
fn nested(a: &[String], b: &[String]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.eq_ignore_ascii_case(y))
}

/// `why`: a table of language tag → one non-empty sentence, `en` among them.
fn read_why(v: Option<&toml::Value>, key: &str) -> Result<BTreeMap<String, String>> {
    let Some(v) = v else {
        return Err(invalid(key, "missing"));
    };
    let toml::Value::Table(t) = v else {
        return Err(invalid(key, "a table of language → sentence"));
    };
    let mut out = BTreeMap::new();
    for (lang, text) in t {
        let at = format!("{key}.{lang}");
        if !is_language_tag(lang) {
            return Err(invalid(&at, "not a language tag"));
        }
        match text {
            toml::Value::String(s) if !s.trim().is_empty() => {
                out.insert(lang.clone(), s.clone());
            }
            toml::Value::String(_) => return Err(invalid(&at, "empty")),
            _ => return Err(invalid(&at, "must be a string")),
        }
    }
    if !out.contains_key("en") {
        return Err(invalid(&format!("{key}.en"), "missing"));
    }
    Ok(out)
}

/// `[[integration.third_party]]` as [`crate::Manifest::parse`] reads it: every entry and its
/// rules (the module docs), in the manifest's order.
pub(crate) fn read_table(v: &toml::Value) -> Result<Vec<ThirdParty>> {
    let name = format!("integration.{TABLE}");
    let toml::Value::Array(items) = v else {
        return Err(invalid(&name, "must be an array of tables"));
    };
    let mut out: Vec<ThirdParty> = Vec::with_capacity(items.len());
    let mut folders: Vec<Vec<String>> = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let at = format!("{name}[{i}]");
        let toml::Value::Table(t) = item else {
            return Err(invalid(&at, "must be a table"));
        };
        if let Some(k) = t.keys().find(|k| !KEYS.contains(&k.as_str())) {
            return Err(LauncherError::new(codes::UNKNOWN_KEY).with("key", format!("{at}.{k}")));
        }
        let text = |k: &str| -> Result<String> {
            match t.get(k) {
                Some(toml::Value::String(s)) if !s.trim().is_empty() => Ok(s.clone()),
                Some(toml::Value::String(_)) => Err(invalid(&format!("{at}.{k}"), "empty")),
                Some(_) => Err(invalid(&format!("{at}.{k}"), "must be a string")),
                None => Err(invalid(&format!("{at}.{k}"), "missing")),
            }
        };
        let id = text("id")?;
        if !folder_id_ok(&id) {
            return Err(invalid(
                &format!("{at}.id"),
                "[a-z0-9._-]{1,64}, not dot-led",
            ));
        }
        if out.iter().any(|o| o.id == id) {
            return Err(invalid(&format!("{at}.id"), "named twice"));
        }
        let url = text("url")?;
        let (owner, repo) =
            release_asset(&url).map_err(|reason| source(&format!("{at}.url"), reason))?;
        let page = text("page")?;
        check_page(&page, owner, repo).map_err(|reason| source(&format!("{at}.page"), reason))?;
        let sha256 = normalize_hex(&text("sha256")?)
            .ok_or_else(|| invalid(&format!("{at}.sha256"), "64 hex digits"))?;
        let size = match t.get("size") {
            Some(toml::Value::Integer(n)) if *n > 0 && n.unsigned_abs() <= MAX_DOWNLOAD_BYTES => {
                n.unsigned_abs()
            }
            Some(_) => {
                return Err(invalid(
                    &format!("{at}.size"),
                    format!("1 to {MAX_DOWNLOAD_BYTES} bytes"),
                ));
            }
            None => return Err(invalid(&format!("{at}.size"), "missing")),
        };
        let folder = text("folder")?;
        let comps = folder_components(&folder, &format!("{at}.folder"))?;
        if let Some(n) = folders.iter().position(|f| nested(f, &comps)) {
            return Err(invalid(
                &format!("{at}.folder"),
                format!("overlaps {name}[{n}].folder"),
            ));
        }
        let keep_key = format!("{at}.keep_if_others_in");
        let keep = match t.get("keep_if_others_in") {
            Some(v) => string_list(v, &keep_key)?,
            None => return Err(invalid(&keep_key, "missing")),
        };
        for (n, k) in keep.iter().enumerate() {
            folder_components(k, &format!("{keep_key}[{n}]"))?;
        }
        let why = read_why(t.get("why"), &format!("{at}.why"))?;
        out.push(ThirdParty {
            id,
            name: text("name")?,
            author: text("author")?,
            license: text("license")?,
            page,
            url,
            version: text("version")?,
            sha256,
            size,
            folder,
            keep_if_others_in: keep,
            why,
        });
        folders.push(comps);
    }
    Ok(out)
}

/// `manifest-invalid{key=integration.third_party[i].folder}` when one of `game_files` (each
/// `(n, destination)`) goes below a third party's folder through `${game_root}`: that folder is
/// the third party's alone, or the player's copy and ours could never be told apart.
pub(crate) fn check_game_files(
    list: &[ThirdParty],
    game_files: impl Iterator<Item = (usize, JailPath)>,
) -> Result<()> {
    let dests: Vec<(usize, JailPath)> = game_files
        .filter(|(_, d)| d.root == Root::Install)
        .collect();
    for (i, t) in list.iter().enumerate() {
        let Ok(comps) = checked_rel(&t.folder) else {
            continue;
        };
        if let Some((n, _)) = dests
            .iter()
            .find(|(_, d)| d.rel.len() > comps.len() && nested(&comps, &d.rel))
        {
            return Err(invalid(
                &format!("integration.{TABLE}[{i}].folder"),
                format!("holds game_files[{n}]"),
            ));
        }
    }
    Ok(())
}

/// Whether something is at `folder` below `root` that is not an empty folder — in any letter
/// case, links followed, as the game (and Windows or Wine) would find it: the player's own copy,
/// never written over.
fn holds_something(root: &Path, folder: &str) -> bool {
    let comps: Vec<&str> = folder.split('/').collect();
    let Some(p) = find_any_case(root, &comps) else {
        return false;
    };
    match fs::read_dir(&p) {
        Ok(mut entries) => entries.next().is_some(),
        // A file in its place, or a folder that cannot be read: not ours to write into.
        Err(_) => true,
    }
}

/// Planning: the consent sheet's lines for `m`'s third parties, below the game's install folder
/// `root` (canonical). `installed` is the ledger of the profile, if any: a folder it recorded a
/// third party in (for this same game folder) is ours, never [`ThirdPartyPlan::present`].
pub(crate) fn plan(m: &Manifest, root: &Path, installed: Option<&Ledger>) -> Vec<ThirdPartyPlan> {
    let recorded = installed
        .filter(|l| l.game.dir == plain(root))
        .map(|l| l.third_party.as_slice())
        .unwrap_or_default();
    m.third_party()
        .iter()
        .map(|t| {
            let ours = recorded
                .iter()
                .any(|r| r.folder.eq_ignore_ascii_case(&t.folder));
            ThirdPartyPlan::of(t, !ours && holds_something(root, &t.folder))
        })
        .collect()
}

/// An update: `old`'s records of the entries `m` declares again — same id, digest and folder, in
/// the same game folder `root` — carried into the new ledger, each with the new manifest's name,
/// version and `keep_if_others_in`. What [`undo`] passes over for the same plan
/// ([`verdicts`]' `again`).
pub(crate) fn carried(old: &Ledger, m: &Manifest, root: &Path) -> Vec<LedgerThirdParty> {
    if old.game.dir != plain(root) {
        return Vec::new();
    }
    m.third_party()
        .iter()
        .filter_map(|t| {
            let r = old
                .third_party
                .iter()
                .find(|r| r.is(&t.id, &t.sha256, &t.folder))?;
            Some(LedgerThirdParty {
                name: t.name.clone(),
                version: t.version.clone(),
                keep_if_others_in: t.keep_if_others_in.clone(),
                ..r.clone()
            })
        })
        .collect()
}

/// Downloads and places every third party `plan` lists — the step a caller runs right after a
/// successful [`crate::install`] of `plan`; the integration is installed whatever happens here.
///
/// Under the profile lock: the profile's ledger must be this plan's install, done
/// (`installed` state, the plan's integration and source, the same game folder `game` names),
/// else `not-installed` or `plan-stale{detail=ledger}`; refused while the game runs
/// (`game-running`). What is downloaded is the INSTALLED manifest's (the ledger's copy, parsed
/// again), never the plan's own words, and the plan must list exactly that
/// (`plan-stale{detail=third-party}`). Then per entry, in the manifest's order (the module docs):
/// carried over by an update (`placed`, `downloaded` false); the folder holds the player's own
/// copy (`theirs`); or fetched through `fetch` — its URL checked again first, at most its pinned
/// size, its digest checked before a byte is unpacked — unpacked into a temporary folder,
/// recorded in the ledger and moved into place (`placed`). A failure of one entry is that
/// entry's [`ThirdPartyOutcome::Unavailable`], with nothing of it left behind; a cancel through
/// `ctx` makes every entry not yet fetched `unavailable{cancelled}`.
pub fn install_third_party(
    plan: &InstallPlan,
    game: &GameTarget,
    fetch: &dyn Fetch,
    ctx: &Ctx,
) -> Result<ThirdPartyReport> {
    let mut report = ThirdPartyReport::default();
    if plan.third_party.is_empty() {
        return Ok(report);
    }
    let stale = |detail: &str| LauncherError::new(codes::PLAN_STALE).with("detail", detail);
    let profile =
        canonical_dir(&plan.profile_dir).map_err(|_| LauncherError::new(codes::NOT_INSTALLED))?;
    let _lock = ProfileLock::acquire(&profile)?;
    let Some(mut ledger) = ledger::read(&profile)? else {
        return Err(LauncherError::new(codes::NOT_INSTALLED));
    };
    if ledger.state != LedgerState::Installed
        || ledger.integration.id != plan.integration.id
        || ledger.source.sha256 != plan.source_sha256
    {
        return Err(stale("ledger"));
    }
    let root = canonical_dir(&game.dir)?;
    if ledger.game.dir != plain(&root) {
        return Err(stale("ledger"));
    }
    // The manifest the install placed, from its ledger: a plan is the caller's data.
    let m = Manifest::parse(&ledger.manifest)?;
    let wanted = m.third_party();
    let consented = wanted.len() == plan.third_party.len()
        && wanted
            .iter()
            .zip(&plan.third_party)
            .all(|(t, p)| ThirdPartyPlan::of(t, p.present) == *p);
    if !consented {
        return Err(stale("third-party"));
    }
    refuse_if_running(&game.exe_file_name()?)?;

    let total = wanted.len() as u64;
    for (i, t) in wanted.iter().enumerate() {
        let outcome = if let Some(r) = ledger
            .third_party
            .iter()
            .find(|r| r.is(&t.id, &t.sha256, &t.folder))
        {
            ThirdPartyOutcome::Placed {
                files: r.files.len() as u32,
                downloaded: false,
            }
        } else if holds_something(&root, &t.folder) {
            ThirdPartyOutcome::Theirs
        } else {
            match ctx
                .check()
                .and_then(|()| fetch_and_place(t, &root, fetch, &profile, &mut ledger))
            {
                Ok(files) => ThirdPartyOutcome::Placed {
                    files,
                    downloaded: true,
                },
                Err(error) => ThirdPartyOutcome::Unavailable { error },
            }
        };
        report.entries.push(ThirdPartyEntry {
            id: t.id.clone(),
            name: t.name.clone(),
            version: t.version.clone(),
            page: t.page.clone(),
            folder: t.folder.clone(),
            outcome,
        });
        ctx.report(STAGE, i as u64 + 1, total);
    }
    Ok(report)
}

/// One third party: fetched from its author's release (the URL checked once more before anything
/// is asked), checked, unpacked and placed below `root`, recorded in `ledger`. Returns how many
/// files it placed.
fn fetch_and_place(
    t: &ThirdParty,
    root: &Path,
    fetch: &dyn Fetch,
    profile: &Path,
    ledger: &mut Ledger,
) -> Result<u32> {
    release_asset(&t.url).map_err(|reason| source("url", reason))?;
    let zip = fetch_verified(fetch, &t.url, &t.sha256, t.size)?;
    let folder = checked_rel(&t.folder)?;
    let files = unpack(&zip, &folder)?;
    place(root, t, &folder, &files, profile, ledger)
}

/// The files of a third party's archive, each as `(components below folder, bytes)`, in the
/// archive's order: every entry held to the release's own hygiene ([`checked_zip`]), every file
/// below `folder` and every folder entry on the way to it, it, or below it, compared exactly as
/// written (`zip-unsafe-entry{entry, reason=outside-folder, folder}` otherwise); each file read
/// to exactly its declared size. An archive with no file below `folder` places nothing:
/// `zip-unsafe-entry{reason=outside-folder}` too.
fn unpack(zip: &[u8], folder: &[String]) -> Result<Vec<(Vec<String>, Vec<u8>)>> {
    let CheckedZip {
        mut ar, entries, ..
    } = checked_zip(zip, &Limits::default())?;
    let outside =
        |entry: &str| unsafe_entry(entry, OUTSIDE_FOLDER).with("folder", folder.join("/"));
    let mut out = Vec::new();
    for e in &entries {
        let comps: Vec<&str> = e.name.split('/').collect();
        let below =
            comps.len() > folder.len() && folder.iter().zip(&comps).all(|(f, c)| f.as_str() == *c);
        if e.is_dir {
            let on_the_way = comps.len() <= folder.len()
                && comps.iter().zip(folder).all(|(c, f)| *c == f.as_str());
            if !below && !on_the_way {
                return Err(outside(&e.name));
            }
            continue;
        }
        if !below {
            return Err(outside(&e.name));
        }
        let bytes = read_entry(&mut ar, e.index, &e.name, e.size)?;
        let rel = comps[folder.len()..]
            .iter()
            .map(|c| (*c).to_owned())
            .collect();
        out.push((rel, bytes));
    }
    if out.is_empty() {
        return Err(outside(""));
    }
    Ok(out)
}

/// Writes `bytes` to `path`, which must not exist: never over anything.
fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| LauncherError::io_at(&e, path))?;
    f.write_all(bytes)
        .and_then(|()| f.sync_all())
        .map_err(|e| LauncherError::io_at(&e, path))
}

/// How many of the folders `parents` (components below `root`) exist, from the top: the rest an
/// install makes, and takes away again when it fails.
fn existing_depth(root: &Path, parents: &[String]) -> usize {
    let mut cur = root.to_path_buf();
    for (n, c) in parents.iter().enumerate() {
        cur.push(c);
        if fs::symlink_metadata(&cur).is_err() {
            return n;
        }
    }
    parents.len()
}

/// Places `files` (from [`unpack`]) as `folder` below `root`: the folders on the way made
/// through the jail ([`make_folders`]: no link followed), every file written new into a
/// temporary folder beside `folder` (a name no manifest can spell, [`temp_name`]), then — with
/// `folder` still absent or an empty folder — the record written into `ledger` and the
/// temporary folder moved into place. On any failure the temporary folder, every folder made on
/// the way and the record go again.
fn place(
    root: &Path,
    t: &ThirdParty,
    folder: &[String],
    files: &[(Vec<String>, Vec<u8>)],
    profile: &Path,
    ledger: &mut Ledger,
) -> Result<u32> {
    let Some((name, parents)) = folder.split_last() else {
        return Err(LauncherError::new(codes::PATH_ESCAPES).with("path", t.folder.clone()));
    };
    let there = existing_depth(root, parents);
    let placed = (|| -> Result<u32> {
        let parent = make_folders(root, parents)?;
        let tmp = parent.join(temp_name(name));
        fs::create_dir(&tmp).map_err(|e| LauncherError::io_at(&e, &tmp))?;
        let moved = (|| -> Result<u32> {
            let mut recorded = Vec::with_capacity(files.len());
            for (rel, bytes) in files {
                let Some((file, dirs)) = rel.split_last() else {
                    continue;
                };
                write_new(&make_folders(&tmp, dirs)?.join(file), bytes)?;
                recorded.push(LedgerFile {
                    rel: rel.join("/"),
                    sha256: sha256_hex(bytes),
                });
            }
            // Still nobody's: absent, or an empty folder (which goes, and comes back on a
            // failure). Anything else arrived meanwhile and is never written over.
            let target = parent.join(name);
            let emptied = match fs::symlink_metadata(&target) {
                Err(e) if e.kind() == ErrorKind::NotFound => false,
                Ok(m) if m.is_dir() && !m.file_type().is_symlink() => {
                    fs::remove_dir(&target).map_err(|e| LauncherError::io_at(&e, &target))?;
                    true
                }
                _ => {
                    return Err(LauncherError::new(codes::GAME_FOLDER_TAKEN)
                        .with("folder", t.folder.clone()));
                }
            };
            let count = recorded.len() as u32;
            // The record before the files, as an install writes its ledger before its first
            // file: a crash between the two leaves a record of files that are not there, which
            // an uninstall passes over.
            ledger.third_party.push(LedgerThirdParty {
                id: t.id.clone(),
                name: t.name.clone(),
                version: t.version.clone(),
                sha256: t.sha256.clone(),
                folder: t.folder.clone(),
                keep_if_others_in: t.keep_if_others_in.clone(),
                files: recorded,
            });
            let moved = ledger::write(profile, ledger).and_then(|()| {
                fs::rename(&tmp, &target).map_err(|e| LauncherError::io_at(&e, &target))
            });
            if let Err(e) = moved {
                ledger.third_party.pop();
                let _ = ledger::write(profile, ledger);
                if emptied {
                    let _ = fs::create_dir(&target);
                }
                return Err(e);
            }
            Ok(count)
        })();
        if moved.is_err() {
            let _ = fs::remove_dir_all(&tmp);
        }
        moved
    })();
    if placed.is_err() {
        // The folders made on the way, deepest first, each only while empty.
        for n in (there + 1..=parents.len()).rev() {
            let _ = fs::remove_dir(
                parents[..n]
                    .iter()
                    .fold(root.to_path_buf(), |p, c| p.join(c)),
            );
        }
    }
    placed
}

/// What undoing a ledger does with one of its third parties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// The plan of the update replacing the ledger declares it again: left as it is, and carried
    /// over ([`carried`]).
    Carry,
    /// A `keep_if_others_in` folder (this one) holds someone else's entry: all of it stays.
    Keep(String),
    /// Its files with our digest go, then the folders they leave empty.
    Remove,
}

/// The components below the install folder of the place `rel` (a ledger's spelling,
/// [`GameDirs::checked`]) names; `None` for a spelling this launcher never writes.
fn below_root(dirs: &GameDirs, rel: &str) -> Option<Vec<String>> {
    let path = dirs.path_of(&GameDirs::checked(rel).ok()?);
    let below = path.strip_prefix(dirs.root()).ok()?;
    Some(
        below
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect(),
    )
}

/// The names directly below the folder `keep` (components below the install folder) that are
/// `ledger`'s own: on the way to one of its game files, or to one of its third parties' folders.
fn own_names(dirs: &GameDirs, ledger: &Ledger, keep: &[String]) -> Vec<String> {
    let game = ledger
        .game_files
        .iter()
        .filter_map(|g| below_root(dirs, &g.rel));
    let third = ledger
        .third_party
        .iter()
        .filter_map(|r| checked_rel(&r.folder).ok());
    game.chain(third)
        .filter(|c| c.len() > keep.len() && nested(keep, c))
        .map(|c| c[keep.len()].clone())
        .collect()
}

/// Whether the folder `keep` (below the install folder, as a ledger records it) holds an entry —
/// in any letter case, links followed, as the game would see it — that is not one of `ledger`'s
/// own ([`own_names`]). A spelling this launcher never writes is someone else's to judge: kept.
fn others_in(dirs: &GameDirs, ledger: &Ledger, keep: &str) -> bool {
    let Ok(comps) = checked_rel(keep) else {
        return true;
    };
    let probe: Vec<&str> = comps.iter().map(String::as_str).collect();
    let Some(dir) = find_any_case(dirs.root(), &probe) else {
        return false;
    };
    let own = own_names(dirs, ledger, &comps);
    let Ok(entries) = fs::read_dir(&dir) else {
        // A file in its place, or a folder that cannot be read: not ours to judge.
        return true;
    };
    entries.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        !own.iter().any(|o| o.eq_ignore_ascii_case(&name))
    })
}

/// What undoing `ledger` (its files in `dirs`) does with each of its third parties, in its
/// order: [`Verdict::Carry`] for one `again` — the plan of the update replacing it — declares
/// again (same id, digest and folder, the same game folder), else [`Verdict::Keep`] while
/// another mod may need it, else [`Verdict::Remove`]. Judged before anything is undone.
pub(crate) fn verdicts(dirs: &GameDirs, ledger: &Ledger, again: &[ThirdPartyPlan]) -> Vec<Verdict> {
    let same_game = ledger.game.dir == plain(dirs.root());
    ledger
        .third_party
        .iter()
        .map(|r| {
            if same_game && again.iter().any(|p| r.is(&p.id, &p.sha256, &p.folder)) {
                return Verdict::Carry;
            }
            match r
                .keep_if_others_in
                .iter()
                .find(|k| others_in(dirs, ledger, k))
            {
                Some(k) => Verdict::Keep(k.clone()),
                None => Verdict::Remove,
            }
        })
        .collect()
}

/// The folders (components below the install folder) of `ledger`'s third parties that stay ours
/// by `verdicts`: carried over, or removed now. A kept one is someone else's from now on.
pub(crate) fn staying_ours(ledger: &Ledger, verdicts: &[Verdict]) -> Vec<Vec<String>> {
    ledger
        .third_party
        .iter()
        .zip(verdicts)
        .filter(|(_, v)| !matches!(v, Verdict::Keep(_)))
        .filter_map(|(r, _)| checked_rel(&r.folder).ok())
        .collect()
}

/// What [`undo`] did.
#[derive(Debug, Default)]
pub(crate) struct Undone {
    /// The ids of the third parties removed ([`crate::UninstallReport::third_party_removed`]).
    pub removed: Vec<String>,
    /// The ones left, and why ([`crate::UninstallReport::kept_third_party`]).
    pub kept: Vec<ThirdPartyKept>,
    /// The spellings (`${game_root}/<folder>/<rel>`) of the files removed: the folders they leave
    /// empty go ([`crate::game_folders`]'s `remove_emptied_parents`).
    pub files: Vec<String>,
}

/// Undoes `ledger`'s third parties by `verdicts` ([`verdicts`]): a carried one is left alone; a
/// kept one is reported; a removed one loses every file that still has our digest — reached
/// through real folders only, a link on the way or in a file's place never followed — and one
/// that changed (or a link or a folder in its place) stays, reported [`KEPT_CHANGED`].
pub(crate) fn undo(dirs: &GameDirs, ledger: &Ledger, verdicts: &[Verdict]) -> Result<Undone> {
    let mut out = Undone::default();
    for (r, v) in ledger.third_party.iter().zip(verdicts) {
        let kept = |reason: &str, others_in: Option<String>| ThirdPartyKept {
            id: r.id.clone(),
            name: r.name.clone(),
            folder: r.folder.clone(),
            reason: reason.to_owned(),
            others_in,
        };
        match v {
            Verdict::Carry => {}
            Verdict::Keep(k) => out.kept.push(kept(KEPT_OTHERS_IN_FOLDER, Some(k.clone()))),
            Verdict::Remove => {
                let mut changed = false;
                for f in &r.files {
                    let Ok(comps) = checked_rel(&format!("{}/{}", r.folder, f.rel)) else {
                        changed = true;
                        continue;
                    };
                    let target = match existing_target(dirs.root(), &comps) {
                        Ok(Some(t)) => t,
                        Ok(None) => continue,
                        Err(e) if e.code == codes::PATH_ESCAPES => {
                            changed = true;
                            continue;
                        }
                        Err(e) => return Err(e),
                    };
                    match file_state(&target) {
                        Ok(FileState::File { sha256 }) if sha256 == f.sha256 => {
                            fs::remove_file(&target)
                                .map_err(|e| LauncherError::io_at(&e, &target))?;
                            out.files.push(format!("{DESTINATION}/{}", comps.join("/")));
                        }
                        Ok(FileState::Absent) => {}
                        Ok(FileState::File { .. }) => changed = true,
                        Err(e) if e.code == codes::PATH_ESCAPES => changed = true,
                        Err(e) => return Err(e),
                    }
                }
                if changed {
                    out.kept.push(kept(KEPT_CHANGED, None));
                } else {
                    out.removed.push(r.id.clone());
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str =
        "https://github.com/someone/fakeware/releases/download/v1.0.0/FakeWare-1.0.0.zip";
    const PAGE: &str = "https://github.com/someone/fakeware/releases/tag/v1.0.0";
    const SHA: &str = "dcbd70c75ea9c73c5e6ae9ff098762a3cce6308e6ad20f8e21b3055937029502";

    /// A first-party manifest with one third party, `edit` applied to its row's lines.
    fn manifest(edit: impl Fn(String) -> String) -> String {
        let row = edit(format!(
            "[[integration.third_party]]\nid = \"fakeware\"\nname = \"FakeWare\"\nauthor = \"someone\"\nlicense = \"MIT\"\npage = \"{PAGE}\"\nurl = \"{URL}\"\nversion = \"1.0.0\"\nsha256 = \"{SHA}\"\nsize = 1234\nfolder = \"red4ext/plugins/FakeWare\"\nkeep_if_others_in = [\"red4ext/plugins\", \"r6/scripts\"]\n[integration.third_party.why]\nen = \"Petting needs FakeWare.\"\nru = \"Для поглаживания нужен FakeWare.\"\n"
        ));
        format!(
            "schema = 1\n\n[integration]\nid = \"astra.example\"\nname = \"Example\"\nversion = \"1.0.0\"\n\n{row}\n[target]\nexe = \"*\"\nplatforms = [\"windows-x64\"]\nanti_cheat = \"none\"\n"
        )
    }

    fn refusal(edit: impl Fn(String) -> String) -> LauncherError {
        Manifest::parse(&manifest(edit)).unwrap_err()
    }

    #[test]
    fn a_row_parses_as_written() {
        let m = Manifest::parse(&manifest(|r| r)).unwrap();
        let [t] = m.third_party() else {
            panic!("one entry")
        };
        assert_eq!(
            (t.id.as_str(), t.size, t.folder.as_str(), t.sha256.as_str()),
            ("fakeware", 1234, "red4ext/plugins/FakeWare", SHA)
        );
        assert_eq!(t.keep_if_others_in, ["red4ext/plugins", "r6/scripts"]);
        assert_eq!(t.why.keys().collect::<Vec<_>>(), ["en", "ru"]);
        // A digest in capitals is the same digest.
        let m = Manifest::parse(&manifest(|r| r.replace(SHA, &SHA.to_ascii_uppercase()))).unwrap();
        assert_eq!(m.third_party()[0].sha256, SHA);
    }

    /// Only the author's GitHub release: https, `github.com` exactly, a release asset's path, and
    /// a page of the same repository.
    #[test]
    fn the_source_is_only_the_authors_github_release() {
        for (url, reason) in [
            (
                "http://github.com/someone/fakeware/releases/download/v1/f.zip",
                "not-https",
            ),
            (
                "HTTPS://github.com/someone/fakeware/releases/download/v1/f.zip",
                "not-https",
            ),
            (
                "https://example.com/someone/fakeware/releases/download/v1/f.zip",
                "host",
            ),
            (
                "https://github.com.evil.example/someone/fakeware/releases/download/v1/f.zip",
                "host",
            ),
            (
                "https://github.com:443/someone/fakeware/releases/download/v1/f.zip",
                "host",
            ),
            (
                "https://user@github.com/someone/fakeware/releases/download/v1/f.zip",
                "host",
            ),
            (
                "https://objects.githubusercontent.com/someone/fakeware/f.zip",
                "host",
            ),
            (
                "https://dl.example.org/gh/someone/fakeware/releases/download/v1/f.zip",
                "host",
            ),
            (
                "https://github.com/someone/fakeware/archive/refs/tags/v1.zip",
                "path",
            ),
            (
                "https://github.com/someone/fakeware/releases/download/v1/f.zip?x=1",
                "path",
            ),
            (
                "https://github.com/someone/fakeware/releases/download/v1/%2e%2e",
                "path",
            ),
            (
                "https://github.com/someone/fakeware/releases/download/../f.zip",
                "path",
            ),
            (
                "https://github.com/someone/fakeware/releases/download/v1/sub/f.zip",
                "path",
            ),
        ] {
            let e = refusal(|r| r.replace(URL, url));
            assert_eq!(
                (e.code, e.param("field"), e.param("reason")),
                (
                    codes::THIRD_PARTY_SOURCE,
                    Some("integration.third_party[0].url"),
                    Some(reason)
                ),
                "{url}"
            );
        }
        for (page, reason) in [
            (
                "https://github.com/other/fakeware/releases/tag/v1.0.0",
                "other-repo",
            ),
            ("https://github.com/someone/other", "other-repo"),
            ("https://github.com/someone", "path"),
            ("http://github.com/someone/fakeware", "not-https"),
            ("https://gitlab.com/someone/fakeware", "host"),
        ] {
            let e = refusal(|r| r.replace(PAGE, page));
            assert_eq!(
                (e.code, e.param("field"), e.param("reason")),
                (
                    codes::THIRD_PARTY_SOURCE,
                    Some("integration.third_party[0].page"),
                    Some(reason)
                ),
                "{page}"
            );
        }
        // The repository's own page, in another letter case (GitHub reads it so).
        Manifest::parse(&manifest(|r| {
            r.replace(PAGE, "https://github.com/Someone/FakeWare")
        }))
        .unwrap();
    }

    #[test]
    fn digest_size_and_shape() {
        for (from, to, key) in [
            (SHA, "abc", "sha256"),
            (SHA, &"g".repeat(64) as &str, "sha256"),
            ("size = 1234", "size = 0", "size"),
            ("size = 1234", "size = -5", "size"),
            ("size = 1234", "size = 268435457", "size"),
            ("size = 1234", "size = \"1234\"", "size"),
            ("id = \"fakeware\"", "id = \"Fake Ware\"", "id"),
            ("id = \"fakeware\"", "id = \".hidden\"", "id"),
            ("version = \"1.0.0\"", "version = \"\"", "version"),
            ("author = \"someone\"", "", "author"),
            (
                "keep_if_others_in = [\"red4ext/plugins\", \"r6/scripts\"]",
                "",
                "keep_if_others_in",
            ),
            ("en = \"Petting needs FakeWare.\"", "de = \"x\"", "why.en"),
            (
                "ru = \"Для поглаживания нужен FakeWare.\"",
                "RU = \"x\"",
                "why.RU",
            ),
            (
                "ru = \"Для поглаживания нужен FakeWare.\"",
                "ru = \" \"",
                "why.ru",
            ),
        ] {
            let e = refusal(|r| r.replace(from, to));
            assert_eq!(
                (e.code, e.param("key")),
                (
                    codes::MANIFEST_INVALID,
                    Some(format!("integration.third_party[0].{key}").as_str())
                ),
                "{to}"
            );
        }
        let e = refusal(|r| format!("{r}{r}"));
        assert_eq!(
            (e.code, e.param("key"), e.param("detail")),
            (
                codes::MANIFEST_INVALID,
                Some("integration.third_party[1].id"),
                Some("named twice")
            )
        );
        // Another id, the folder inside the first one's.
        let e = refusal(|r| {
            let second = r
                .replace("\"fakeware\"", "\"other\"")
                .replace("FakeWare\"\nkeep", "FakeWare/Inner\"\nkeep");
            format!("{r}{second}")
        });
        assert_eq!(
            (e.code, e.param("key")),
            (
                codes::MANIFEST_INVALID,
                Some("integration.third_party[1].folder")
            )
        );
    }

    /// `folder` and the keep folders are relative paths below `${game_root}`, jailed.
    #[test]
    fn folders_stay_below_the_game_root() {
        for bad in [
            "../outside",
            "red4ext/../../x",
            "/abs/olute",
            "C:/Windows",
            "C:",
            "red4ext\\\\plugins",
            "${game_root}/red4ext",
            "red4ext/plugins/",
            "",
            "red4ext/NUL",
        ] {
            let e = refusal(|r| {
                r.replace(
                    "folder = \"red4ext/plugins/FakeWare\"",
                    &format!("folder = \"{bad}\""),
                )
            });
            assert!(
                matches!(e.code, codes::PATH_ESCAPES | codes::MANIFEST_INVALID),
                "{bad}: {e}"
            );
            assert_eq!(
                e.param("key"),
                Some("integration.third_party[0].folder"),
                "{bad}: {e}"
            );
            let e = refusal(|r| r.replace("\"r6/scripts\"", &format!("\"{bad}\"")));
            assert_eq!(
                e.param("key"),
                Some("integration.third_party[0].keep_if_others_in[1]"),
                "{bad}: {e}"
            );
        }
    }

    /// The table acts: an unknown key is refused, never read as nothing.
    #[test]
    fn an_unknown_key_is_refused() {
        let e = refusal(|r| r.replace("size = 1234\n", "size = 1234\nmirror = \"https://x\"\n"));
        assert_eq!(
            (e.code, e.param("key")),
            (
                codes::UNKNOWN_KEY,
                Some("integration.third_party[0].mirror")
            )
        );
        let e = Manifest::parse(&manifest(|_| {
            "[integration.third_party]\nid = \"x\"\n".to_owned()
        }))
        .unwrap_err();
        assert_eq!(
            (e.code, e.param("key")),
            (codes::MANIFEST_INVALID, Some("integration.third_party"))
        );
    }

    /// No game file goes into a third party's folder through `${game_root}`.
    #[test]
    fn no_game_file_below_a_third_partys_folder() {
        let text = manifest(|r| r).replace(
            "anti_cheat = \"none\"\n",
            "anti_cheat = \"none\"\n\n[[game_files]]\nfrom = \"x.dll\"\nto = \"${game_root}/red4ext/plugins/fakeware/x.dll\"\n",
        );
        let e = Manifest::parse(&text).unwrap_err();
        assert_eq!(
            (e.code, e.param("key"), e.param("detail")),
            (
                codes::MANIFEST_INVALID,
                Some("integration.third_party[0].folder"),
                Some("holds game_files[0]")
            )
        );
    }

    #[test]
    fn language_tags() {
        for ok in ["en", "ru", "uk", "pt-BR", "zh-Hans", "fil"] {
            assert!(is_language_tag(ok), "{ok}");
        }
        for bad in ["", "e", "english", "EN", "en-", "en_US", "en-toolongsubtag"] {
            assert!(!is_language_tag(bad), "{bad}");
        }
    }
}
