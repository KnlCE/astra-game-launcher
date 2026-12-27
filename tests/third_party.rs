// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `[[integration.third_party]]` (`src/third_party.rs`): a free mod by someone else that a
//! feature needs, downloaded from its author's GitHub release by [`install_third_party`] after
//! the install, recorded in the ledger, and undone at uninstall unless another mod may need it.
//! The archive here is a FAKE built by the test: no real third party's file is ever in this
//! repository.

mod common;

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

use astra_game_launcher::third_party::{KEPT_CHANGED, KEPT_OTHERS_IN_FOLDER};
use astra_game_launcher::{
    Ctx, EngineSet, Fetch, GameTarget, GiPackage, InstallPlan, LauncherError, Manifest, Platform,
    Provenance, ThirdPartyKept, ThirdPartyOutcome, ThirdPartyReport, codes, install_third_party,
    plan_install, plan_install_in, restore_game_files, uninstall,
};
use common::*;

const EXE: &str = "bin/x64/Cyberpunk2077.exe";
const URL: &str = "https://github.com/someone/fakeware/releases/download/v1.0.0/FakeWare-1.0.0.zip";
const URL2: &str =
    "https://github.com/someone/fakeware/releases/download/v1.1.0/FakeWare-1.1.0.zip";
const PAGE: &str = "https://github.com/someone/fakeware/releases/tag/v1.0.0";
const FOLDER: &str = "red4ext/plugins/FakeWare";
const DLL: &[u8] = b"MZ a fake third-party plugin";
const LICENSE: &[u8] = b"a fake licence text";
const SCRIPT: &[u8] = b"// a fake script";

/// The fake mod as its author would ship it: the folder on the way first (Codeware's own zip
/// opens with `red4ext/plugins/`), then its files, licence included.
fn fakeware(dll: &[u8]) -> Vec<u8> {
    zip(&[
        E::Dir("red4ext/plugins/"),
        E::File("red4ext/plugins/FakeWare/FakeWare.dll", dll),
        E::File("red4ext/plugins/FakeWare/LICENSE", LICENSE),
        E::File("red4ext/plugins/FakeWare/Scripts/FakeWare.reds", SCRIPT),
    ])
}

/// The `[[integration.third_party]]` row for `archive` at `url`.
fn row(url: &str, archive: &[u8]) -> String {
    format!(
        "\n[[integration.third_party]]\nid = \"fakeware\"\nname = \"FakeWare\"\nauthor = \"someone\"\nlicense = \"MIT\"\npage = \"{PAGE}\"\nurl = \"{url}\"\nversion = \"1.0.0\"\nsha256 = \"{}\"\nsize = {}\nfolder = \"{FOLDER}\"\nkeep_if_others_in = [\"red4ext/plugins\", \"r6/scripts\"]\n[integration.third_party.why]\nen = \"Petting needs FakeWare.\"\nru = \"Для поглаживания нужен FakeWare.\"\n",
        sha(archive),
        archive.len()
    )
}

/// A RED4ext loader as its build writes it.
fn red4ext_loader() -> Vec<u8> {
    pe_with_resource(&[
        ("FileDescription", "The loader for RED4ext."),
        ("ProductName", "winmm"),
        ("FileVersion", "1.25.0"),
    ])
}

/// The Cyberpunk-shaped release: RED4ext, our plugin (its bytes `plugin`), and `extra` (rows).
fn release(version: &str, plugin: &[u8], extra: &str) -> GiPackage {
    let m = format!(
        "schema = 1\n\n[integration]\nid = \"astra.cyberpunk2077\"\nname = \"Astra in Cyberpunk 2077\"\nversion = \"{version}\"\nauthors = [\"t\"]\nlicense = \"MIT\"\n\n[target]\nexe = \"{EXE}\"\nplatforms = [\"windows-x64\", \"linux-proton\"]\nanti_cheat = \"none\"\n\n[[game_files]]\nfrom = \"winmm.dll\"\nto = \"${{game}}/winmm.dll\"\n\n[[game_files]]\nfrom = \"red4ext/RED4ext.dll\"\nto = \"${{game_root}}/red4ext/RED4ext.dll\"\n\n[[game_files]]\nfrom = \"AstraRED4/AstraRED4.dll\"\nto = \"${{game_root}}/red4ext/plugins/AstraRED4/AstraRED4.dll\"\n{extra}"
    );
    open(&zip(&[
        E::File("astra-gi.toml", m.as_bytes()),
        E::File("winmm.dll", &red4ext_loader()),
        E::File("red4ext/RED4ext.dll", b"MZ our RED4ext.dll"),
        E::File("AstraRED4/AstraRED4.dll", plugin),
    ]))
    .unwrap()
}

/// The release that needs FakeWare 1.0.0.
fn needs_fakeware() -> GiPackage {
    release("1.0.0", b"MZ AstraRED4.dll", &row(URL, &fakeware(DLL)))
}

/// A `Fetch` that serves fixed bytes per URL, and remembers what it was asked.
#[derive(Default)]
struct FakeFetch {
    serve: Vec<(String, Vec<u8>)>,
    asked: RefCell<Vec<String>>,
}

impl FakeFetch {
    fn serving(url: &str, bytes: Vec<u8>) -> FakeFetch {
        FakeFetch {
            serve: vec![(url.to_owned(), bytes)],
            asked: RefCell::default(),
        }
    }

    fn asked(&self) -> Vec<String> {
        self.asked.borrow().clone()
    }
}

impl Fetch for FakeFetch {
    fn get(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>, LauncherError> {
        self.asked.borrow_mut().push(url.to_owned());
        match self.serve.iter().find(|(u, _)| u == url) {
            Some((_, b)) if b.len() as u64 > max_bytes => Err(LauncherError::new(codes::TOO_LARGE)),
            Some((_, b)) => Ok(b.clone()),
            None => Err(LauncherError::new(codes::FETCH_FAILED).with("reason", "offline")),
        }
    }
}

struct World {
    game: Tmp,
    profiles: Tmp,
}

impl World {
    fn new(name: &str) -> World {
        let game = Tmp::new(&format!("third-party-{name}"));
        write(&game.join(EXE), &pe_with_options(X64, &[], b"game"));
        World {
            game,
            profiles: Tmp::new(&format!("third-party-{name}-profiles")),
        }
    }

    fn root(&self) -> &Path {
        self.game.path()
    }

    fn put(&self, rel: &str, bytes: &[u8]) {
        write(&self.root().join(rel), bytes);
    }

    fn profile(&self) -> PathBuf {
        self.profiles.join("p")
    }

    fn target(&self) -> GameTarget {
        target(self.root(), EXE, None, Platform::Windows)
    }

    fn install(&self, pkg: &GiPackage) -> InstallPlan {
        plan_and_install(pkg, &self.target(), &self.profile())
    }

    fn third_party(&self, plan: &InstallPlan, fetch: &FakeFetch) -> ThirdPartyReport {
        install_third_party(plan, &self.target(), fetch, &Ctx::silent()).unwrap()
    }

    fn ledger(&self) -> serde_json::Value {
        serde_json::from_slice(
            &fs::read(self.profile().join("astra-launcher-ledger.json")).unwrap(),
        )
        .unwrap()
    }
}

fn outcomes(r: &ThirdPartyReport) -> Vec<&ThirdPartyOutcome> {
    r.entries.iter().map(|e| &e.outcome).collect()
}

/// The code of the one entry's `unavailable` error, and its `reason` param.
fn unavailable(r: &ThirdPartyReport) -> (&str, Option<&str>) {
    match outcomes(r).as_slice() {
        [ThirdPartyOutcome::Unavailable { error }] => (error.code, error.param("reason")),
        other => panic!("not one unavailable entry: {other:?}"),
    }
}

/// Downloaded from the author, unpacked as it is into its folder, recorded with each file's
/// digest (schema 8), and gone again at uninstall with every folder it made — RED4ext with it,
/// since the third party's folder is ours and no plugin of the player's needs RED4ext.
#[test]
fn it_is_placed_recorded_and_removed_at_uninstall() {
    let w = World::new("placed");
    let before = snapshot(w.root());
    let plan = w.install(&needs_fakeware());
    let [p] = plan.third_party.as_slice() else {
        panic!("one third party: {:?}", plan.third_party)
    };
    assert_eq!(
        (
            p.id.as_str(),
            p.author.as_str(),
            p.license.as_str(),
            p.page.as_str(),
            p.present
        ),
        ("fakeware", "someone", "MIT", PAGE, false)
    );
    assert_eq!(p.why["en"], "Petting needs FakeWare.");
    // `install` placed none of it.
    assert!(!w.root().join(FOLDER).exists());

    let fetch = FakeFetch::serving(URL, fakeware(DLL));
    let r = w.third_party(&plan, &fetch);
    assert_eq!(
        outcomes(&r),
        [&ThirdPartyOutcome::Placed {
            files: 3,
            downloaded: true
        }]
    );
    assert_eq!(r.entries[0].page, PAGE);
    assert_eq!(fetch.asked(), [URL]);
    assert_eq!(
        fs::read(w.root().join(FOLDER).join("FakeWare.dll")).unwrap(),
        DLL
    );
    assert_eq!(
        fs::read(w.root().join(FOLDER).join("LICENSE")).unwrap(),
        LICENSE
    );
    assert_eq!(
        fs::read(w.root().join(FOLDER).join("Scripts/FakeWare.reds")).unwrap(),
        SCRIPT
    );
    // No temporary folder left beside it.
    let plugins: Vec<String> = fs::read_dir(w.root().join("red4ext/plugins"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(plugins.len(), 2, "{plugins:?}");

    let l = w.ledger();
    assert_eq!(l["schema"], 8);
    assert_eq!(l["state"], "installed");
    let rec = &l["third_party"][0];
    assert_eq!(
        (rec["id"].as_str(), rec["folder"].as_str()),
        (Some("fakeware"), Some(FOLDER))
    );
    assert_eq!(rec["sha256"], sha(&fakeware(DLL)));
    let files: Vec<(&str, &str)> = rec["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["rel"].as_str().unwrap(), f["sha256"].as_str().unwrap()))
        .collect();
    assert!(
        files.contains(&("FakeWare.dll", sha(DLL).as_str())),
        "{files:?}"
    );
    assert!(
        files.contains(&("Scripts/FakeWare.reds", sha(SCRIPT).as_str())),
        "{files:?}"
    );

    // A second run downloads nothing: it is recorded.
    let again = w.third_party(&plan, &fetch);
    assert_eq!(
        outcomes(&again),
        [&ThirdPartyOutcome::Placed {
            files: 3,
            downloaded: false
        }]
    );
    assert_eq!(fetch.asked().len(), 1);

    let u = uninstall(&w.profile(), &w.target()).unwrap();
    assert_eq!(u.third_party_removed, ["fakeware"]);
    assert!(u.kept_third_party.is_empty() && u.kept.is_empty(), "{u:?}");
    assert!(u.warnings.is_empty(), "{u:?}");
    assert_eq!(snapshot(w.root()), before, "the game folder as it was");
}

/// The player's own copy in the folder (in another letter case, too): used as it is — nothing
/// downloaded, nothing recorded — and left exactly as it was at uninstall.
#[test]
fn the_players_own_copy_is_used_and_never_touched() {
    let w = World::new("theirs");
    w.put(
        "red4ext/plugins/fakeware/FakeWare.dll",
        b"MZ their own FakeWare",
    );
    let plan = w.install(&needs_fakeware());
    assert!(plan.third_party[0].present, "{:?}", plan.third_party);
    let theirs = snapshot(&w.root().join("red4ext/plugins/fakeware"));

    let fetch = FakeFetch::serving(URL, fakeware(DLL));
    let r = w.third_party(&plan, &fetch);
    assert_eq!(outcomes(&r), [&ThirdPartyOutcome::Theirs]);
    assert!(fetch.asked().is_empty(), "nothing downloaded");
    assert!(w.ledger().get("third_party").is_none());
    assert_eq!(w.ledger()["schema"], 7);

    let u = uninstall(&w.profile(), &w.target()).unwrap();
    assert!(
        u.third_party_removed.is_empty() && u.kept_third_party.is_empty(),
        "{u:?}"
    );
    assert_eq!(snapshot(&w.root().join("red4ext/plugins/fakeware")), theirs);
}

/// Another mod in a `keep_if_others_in` folder at uninstall (a plugin of the player's below
/// `red4ext/plugins`, or a script of theirs below `r6/scripts`): the third party stays whole,
/// and the report says where and why. Our own plugin's folder never counts.
#[test]
fn another_mod_beside_it_keeps_it_at_uninstall() {
    for (theirs, folder) in [
        ("red4ext/plugins/TweakXL/TweakXL.dll", "red4ext/plugins"),
        ("r6/scripts/their.reds", "r6/scripts"),
    ] {
        let w = World::new("kept");
        let plan = w.install(&needs_fakeware());
        let fetch = FakeFetch::serving(URL, fakeware(DLL));
        w.third_party(&plan, &fetch);
        w.put(theirs, b"the player's");
        let placed = snapshot(&w.root().join(FOLDER));

        let u = uninstall(&w.profile(), &w.target()).unwrap();
        assert_eq!(
            u.kept_third_party,
            [ThirdPartyKept {
                id: "fakeware".into(),
                name: "FakeWare".into(),
                folder: FOLDER.into(),
                reason: KEPT_OTHERS_IN_FOLDER.into(),
                others_in: Some(folder.into()),
            }],
            "{theirs}"
        );
        assert!(u.third_party_removed.is_empty(), "{u:?}");
        assert_eq!(snapshot(&w.root().join(FOLDER)), placed, "{theirs}");
        assert!(w.root().join(theirs).is_file());
        // Our plugin went all the same.
        assert!(
            !w.root().join("red4ext/plugins/AstraRED4").exists(),
            "{theirs}"
        );
    }
}

/// A file of it the player changed stays (theirs now); the files still ours go.
#[test]
fn a_changed_file_stays_and_the_rest_go() {
    let w = World::new("changed");
    let plan = w.install(&needs_fakeware());
    w.third_party(&plan, &FakeFetch::serving(URL, fakeware(DLL)));
    w.put(&format!("{FOLDER}/LICENSE"), b"edited by the player");

    let u = uninstall(&w.profile(), &w.target()).unwrap();
    assert_eq!(u.kept_third_party.len(), 1, "{u:?}");
    assert_eq!(u.kept_third_party[0].reason, KEPT_CHANGED);
    assert_eq!(
        snapshot(&w.root().join(FOLDER))
            .into_keys()
            .collect::<Vec<_>>(),
        ["LICENSE"]
    );
}

/// What the mod writes into its own folder while the game runs.
const LOG: &str = "red4ext/plugins/FakeWare/FakeWare.log";
const SAVED: &str = "red4ext/plugins/FakeWare/Persistent/state.dat";

/// Installed, played and uninstalled: ours gone from its folder, the mod's own files left there.
fn played_and_uninstalled(w: &World) {
    let plan = w.install(&needs_fakeware());
    w.third_party(&plan, &FakeFetch::serving(URL, fakeware(DLL)));
    w.put(LOG, b"a log");
    w.put(SAVED, b"a saved state");
    let u = uninstall(&w.profile(), &w.target()).unwrap();
    assert_eq!(u.third_party_removed, ["fakeware"]);
    assert!(u.kept_third_party.is_empty(), "{u:?}");
    assert!(!w.root().join(FOLDER).join("FakeWare.dll").exists());
    assert_eq!(fs::read(w.root().join(LOG)).unwrap(), b"a log");
    assert_eq!(fs::read(w.root().join(SAVED)).unwrap(), b"a saved state");
}

/// What the mod wrote while the game ran is no copy of the player's: the next install downloads
/// it again beside those files, which stay as they are, and so does the one after.
#[test]
fn what_a_played_game_left_does_not_stop_the_next_install() {
    let w = World::new("played");
    for _ in 0..2 {
        played_and_uninstalled(&w);
        let left = snapshot(w.root());

        let plan = w.install(&needs_fakeware());
        assert!(!plan.third_party[0].present, "{:?}", plan.third_party);
        let fetch = FakeFetch::serving(URL, fakeware(DLL));
        let r = w.third_party(&plan, &fetch);
        assert_eq!(
            outcomes(&r),
            [&ThirdPartyOutcome::Placed {
                files: 3,
                downloaded: true
            }]
        );
        assert_eq!(r.entries[0].leftover, None);
        assert_eq!(fetch.asked(), [URL]);
        assert!(temporaries(&w).is_empty());
        assert_eq!(
            snapshot(&w.root().join(FOLDER))
                .into_keys()
                .collect::<Vec<_>>(),
            [
                "FakeWare.dll",
                "FakeWare.log",
                "LICENSE",
                "Persistent/",
                "Persistent/state.dat",
                "Scripts/",
                "Scripts/FakeWare.reds"
            ]
        );
        assert_eq!(fs::read(w.root().join(LOG)).unwrap(), b"a log");
        assert_eq!(fs::read(w.root().join(SAVED)).unwrap(), b"a saved state");
        assert_eq!(
            w.ledger()["third_party"][0]["files"]
                .as_array()
                .unwrap()
                .len(),
            3
        );

        // Ours go again, and theirs stay as the first uninstall left them.
        uninstall(&w.profile(), &w.target()).unwrap();
        assert_eq!(snapshot(w.root()), left);
    }
}

/// The player puts their own copy in after the uninstall, over what the game left: it is theirs,
/// used as it is and never touched. So is a file of ours they had changed.
#[test]
fn a_copy_of_the_players_beside_what_was_left_is_theirs() {
    let w = World::new("played-theirs");
    played_and_uninstalled(&w);
    w.put(&format!("{FOLDER}/FakeWare.dll"), b"MZ their own FakeWare");
    theirs(&w);

    let w = World::new("played-changed");
    let plan = w.install(&needs_fakeware());
    w.third_party(&plan, &FakeFetch::serving(URL, fakeware(DLL)));
    w.put(LOG, b"a log");
    w.put(&format!("{FOLDER}/FakeWare.dll"), b"MZ their own build");
    let u = uninstall(&w.profile(), &w.target()).unwrap();
    assert_eq!(u.kept_third_party[0].reason, KEPT_CHANGED);
    theirs(&w);
}

/// Only the mod's own logs and saved state are nobody's copy. Anything else in the folder may be a
/// copy the player switched off or is putting in: theirs, whatever lies beside it.
#[test]
fn anything_but_logs_and_saved_state_is_theirs() {
    for rel in [
        "FakeWare.dll.disabled",
        "FakeWare.dll.part",
        "FakeWare.dll/x.txt",
        "Scripts/FakeWare.reds",
        "license",
        "logs/FakeWare.log",
    ] {
        let w = World::new("leftovers-and");
        w.put(LOG, b"a log");
        w.put(SAVED, b"a saved state");
        w.put(&format!("{FOLDER}/{rel}"), b"the player's");
        theirs(&w);
    }
}

/// Logs behind a link are never written beside: the folder is the player's to have moved.
#[cfg(unix)]
#[test]
fn logs_behind_a_link_are_theirs() {
    for linked in [FOLDER, "red4ext/plugins/FakeWare/Persistent"] {
        let w = World::new("leftovers-linked");
        let elsewhere = w.profiles.join("elsewhere");
        write(&elsewhere.join("FakeWare.log"), b"a log");
        let at = w.root().join(linked);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &at).unwrap();
        let plan = w.install(&needs_fakeware());
        assert!(plan.third_party[0].present, "{linked}");
        let r = w.third_party(&plan, &FakeFetch::serving(URL, fakeware(DLL)));
        assert_eq!(outcomes(&r), [&ThirdPartyOutcome::Theirs], "{linked}");
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 1, "{linked}");
    }
}

/// An install over the folder as it is now uses it, downloads nothing, records nothing, and
/// neither it nor its uninstall changes a byte there.
fn theirs(w: &World) {
    let before = snapshot(&w.root().join(FOLDER));
    let plan = w.install(&needs_fakeware());
    assert!(plan.third_party[0].present, "{:?}", plan.third_party);
    let fetch = FakeFetch::serving(URL, fakeware(DLL));
    let r = w.third_party(&plan, &fetch);
    assert_eq!(outcomes(&r), [&ThirdPartyOutcome::Theirs]);
    assert!(fetch.asked().is_empty());
    assert!(w.ledger().get("third_party").is_none());
    uninstall(&w.profile(), &w.target()).unwrap();
    assert_eq!(snapshot(&w.root().join(FOLDER)), before);
}

/// A download that fails, or an archive with a file where the game left one: the entry is
/// `unavailable`, what was left stays as it was, and a later try places it.
#[test]
fn a_failed_download_leaves_what_was_left_as_it_was() {
    let w = World::new("played-offline");
    played_and_uninstalled(&w);
    let left = snapshot(&w.root().join(FOLDER));
    let plan = w.install(&needs_fakeware());
    let r = w.third_party(&plan, &FakeFetch::default());
    assert_eq!(unavailable(&r).0, codes::FETCH_FAILED);
    assert_eq!(snapshot(&w.root().join(FOLDER)), left);
    let r = w.third_party(&plan, &FakeFetch::serving(URL, fakeware(DLL)));
    assert_eq!(
        outcomes(&r),
        [&ThirdPartyOutcome::Placed {
            files: 3,
            downloaded: true
        }]
    );
    uninstall(&w.profile(), &w.target()).unwrap();

    let with_log = zip(&[
        E::File("red4ext/plugins/FakeWare/FakeWare.dll", DLL),
        E::File("red4ext/plugins/FakeWare/fakeware.log", b"the author's"),
    ]);
    let plan = w.install(&release("1.0.0", b"MZ AstraRED4.dll", &row(URL, &with_log)));
    let r = w.third_party(&plan, &FakeFetch::serving(URL, with_log));
    assert_eq!(unavailable(&r).0, codes::GAME_FOLDER_TAKEN);
    assert_eq!(snapshot(&w.root().join(FOLDER)), left);
    assert!(temporaries(&w).is_empty());
}

/// An archive that is not what the manifest pins, or that cannot be had: the entry is
/// `unavailable` with the author's page, and nothing of it is left — the game folder exactly as
/// the install left it, no record. The integration stays installed.
#[test]
fn a_bad_download_leaves_nothing_behind() {
    let w = World::new("bad-download");
    let plan = w.install(&needs_fakeware());
    let installed = snapshot(w.root());
    for (fetch, code) in [
        (
            FakeFetch::serving(URL, fakeware(b"MZ not the pinned build")),
            codes::DIGEST_MISMATCH,
        ),
        (FakeFetch::default(), codes::FETCH_FAILED),
    ] {
        let r = w.third_party(&plan, &fetch);
        assert_eq!(unavailable(&r).0, code);
        assert_eq!(r.entries[0].page, PAGE);
        assert_eq!(snapshot(w.root()), installed, "{code}");
        assert!(w.ledger().get("third_party").is_none(), "{code}");
        assert_eq!(w.ledger()["state"], "installed");
    }
}

/// An archive whose entries would land outside the folder, climb out of the game, or are links:
/// refused before a byte is written, and nothing of it left — not even the folders on the way.
#[test]
fn an_archive_reaching_outside_its_folder_leaves_nothing_behind() {
    let cases: [(&str, Vec<u8>, &str); 5] = [
        (
            "a file beside the folder",
            zip(&[
                E::File("red4ext/plugins/FakeWare/FakeWare.dll", DLL),
                E::File("r6/scripts/evil.reds", SCRIPT),
            ]),
            "outside-folder",
        ),
        (
            "a folder elsewhere",
            zip(&[
                E::Dir("bin/x64/"),
                E::File("red4ext/plugins/FakeWare/FakeWare.dll", DLL),
            ]),
            "outside-folder",
        ),
        (
            "a prefix that is not the folder",
            zip(&[E::File("red4ext/plugins/FakeWareX/x.dll", DLL)]),
            "outside-folder",
        ),
        (
            "a climb out",
            zip(&[
                E::File("red4ext/plugins/FakeWare/FakeWare.dll", DLL),
                E::File("red4ext/plugins/FakeWare/../../../winmm.dll", DLL),
            ]),
            "parent",
        ),
        (
            "a link",
            zip(&[
                E::File("red4ext/plugins/FakeWare/FakeWare.dll", DLL),
                E::Symlink("red4ext/plugins/FakeWare/up", "../../.."),
            ]),
            "symlink",
        ),
    ];
    for (what, archive, reason) in cases {
        // A game with no `red4ext` folder of its own yet: the install makes it, the failed
        // unpack makes nothing.
        let w = World::new("outside");
        let pkg = release("1.0.0", b"MZ AstraRED4.dll", &row(URL, &archive));
        let plan = w.install(&pkg);
        let installed = snapshot(w.root());
        let r = w.third_party(&plan, &FakeFetch::serving(URL, archive));
        assert_eq!(
            unavailable(&r),
            (codes::ZIP_UNSAFE_ENTRY, Some(reason)),
            "{what}"
        );
        assert_eq!(snapshot(w.root()), installed, "{what}");
        assert!(w.ledger().get("third_party").is_none(), "{what}");
    }
}

/// An update whose manifest declares the same third party (id, digest, folder) carries the
/// record over: nothing removed, nothing downloaded again. One that changes its digest carries
/// the old copy over as it is, and the download replaces it; one that drops it undoes it.
#[test]
fn an_update_carries_it_over_and_a_change_replaces_it() {
    let w = World::new("update");
    let fetch = FakeFetch {
        serve: vec![
            (URL.into(), fakeware(DLL)),
            (URL2.into(), fakeware(b"MZ FakeWare 1.1.0")),
        ],
        asked: RefCell::default(),
    };
    let first = w.install(&needs_fakeware());
    w.third_party(&first, &fetch);
    let placed = snapshot(&w.root().join(FOLDER));

    // The same row, a new build of ours.
    let v2 = release("1.1.0", b"MZ AstraRED4.dll v2", &row(URL, &fakeware(DLL)));
    let second = w.install(&v2);
    assert!(!second.third_party[0].present, "ours, not the player's");
    assert_eq!(
        w.ledger()["third_party"][0]["id"],
        "fakeware",
        "carried over"
    );
    assert_eq!(snapshot(&w.root().join(FOLDER)), placed, "untouched");
    let r = w.third_party(&second, &fetch);
    assert_eq!(
        outcomes(&r),
        [&ThirdPartyOutcome::Placed {
            files: 3,
            downloaded: false
        }]
    );
    assert_eq!(fetch.asked(), [URL], "not downloaded again");

    // A new build of the third party: the old copy stays, recorded as it is, until the new one
    // is in hand; then the new one replaces it.
    let v3 = release(
        "1.2.0",
        b"MZ AstraRED4.dll v3",
        &row(URL2, &fakeware(b"MZ FakeWare 1.1.0")),
    );
    let third = w.install(&v3);
    assert!(!third.third_party[0].present, "ours, not the player's");
    assert_eq!(
        snapshot(&w.root().join(FOLDER)),
        placed,
        "still the old build"
    );
    assert_eq!(w.ledger()["third_party"][0]["sha256"], sha(&fakeware(DLL)));
    let r = w.third_party(&third, &fetch);
    assert!(matches!(
        outcomes(&r)[..],
        [ThirdPartyOutcome::Placed {
            downloaded: true,
            ..
        }]
    ));
    assert_eq!(
        fs::read(w.root().join(FOLDER).join("FakeWare.dll")).unwrap(),
        b"MZ FakeWare 1.1.0"
    );
    assert_eq!(
        w.ledger()["third_party"][0]["sha256"],
        sha(&fakeware(b"MZ FakeWare 1.1.0"))
    );

    // Dropped by the next release: undone.
    w.install(&release("1.3.0", b"MZ AstraRED4.dll v4", ""));
    assert!(!w.root().join(FOLDER).exists());
    assert!(w.ledger().get("third_party").is_none());
}

/// The launcher's temporary folders in the game's install folder.
fn temporaries(w: &World) -> Vec<String> {
    fs::read_dir(w.root())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".astra-tmp-"))
        .collect()
}

/// An update to a new build of the third party while another mod sits beside it (a plugin of the
/// player's in `red4ext/plugins`): the copy is still ours to replace, never left to the player as
/// theirs — the old one stays in place and recorded until the new one is in hand, then the new
/// one takes its place. The other mod is never touched.
#[test]
fn a_new_build_replaces_ours_even_beside_another_mod() {
    let w = World::new("replace-beside");
    let new = fakeware(b"MZ FakeWare 1.1.0");
    let fetch = FakeFetch {
        serve: vec![(URL.into(), fakeware(DLL)), (URL2.into(), new.clone())],
        asked: RefCell::default(),
    };
    let first = w.install(&needs_fakeware());
    w.third_party(&first, &fetch);
    w.put("red4ext/plugins/TweakXL/TweakXL.dll", b"the player's");
    let old = snapshot(&w.root().join(FOLDER));

    let plan = w.install(&release("1.1.0", b"MZ AstraRED4.dll v2", &row(URL2, &new)));
    assert!(!plan.third_party[0].present, "ours, not the player's");
    assert_eq!(
        snapshot(&w.root().join(FOLDER)),
        old,
        "the old copy stays until the new one is in hand"
    );
    let l = w.ledger();
    assert_eq!(
        l["third_party"][0]["sha256"],
        sha(&fakeware(DLL)),
        "recorded as the old copy: {l}"
    );

    let r = w.third_party(&plan, &fetch);
    assert_eq!(
        outcomes(&r),
        [&ThirdPartyOutcome::Placed {
            files: 3,
            downloaded: true
        }]
    );
    assert_eq!(
        fs::read(w.root().join(FOLDER).join("FakeWare.dll")).unwrap(),
        b"MZ FakeWare 1.1.0"
    );
    assert_eq!(w.ledger()["third_party"][0]["sha256"], sha(&new));
    assert_eq!(
        fs::read(w.root().join("red4ext/plugins/TweakXL/TweakXL.dll")).unwrap(),
        b"the player's"
    );
    assert!(temporaries(&w).is_empty(), "{:?}", temporaries(&w));

    // Ours at uninstall: kept whole for the other mod, by the same rule as any copy of ours.
    let u = uninstall(&w.profile(), &w.target()).unwrap();
    assert_eq!(u.kept_third_party.len(), 1, "{u:?}");
    assert_eq!(u.kept_third_party[0].reason, KEPT_OTHERS_IN_FOLDER);
}

/// A replacement that cannot be done — the new build cannot be had or is not the pinned one, a
/// file of the old copy was changed by the player, or something of theirs is in its folder —
/// leaves the old copy exactly where it is and recorded as ours: `unavailable`, with the author's
/// page, nothing of the player's touched, nothing downloaded for a copy that is not as placed. A
/// later run, once it can be done, replaces it.
#[test]
fn a_replacement_that_fails_leaves_the_old_copy_ours() {
    let w = World::new("replace-fails");
    let new = fakeware(b"MZ FakeWare 1.1.0");
    let first = w.install(&needs_fakeware());
    w.third_party(&first, &FakeFetch::serving(URL, fakeware(DLL)));
    let plan = w.install(&release("1.1.0", b"MZ AstraRED4.dll v2", &row(URL2, &new)));
    let old = snapshot(w.root());
    let recorded = w.ledger()["third_party"].clone();
    assert_eq!(recorded[0]["sha256"], sha(&fakeware(DLL)), "{recorded}");

    for (fetch, code) in [
        (FakeFetch::default(), codes::FETCH_FAILED),
        (
            FakeFetch::serving(URL2, fakeware(b"MZ FakeWare 9.9.9")),
            codes::DIGEST_MISMATCH,
        ),
    ] {
        let r = w.third_party(&plan, &fetch);
        assert_eq!(unavailable(&r).0, code);
        assert_eq!(r.entries[0].page, PAGE);
        assert_eq!(snapshot(w.root()), old, "{code}");
        assert_eq!(w.ledger()["third_party"], recorded, "{code}");
    }

    for (rel, reason) in [("LICENSE", "changed"), ("their-notes.txt", "not-ours")] {
        let path = w.root().join(FOLDER).join(rel);
        let before = fs::read(&path).ok();
        w.put(&format!("{FOLDER}/{rel}"), b"the player's");
        let changed = snapshot(w.root());
        let fetch = FakeFetch::serving(URL2, new.clone());
        let r = w.third_party(&plan, &fetch);
        assert_eq!(
            unavailable(&r),
            (codes::THIRD_PARTY_CHANGED, Some(reason)),
            "{rel}"
        );
        assert!(fetch.asked().is_empty(), "{rel}: nothing downloaded");
        assert_eq!(snapshot(w.root()), changed, "{rel}");
        assert_eq!(w.ledger()["third_party"], recorded, "{rel}");
        match before {
            Some(b) => fs::write(&path, b).unwrap(),
            None => fs::remove_file(&path).unwrap(),
        }
    }

    let r = w.third_party(&plan, &FakeFetch::serving(URL2, new.clone()));
    assert_eq!(
        outcomes(&r),
        [&ThirdPartyOutcome::Placed {
            files: 3,
            downloaded: true
        }]
    );
    assert_eq!(w.ledger()["third_party"][0]["sha256"], sha(&new));
    assert_eq!(
        fs::read(w.root().join(FOLDER).join("FakeWare.dll")).unwrap(),
        b"MZ FakeWare 1.1.0"
    );
}

/// A copy of ours is used as ours only while every file of it still has its digest. Gone (its
/// folder removed or emptied): the record goes and it is downloaded anew, after a reinstall or by
/// the next run alone. A file missing or changed while others stay: left exactly as it is, still
/// recorded, and `unavailable` (`third-party-changed`); the uninstall then removes only what is
/// still ours.
#[test]
fn a_copy_is_ours_only_while_its_files_are() {
    let same_build = || release("1.1.0", b"MZ AstraRED4.dll v2", &row(URL, &fakeware(DLL)));
    let w = World::new("copy-gone");
    let fetch = FakeFetch::serving(URL, fakeware(DLL));
    let first = w.install(&needs_fakeware());
    w.third_party(&first, &fetch);
    fs::remove_dir_all(w.root().join(FOLDER)).unwrap();
    let again = w.install(&same_build());
    assert!(!again.third_party[0].present);
    assert!(
        w.ledger().get("third_party").is_none(),
        "nothing of it to carry over"
    );
    let r = w.third_party(&again, &fetch);
    assert_eq!(
        outcomes(&r),
        [&ThirdPartyOutcome::Placed {
            files: 3,
            downloaded: true
        }]
    );
    assert_eq!(
        fs::read(w.root().join(FOLDER).join("FakeWare.dll")).unwrap(),
        DLL
    );

    // Emptied, its folders left, and the next run alone.
    for f in ["FakeWare.dll", "LICENSE", "Scripts/FakeWare.reds"] {
        fs::remove_file(w.root().join(FOLDER).join(f)).unwrap();
    }
    let r = w.third_party(&again, &fetch);
    assert_eq!(
        outcomes(&r),
        [&ThirdPartyOutcome::Placed {
            files: 3,
            downloaded: true
        }]
    );
    assert_eq!(fetch.asked().len(), 3);

    for (edit, reason) in [("missing", "missing"), ("changed", "changed")] {
        let w = World::new("copy-partial");
        let fetch = FakeFetch::serving(URL, fakeware(DLL));
        let first = w.install(&needs_fakeware());
        w.third_party(&first, &fetch);
        let dll = w.root().join(FOLDER).join("FakeWare.dll");
        if edit == "missing" {
            fs::remove_file(&dll).unwrap();
        } else {
            fs::write(&dll, b"MZ the player's own build").unwrap();
        }
        let again = w.install(&same_build());
        let as_left = snapshot(&w.root().join(FOLDER));
        let r = w.third_party(&again, &fetch);
        assert_eq!(
            unavailable(&r),
            (codes::THIRD_PARTY_CHANGED, Some(reason)),
            "{edit}"
        );
        assert_eq!(fetch.asked().len(), 1, "{edit}: nothing downloaded");
        assert_eq!(snapshot(&w.root().join(FOLDER)), as_left, "{edit}");
        assert_eq!(
            w.ledger()["third_party"][0]["id"],
            "fakeware",
            "{edit}: still recorded"
        );

        let u = uninstall(&w.profile(), &w.target()).unwrap();
        let left: Vec<String> = if w.root().join(FOLDER).exists() {
            snapshot(&w.root().join(FOLDER)).into_keys().collect()
        } else {
            Vec::new()
        };
        if edit == "missing" {
            assert_eq!(u.third_party_removed, ["fakeware"], "{u:?}");
            assert!(left.is_empty(), "{left:?}");
        } else {
            assert_eq!(u.kept_third_party[0].reason, KEPT_CHANGED, "{u:?}");
            assert_eq!(left, ["FakeWare.dll"]);
        }
    }
}

/// A Cyberpunk-shaped release whose one game file goes to `to`, with FakeWare's folder at
/// `folder`.
fn with_game_file(folder: &str, to: &str) -> Result<GiPackage, LauncherError> {
    let m = format!(
        "schema = 1\n\n[integration]\nid = \"astra.cyberpunk2077\"\nname = \"Astra in Cyberpunk 2077\"\nversion = \"1.0.0\"\nauthors = [\"t\"]\nlicense = \"MIT\"\n\n[target]\nexe = \"{EXE}\"\nplatforms = [\"windows-x64\"]\nanti_cheat = \"none\"\n\n[[game_files]]\nfrom = \"x.dll\"\nto = \"{to}\"\n{}",
        row(URL, &fakeware(DLL)).replace(FOLDER, folder)
    );
    open(&zip(&[
        E::File("astra-gi.toml", m.as_bytes()),
        E::File("x.dll", b"MZ ours"),
    ]))
}

/// No game file in a third party's folder, or in its place: not through `${game}` either, which
/// only planning can judge (the program's folder is inside the install folder), and not a
/// `${game_root}` file that IS the folder.
#[test]
fn no_game_file_lands_in_its_folder() {
    let w = World::new("game-file-in-folder");
    for to in ["${game}/plugins/FakeWare/x.dll", "${game}/plugins/FakeWare"] {
        let pkg = with_game_file("bin/x64/plugins/FakeWare", to).unwrap();
        let e = plan_install(&pkg, &w.target(), &w.profile()).unwrap_err();
        assert_eq!(
            (e.code, e.param("key")),
            (
                codes::MANIFEST_INVALID,
                Some("integration.third_party[0].folder")
            ),
            "{to}"
        );
    }
    let e = with_game_file(FOLDER, "${game_root}/red4ext/plugins/FakeWare").unwrap_err();
    assert_eq!(
        (e.code, e.param("key")),
        (
            codes::MANIFEST_INVALID,
            Some("integration.third_party[0].folder")
        )
    );
}

/// An older release that shipped a file of its own in what is now the third party's folder: that
/// file is the installed integration's, not the player's copy — the sheet does not call it
/// present, the update removes it with the old install, and the third party is downloaded.
#[test]
fn the_old_installs_own_file_in_its_folder_is_not_the_players() {
    let w = World::new("old-own-file");
    let v0 = release(
        "0.9.0",
        b"MZ AstraRED4.dll v0",
        "\n[[game_files]]\nfrom = \"red4ext/RED4ext.dll\"\nto = \"${game_root}/red4ext/plugins/FakeWare/FakeWare.dll\"\n",
    );
    w.install(&v0);
    assert!(w.root().join(FOLDER).join("FakeWare.dll").is_file());

    let plan = w.install(&needs_fakeware());
    assert!(
        !plan.third_party[0].present,
        "the old install's own file, not the player's copy"
    );
    assert!(!w.root().join(FOLDER).exists(), "gone with the old install");
    let r = w.third_party(&plan, &FakeFetch::serving(URL, fakeware(DLL)));
    assert_eq!(
        outcomes(&r),
        [&ThirdPartyOutcome::Placed {
            files: 3,
            downloaded: true
        }]
    );
}

/// `install_third_party` holds the community rule itself: an install whose ledger says it is a
/// community integration's is refused (`community-limit{rule=third-party, id}`), and nothing is
/// asked of the network.
#[test]
fn a_community_install_is_refused_by_the_download_itself() {
    let w = World::new("community-ledger");
    let plan = w.install(&needs_fakeware());
    let mut l = w.ledger();
    l["provenance"] = "community".into();
    fs::write(
        w.profile().join("astra-launcher-ledger.json"),
        serde_json::to_vec_pretty(&l).unwrap(),
    )
    .unwrap();
    let fetch = FakeFetch::serving(URL, fakeware(DLL));
    let e = install_third_party(&plan, &w.target(), &fetch, &Ctx::silent()).unwrap_err();
    assert_eq!(
        (e.code, e.param("rule"), e.param("id")),
        (
            codes::COMMUNITY_LIMIT,
            Some("third-party"),
            Some("fakeware")
        )
    );
    assert!(fetch.asked().is_empty());
    assert!(!w.root().join(FOLDER).exists());
}

/// A temporary folder an earlier run could not remove (an antivirus held a file in it open) goes
/// at the next placement of the same folder, and at the uninstall.
#[test]
fn a_temporary_folder_left_behind_goes_at_the_next_run() {
    let w = World::new("leftover");
    let before = snapshot(w.root());
    let plan = w.install(&needs_fakeware());
    let stale = ".FakeWare.astra-tmp-1-1";
    w.put(&format!("{stale}/FakeWare.dll"), DLL);
    w.third_party(&plan, &FakeFetch::serving(URL, fakeware(DLL)));
    assert!(
        !w.root().join(stale).exists(),
        "removed by the next placement"
    );

    w.put(&format!("{stale}/FakeWare.dll"), DLL);
    uninstall(&w.profile(), &w.target()).unwrap();
    assert_eq!(snapshot(w.root()), before, "and by the uninstall");
}

/// Windows refuses to move a folder while a file in it is open (an antivirus reading a fresh DLL):
/// the replacement waits that out instead of failing.
#[cfg(windows)]
#[test]
fn a_file_held_open_for_a_moment_does_not_stop_the_replacement() {
    let w = World::new("held-open");
    let new = fakeware(b"MZ FakeWare 1.1.0");
    let first = w.install(&needs_fakeware());
    w.third_party(&first, &FakeFetch::serving(URL, fakeware(DLL)));
    let plan = w.install(&release("1.1.0", b"MZ AstraRED4.dll v2", &row(URL2, &new)));
    let dll = w.root().join(FOLDER).join("FakeWare.dll");
    let (opened, wait) = std::sync::mpsc::channel();
    let holder = std::thread::spawn(move || {
        let f = fs::File::open(&dll).unwrap();
        opened.send(()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        drop(f);
    });
    wait.recv().unwrap();
    let r = w.third_party(&plan, &FakeFetch::serving(URL2, new.clone()));
    holder.join().unwrap();
    assert_eq!(
        outcomes(&r),
        [&ThirdPartyOutcome::Placed {
            files: 3,
            downloaded: true
        }]
    );
    assert!(temporaries(&w).is_empty(), "{:?}", temporaries(&w));
}

/// Restoring the game files takes the third party out too (the game folder as before Astra), and
/// the restored ledger records none.
#[test]
fn restoring_the_game_files_removes_it() {
    let w = World::new("restore");
    let before = snapshot(w.root());
    let plan = w.install(&needs_fakeware());
    w.third_party(&plan, &FakeFetch::serving(URL, fakeware(DLL)));
    let r = restore_game_files(&w.profile(), &w.target()).unwrap();
    assert_eq!(r.third_party_removed, ["fakeware"]);
    assert_eq!(snapshot(w.root()), before);
    assert!(w.ledger().get("third_party").is_none());
}

/// What is downloaded is the installed manifest's, and the plan must say exactly that: a plan
/// edited by the caller (another URL) is `plan-stale`, and nothing is asked of the network.
#[test]
fn a_plan_that_is_not_the_installed_manifests_is_stale() {
    let w = World::new("stale");
    let mut plan = w.install(&needs_fakeware());
    plan.third_party[0].url =
        "https://github.com/someone/fakeware/releases/download/v9/Other.zip".into();
    let fetch = FakeFetch::serving(URL, fakeware(DLL));
    let e = install_third_party(&plan, &w.target(), &fetch, &Ctx::silent()).unwrap_err();
    assert_eq!(
        (e.code, e.param("detail")),
        (codes::PLAN_STALE, Some("third-party"))
    );
    assert!(fetch.asked().is_empty());
    // And nothing to do before the install.
    let w = World::new("stale-none");
    let plan = plan_install(&needs_fakeware(), &w.target(), &w.profile()).unwrap();
    let e = install_third_party(&plan, &w.target(), &fetch, &Ctx::silent()).unwrap_err();
    assert_eq!(e.code, codes::NOT_INSTALLED);
}

/// A community integration may not declare one: its plan is refused, and `lint` says so; Astra's
/// own is not asked.
#[test]
fn a_community_integration_may_not_declare_one() {
    let manifest = format!(
        "schema = 1\n\n[integration]\nid = \"someone.example\"\nname = \"Astra in Example\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\n\n[target]\nexe = \"*\"\nplatforms = [\"windows-x64\"]\nanti_cheat = \"none\"\n\n[[files]]\nfrom = \"p.txt\"\nto = \"${{profile}}/p.txt\"\n{}",
        row(URL, &fakeware(DLL))
    );
    let pkg = open(&zip(&[
        E::File("astra-gi.toml", manifest.as_bytes()),
        E::File("p.txt", b"p"),
    ]))
    .unwrap();
    let game = Tmp::new("third-party-community");
    write(&game.join("Game.exe"), b"MZ\x90\0 the game");
    let profiles = Tmp::new("third-party-community-profiles");
    let at = target(game.path(), "Game.exe", None, Platform::Windows);
    let e = plan_install_in(
        &pkg,
        &at,
        &profiles.join("p"),
        &EngineSet::empty(),
        Provenance::Community,
        None,
    )
    .unwrap_err();
    assert_eq!(
        (e.code, e.param("rule"), e.param("id")),
        (
            codes::COMMUNITY_LIMIT,
            Some("third-party"),
            Some("fakeware")
        )
    );
    let m = Manifest::parse(&manifest).unwrap();
    assert!(
        m.lint(false)
            .iter()
            .any(|e| e.param("rule") == Some("third-party"))
    );
    assert!(
        !m.lint(true)
            .iter()
            .any(|e| e.code == codes::COMMUNITY_LIMIT)
    );
    let first_party = plan_install(&pkg, &at, &profiles.join("q")).unwrap();
    assert_eq!(first_party.third_party.len(), 1);
}
