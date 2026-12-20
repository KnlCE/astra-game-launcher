// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Engine detection on synthetic trees, and the anti-cheat markers.
//!
//! Every detection here goes through [`common::identity::checked`]: each tree is also held
//! against launcher 0.4.1's detector (canary C1) and against a hostile set of engine
//! descriptors (canary C1c).

mod common;

use std::path::{Path, PathBuf};

use astra_game_launcher::{
    Binary, Confidence, Detection, Engine, ExePick, Result, unity_version_parts,
};
use common::*;

fn detect(dir: &Path) -> Result<Detection> {
    Ok(identity::checked(dir, None))
}

fn detect_with(dir: &Path, hint: Option<&str>) -> Result<Detection> {
    Ok(identity::checked(dir, hint))
}

/// The built-in engine detected (`Engine::Unknown` included).
fn eng(d: &Detection) -> Engine {
    d.engine.builtin().expect("a built-in engine")
}

#[test]
fn unity_mono_for_windows() {
    let t = Tmp::new("mono");
    unity_game(t.path(), "Lethal Company");
    write(&t.join("UnityCrashHandler64.exe"), b"MZ");
    let d = detect(t.path()).unwrap();
    assert_eq!(
        (eng(&d), d.confidence, d.binary),
        (Engine::UnityMono, Confidence::High, Binary::Windows)
    );
    assert_eq!(d.exe, Some(PathBuf::from("Lethal Company.exe")));
    assert!(d.anti_cheat.is_empty());
}

#[test]
fn unity_mono_native_linux_is_detected_as_linux() {
    let t = Tmp::new("mono-linux");
    write(&t.join("Game.x86_64"), b"\x7fELF");
    write(&t.join("UnityPlayer.so"), b"\x7fELF");
    write(&t.join("Game_Data/Managed/Assembly-CSharp.dll"), b"MZ");
    let d = detect(t.path()).unwrap();
    assert_eq!((eng(&d), d.binary), (Engine::UnityMono, Binary::Linux));
    assert_eq!(d.exe, Some(PathBuf::from("Game.x86_64")));
}

#[test]
fn the_unity_version_comes_from_the_data_folders_header() {
    let t = Tmp::new("il2cpp-version");
    write(&t.join("Game.exe"), b"MZ");
    write(&t.join("UnityPlayer.dll"), b"MZ");
    write(&t.join("GameAssembly.dll"), b"MZ");
    // A serialized-file header: sizes and offsets (digits among them), then the version.
    let mut header = vec![0u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x16, b'1', b'2', 0, 0];
    header.extend_from_slice(b"6000.3.1f1\0");
    write(&t.join("Game_Data/globalgamemanagers"), &header);
    let d = detect(t.path()).unwrap();
    assert_eq!(eng(&d), Engine::UnityIl2cpp);
    assert_eq!(d.unity_version.as_deref(), Some("6000.3.1f1"));
    assert_eq!(unity_version_parts("6000.3.1f1"), Some((6000, 3)));
}

#[test]
fn a_bundle_header_names_the_engine_not_its_own_format() {
    let t = Tmp::new("bundle-version");
    unity_game(t.path(), "Game");
    // UnityFS: magic, format, the bundle's own `5.x.x` version, then the engine's.
    let mut header = b"UnityFS\0\0\0\0\x08".to_vec();
    header.extend_from_slice(b"5.6.0\0");
    header.extend_from_slice(b"2021.3.16f1\0");
    write(&t.join("Game_Data/data.unity3d"), &header);
    let d = detect(t.path()).unwrap();
    assert_eq!(d.unity_version.as_deref(), Some("2021.3.16f1"));
}

#[test]
fn no_version_is_read_when_no_file_says_one() {
    let t = Tmp::new("no-version");
    unity_game(t.path(), "Game");
    write(
        &t.join("Game_Data/globalgamemanagers"),
        b"\0\0no version here 1.2.3\0",
    );
    assert_eq!(detect(t.path()).unwrap().unity_version, None);
    assert_eq!(unity_version_parts("garbage"), None);
}

#[test]
fn unity_il2cpp() {
    let t = Tmp::new("il2cpp");
    write(&t.join("Game.exe"), b"MZ");
    write(&t.join("UnityPlayer.dll"), b"MZ");
    write(&t.join("GameAssembly.dll"), b"MZ");
    write(
        &t.join("Game_Data/il2cpp_data/Metadata/global-metadata.dat"),
        b"x",
    );
    let d = detect(t.path()).unwrap();
    assert_eq!(
        (eng(&d), d.confidence, d.binary),
        (Engine::UnityIl2cpp, Confidence::High, Binary::Windows)
    );
}

#[test]
fn unreal() {
    let t = Tmp::new("unreal");
    write(&t.join("Game.exe"), b"MZ launcher");
    write(
        &t.join("Game/Binaries/Win64/Game-Win64-Shipping.exe"),
        b"MZ",
    );
    write(
        &t.join("Game/Content/Paks/Game-WindowsNoEditor.pak"),
        b"pak",
    );
    let d = detect(t.path()).unwrap();
    assert_eq!(
        (eng(&d), d.confidence, d.binary),
        (Engine::Unreal, Confidence::High, Binary::Windows)
    );
    assert_eq!(
        d.exe,
        Some(PathBuf::from("Game/Binaries/Win64/Game-Win64-Shipping.exe"))
    );
}

/// A modular Unreal game, Satisfactory's shape: the engine's own program in
/// `Engine/Binaries/Win64/` beside the build's module list, the project's code and paks in a
/// folder beside `Engine/`, a bootstrapper at the top. Launcher 0.4.1 found no program here, so
/// this tree is C1's declared exception `unreal-modular` (tests/divergence.rs pins 0.4.1's side)
/// and is asked of this crate alone, not through `checked`.
fn modular_unreal_game(dir: &Path) {
    write(&dir.join("FactoryGameSteam.exe"), b"MZ bootstrap");
    let engine = dir.join("Engine/Binaries/Win64");
    write(&engine.join("FactoryGameSteam-Win64-Shipping.exe"), b"MZ");
    write(
        &engine.join("FactoryGameSteam-Win64-Shipping.modules"),
        b"{}",
    );
    write(
        &engine.join("FactoryGameSteam-Core-Win64-Shipping.dll"),
        b"MZ",
    );
    write(&engine.join("CrashReportClient.exe"), b"MZ");
    write(
        &dir.join("FactoryGame/Binaries/Win64/FactoryGameSteam-FactoryGame-Win64-Shipping.dll"),
        b"MZ",
    );
    write(
        &dir.join("FactoryGame/Content/Paks/FactoryGame-Windows.pak"),
        b"pak",
    );
}

#[test]
fn a_modular_unreal_game_runs_the_engines_own_program() {
    let t = Tmp::new("unreal-modular");
    modular_unreal_game(t.path());
    for hint in [None, Some("FactoryGameSteam.exe")] {
        let d = astra_game_launcher::detect_with(t.path(), hint).unwrap();
        assert_eq!(
            (eng(&d), d.confidence, d.binary),
            (Engine::Unreal, Confidence::High, Binary::Windows),
            "hint {hint:?}"
        );
        assert_eq!(
            d.exe,
            p("Engine/Binaries/Win64/FactoryGameSteam-Win64-Shipping.exe"),
            "hint {hint:?}"
        );
        assert_eq!(
            d.evidence,
            p("Engine/Binaries/Win64/FactoryGameSteam-Win64-Shipping.modules"),
            "the module list says why"
        );
    }
}

#[test]
fn a_shipping_program_beside_a_module_list_outside_engine_is_not_the_modular_shape() {
    // Without the module list: no modular build, and every rule still skips `Engine/` (0.4.1).
    let t = Tmp::new("unreal-modular-no-list");
    modular_unreal_game(t.path());
    std::fs::remove_file(t.join("Engine/Binaries/Win64/FactoryGameSteam-Win64-Shipping.modules"))
        .unwrap();
    let d = detect(t.path()).unwrap();
    assert_eq!(
        (eng(&d), d.confidence, d.exe),
        (Engine::Unreal, Confidence::Low, None)
    );

    // A module list beside a program in some other project's `Binaries/Win64/`: the rule asks
    // for `Engine/` itself, so the project's own rules answer, as 0.4.1's did.
    let t = Tmp::new("unreal-modular-elsewhere");
    write(
        &t.join("Tool/Binaries/Win64/Tool-Win64-Shipping.exe"),
        b"MZ",
    );
    write(
        &t.join("Tool/Binaries/Win64/Tool-Win64-Shipping.modules"),
        b"{}",
    );
    let d = detect(t.path()).unwrap();
    assert_eq!(
        (eng(&d), d.confidence),
        (Engine::Unreal, Confidence::Low),
        "the half pairing, no paks"
    );
}

#[test]
fn godot_with_a_pck_beside_the_exe() {
    let t = Tmp::new("godot");
    write(&t.join("Game.exe"), b"MZ");
    write(&t.join("Game.pck"), b"GDPC");
    let d = detect(t.path()).unwrap();
    assert_eq!((eng(&d), d.confidence), (Engine::Godot, Confidence::High));
    assert_eq!(d.exe, Some(PathBuf::from("Game.exe")));
}

#[test]
fn godot_with_an_embedded_pck_is_low_confidence() {
    let t = Tmp::new("godot-embedded");
    let mut exe = b"MZ program bytes".to_vec();
    exe.extend_from_slice(b"GDPC pack bytes");
    exe.extend_from_slice(&15u64.to_le_bytes());
    exe.extend_from_slice(b"GDPC");
    write(&t.join("Game.exe"), &exe);
    let d = detect(t.path()).unwrap();
    assert_eq!(
        (eng(&d), d.confidence, d.binary),
        (Engine::Godot, Confidence::Low, Binary::Windows)
    );
}

#[test]
fn something_else_is_unknown() {
    let t = Tmp::new("unknown");
    write(&t.join("hl2.exe"), b"MZ");
    write(&t.join("hl2/gameinfo.txt"), b"x");
    let d = detect(t.path()).unwrap();
    assert_eq!((eng(&d), d.confidence), (Engine::Unknown, Confidence::Low));
    assert_eq!(d.exe, Some(PathBuf::from("hl2.exe")));
}

#[test]
fn anti_cheat_markers_are_found() {
    let cases: &[(&str, bool, &str)] = &[
        ("EasyAntiCheat", true, "easy-anti-cheat"),
        ("EasyAntiCheat_EOS_Setup.exe", false, "easy-anti-cheat"),
        ("start_protected_game.exe", false, "easy-anti-cheat"),
        ("BattlEye", true, "battleye"),
        ("BEService_x64.exe", false, "battleye"),
        ("GameGuard", true, "gameguard"),
        ("XIGNCODE", true, "xigncode"),
        ("mhypbase.dll", false, "hoyo-protect"),
        ("HoYoKProtect.sys", false, "hoyo-protect"),
    ];
    for (name, is_dir, code) in cases {
        let t = Tmp::new("ac");
        unity_game(t.path(), "Game");
        if *is_dir {
            write(&t.join(&format!("{name}/readme.txt")), b"x");
        } else {
            write(&t.join(name), b"MZ");
        }
        let d = detect(t.path()).unwrap();
        assert_eq!(d.anti_cheat, vec![code.to_string()], "{name}");
    }
}

#[test]
fn the_walk_does_not_follow_links() {
    #[cfg(unix)]
    {
        let outside = Tmp::new("outside");
        write(&outside.join("EasyAntiCheat/x.txt"), b"x");
        let t = Tmp::new("links");
        unity_game(t.path(), "Game");
        std::os::unix::fs::symlink(outside.path(), t.join("linked")).unwrap();
        let d = detect(t.path()).unwrap();
        assert!(d.anti_cheat.is_empty(), "a link is never followed");
    }
}

/// MiSide's layout: an IL2CPP game at the root (`GameAssembly.dll` beside `UnityPlayer.dll`, no
/// `il2cpp_data`) and a Mono tool in a subfolder. The ROOT game is the one detected, as IL2CPP.
#[test]
fn a_root_game_wins_over_a_mono_tool_in_a_subfolder() {
    let t = Tmp::new("miside");
    write(&t.join("MiSideFull.exe"), b"MZ game");
    write(&t.join("UnityPlayer.dll"), b"MZ player");
    write(&t.join("GameAssembly.dll"), b"MZ ga");
    write(&t.join("MiSideFull_Data/globalgamemanagers"), b"x");
    unity_game(&t.join("Voice Editor"), "Miside Voice Editor");
    let d = detect(t.path()).unwrap();
    assert_eq!(eng(&d), Engine::UnityIl2cpp);
    assert_eq!(d.exe, Some(PathBuf::from("MiSideFull.exe")));
    assert_eq!(d.confidence, Confidence::High);
}

/// With nothing Unity at the root, a game one level down is still found.
#[test]
fn a_game_one_level_down_is_found_when_the_root_has_none() {
    let t = Tmp::new("nested");
    unity_game(&t.join("Game"), "Inner");
    let d = detect(t.path()).unwrap();
    assert_eq!(eng(&d), Engine::UnityMono);
    assert_eq!(d.exe, Some(PathBuf::from("Game/Inner.exe")));
}

// ---- The rules: a program is the game by what sits beside it. ----

fn p(s: &str) -> Option<PathBuf> {
    Some(PathBuf::from(s))
}

/// MiSide's real layout, in full: the IL2CPP game at the root (`GameAssembly.dll` beside
/// `UnityPlayer.dll`) and a Mono tool in `Voice Editor/` whose `_Data` is LARGER, so it is the
/// depth that decides and not the size. No rule here names MiSide.
#[test]
fn the_miside_layout_is_il2cpp_at_the_root_by_the_general_rule() {
    let t = Tmp::new("miside-full");
    write(&t.join("MiSideFull.exe"), b"MZ game");
    write(&t.join("UnityPlayer.dll"), b"MZ player");
    write(&t.join("GameAssembly.dll"), b"MZ ga");
    write(&t.join("baselib.dll"), b"MZ");
    write(&t.join("UnityCrashHandler64.exe"), b"MZ");
    write(&t.join("MiSideFull_Data/globalgamemanagers"), b"x");
    write(
        &t.join("MiSideFull_Data/il2cpp_data/Metadata/global-metadata.dat"),
        b"x",
    );
    write(&t.join("Data/Voices/readme.txt"), b"x");
    unity_game(&t.join("Voice Editor"), "Miside Voice Editor");
    write(
        &t.join("Voice Editor/Miside Voice Editor_Data/sharedassets0.assets"),
        &[0u8; 64 * 1024],
    );

    let d = detect(t.path()).unwrap();
    assert_eq!(
        (eng(&d), d.confidence, d.binary),
        (Engine::UnityIl2cpp, Confidence::High, Binary::Windows)
    );
    assert_eq!(d.exe, p("MiSideFull.exe"));
    assert_eq!(d.evidence, p("MiSideFull_Data"));
    assert!(!d.hint_used);

    // What Steam launches for MiSide: the same answer, and the hint is said to be used.
    let d = detect_with(t.path(), Some("MiSideFull.exe")).unwrap();
    assert_eq!(
        (eng(&d), d.exe, d.evidence, d.hint_used),
        (
            Engine::UnityIl2cpp,
            p("MiSideFull.exe"),
            p("MiSideFull_Data"),
            true
        )
    );
}

/// Two Unity programs at the root share one `UnityPlayer.dll`: the larger `_Data` wins, and it is
/// the size, not the name, that decides.
#[test]
fn of_two_root_unity_programs_the_larger_data_wins() {
    for (big, small) in [("B", "A"), ("A", "B")] {
        let t = Tmp::new("two-root");
        write(&t.join("UnityPlayer.dll"), b"MZ player");
        for name in [big, small] {
            write(&t.join(&format!("{name}.exe")), b"MZ");
            write(
                &t.join(&format!("{name}_Data/Managed/Assembly-CSharp.dll")),
                b"MZ",
            );
        }
        write(
            &t.join(&format!("{big}_Data/sharedassets0.assets")),
            &[0u8; 32 * 1024],
        );
        let d = detect(t.path()).unwrap();
        assert_eq!(d.exe, p(&format!("{big}.exe")), "{big} is larger");
        assert_eq!(d.evidence, p(&format!("{big}_Data")));
        assert_eq!(
            (eng(&d), d.confidence),
            (Engine::UnityMono, Confidence::High)
        );
    }
}

/// A hint that passes the rules wins outright: over a larger `_Data`, and over a shallower game.
#[test]
fn a_hint_that_passes_wins_outright() {
    let t = Tmp::new("hint-size");
    write(&t.join("UnityPlayer.dll"), b"MZ player");
    for name in ["A", "B"] {
        write(&t.join(&format!("{name}.exe")), b"MZ");
        write(
            &t.join(&format!("{name}_Data/Managed/Assembly-CSharp.dll")),
            b"MZ",
        );
    }
    write(&t.join("B_Data/sharedassets0.assets"), &[0u8; 32 * 1024]);
    assert_eq!(detect(t.path()).unwrap().exe, p("B.exe"));
    let d = detect_with(t.path(), Some("A.exe")).unwrap();
    assert_eq!((d.exe, d.hint_used), (p("A.exe"), true));

    let t = Tmp::new("hint-depth");
    unity_game(t.path(), "Root");
    unity_game(&t.join("Sub"), "Tool");
    assert_eq!(detect(t.path()).unwrap().exe, p("Root.exe"));
    let d = detect_with(t.path(), Some("Sub/Tool.exe")).unwrap();
    assert_eq!(
        (d.exe, d.evidence, d.hint_used),
        (p("Sub/Tool.exe"), p("Sub/Tool_Data"), true)
    );
    // As Steam may write it: Windows separators, a leading `./`, another case. The answer is
    // spelled as on disk — on Windows, whose disk finds a name in any case, as the hint spells it
    // (0.4.1's `child()` answers the exact spelling first, and NTFS has it).
    let d = detect_with(t.path(), Some(r".\SUB\tool.EXE")).unwrap();
    let spelled = if cfg!(windows) {
        "SUB/tool.EXE"
    } else {
        "Sub/Tool.exe"
    };
    assert_eq!((d.exe, d.hint_used), (p(spelled), true));
}

/// A hint that is not a game by the rules, or not inside the folder, is ignored: the folder is
/// detected as if there were none, and `hint_used` says so.
#[test]
fn a_hint_that_does_not_pass_is_ignored() {
    let outside = Tmp::new("hint-outside");
    unity_game(outside.path(), "Elsewhere");
    let t = Tmp::new("hint-bad");
    unity_game(t.path(), "Game");
    write(&t.join("Launcher.exe"), b"MZ launcher");
    let outside_name = outside.path().file_name().unwrap().to_str().unwrap();
    let escape = format!("../{outside_name}/Elsewhere.exe");
    let absolute = outside.join("Elsewhere.exe").display().to_string();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(t.join("Game.exe"), t.join("Linked.exe")).unwrap();
        std::os::unix::fs::symlink(outside.path(), t.join("LinkedDir")).unwrap();
    }
    let bad = [
        "Launcher.exe",            // exists, but nothing beside it makes it a game
        "Missing.exe",             // not there
        "Game_Data",               // a folder
        "",                        // nothing
        &escape,                   // outside the folder, by `..`
        &absolute,                 // outside the folder, absolute
        "Sub/../Game.exe",         // `..` even when it would land inside
        "Linked.exe",              // a link to the game: never followed
        "LinkedDir/Elsewhere.exe", // a real game, through a linked folder: never followed
    ];
    for hint in bad {
        let d = detect_with(t.path(), Some(hint)).unwrap();
        assert_eq!(d.exe, p("Game.exe"), "{hint:?}");
        assert_eq!(d.evidence, p("Game_Data"), "{hint:?}");
        assert!(!d.hint_used, "{hint:?} is ignored");
    }
}

/// Unreal: the shipping program and `Content/Paks` in ONE project folder. The bootstrap at the
/// top (what Steam launches) does not pass and is ignored; a project without paks loses.
#[test]
fn unreal_pairs_binaries_with_content_paks_in_one_project() {
    let t = Tmp::new("unreal-pair");
    write(&t.join("Game.exe"), b"MZ bootstrap");
    write(
        &t.join("Engine/Binaries/Win64/CrashReportClient.exe"),
        b"MZ",
    );
    write(
        &t.join("Game/Binaries/Win64/Game-Win64-Shipping.exe"),
        b"MZ",
    );
    write(&t.join("Game/Content/Paks/Game-Windows.pak"), b"pak");
    write(
        &t.join("Editor/Binaries/Win64/Editor-Win64-Shipping.exe"),
        b"MZ",
    );
    let shipping = p("Game/Binaries/Win64/Game-Win64-Shipping.exe");

    let d = detect(t.path()).unwrap();
    assert_eq!(
        (eng(&d), d.confidence, d.binary),
        (Engine::Unreal, Confidence::High, Binary::Windows)
    );
    assert_eq!((d.exe.clone(), d.evidence), (shipping.clone(), p("Game")));

    let d = detect_with(t.path(), Some("Game.exe")).unwrap();
    assert_eq!((d.exe.clone(), d.hint_used), (shipping.clone(), false));

    let d = detect_with(
        t.path(),
        Some(r"Game\Binaries\Win64\Game-Win64-Shipping.exe"),
    )
    .unwrap();
    assert_eq!((d.exe, d.hint_used), (shipping, true));
}

/// The pairing is the folder, not the name: Palworld ships
/// `Pal/Binaries/Win64/Palworld-Win64-Shipping.exe` beside `Pal/Content/Paks`.
#[test]
fn an_unreal_project_folder_need_not_repeat_the_program_name() {
    let t = Tmp::new("unreal-pal");
    write(
        &t.join("Pal/Binaries/Win64/Palworld-Win64-Shipping.exe"),
        b"MZ",
    );
    write(&t.join("Pal/Content/Paks/Pal-Windows.pak"), b"pak");
    let d = detect(t.path()).unwrap();
    assert_eq!((eng(&d), d.confidence), (Engine::Unreal, Confidence::High));
    assert_eq!(d.evidence, p("Pal"));
}

/// Half a pairing is still Unreal, at Low confidence.
#[test]
fn unreal_without_content_paks_is_low() {
    let t = Tmp::new("unreal-half");
    write(
        &t.join("Game/Binaries/Win64/Game-Win64-Shipping.exe"),
        b"MZ",
    );
    let d = detect(t.path()).unwrap();
    assert_eq!((eng(&d), d.confidence), (Engine::Unreal, Confidence::Low));
    assert_eq!(d.exe, p("Game/Binaries/Win64/Game-Win64-Shipping.exe"));
    assert_eq!(d.evidence, p("Game"));
    // And it does not pass rule 5, so as a hint it is ignored.
    let d = detect_with(
        t.path(),
        Some("Game/Binaries/Win64/Game-Win64-Shipping.exe"),
    )
    .unwrap();
    assert!(!d.hint_used);
}

/// GTA III – The Definitive Edition's real shape (Unreal 4, "Gameface"): no `-Win64-Shipping.exe`;
/// the game is `Gameface/Binaries/Win64/LibertyCity.exe` beside `Gameface/Content/Paks/`. Steam
/// launches `PlayGTA3.exe`, a bootstrapper at the top that starts the Rockstar Games Launcher,
/// and `Redistributables/` holds installers. Both are made LARGER than the game here, so it is
/// the folder that decides and not the size.
fn gta3_definitive(t: &Tmp) {
    write(&t.join("PlayGTA3.exe"), &[b'M'; 48 * 1024]);
    write(&t.join("title.rgl"), b"rgl");
    write(&t.join("installscript.vdf"), b"vdf");
    write(
        &t.join("Redistributables/vc_redist.x64.exe"),
        &[b'M'; 64 * 1024],
    );
    write(
        &t.join("Redistributables/Rockstar-Games-Launcher.exe"),
        &[b'M'; 64 * 1024],
    );
    write(
        &t.join("Gameface/Binaries/Win64/LibertyCity.exe"),
        &[b'M'; 16 * 1024],
    );
    write(&t.join("Gameface/Binaries/Win64/MTLX.dll"), b"MZ");
    write(&t.join("Gameface/Binaries/Win64/steam_api64.dll"), b"MZ");
    write(
        &t.join("Gameface/Content/Paks/pakchunk0-WindowsNoEditor.pak"),
        b"pak",
    );
    write(
        &t.join("Engine/Binaries/ThirdParty/DbgHelp/dbghelp.dll"),
        b"MZ",
    );
}

#[test]
fn an_unreal_project_without_a_shipping_program_is_its_binaries_win64_program() {
    let t = Tmp::new("gta3");
    gta3_definitive(&t);
    let game = p("Gameface/Binaries/Win64/LibertyCity.exe");

    let d = detect(t.path()).unwrap();
    assert_eq!(
        (eng(&d), d.confidence, d.binary),
        (Engine::Unreal, Confidence::High, Binary::Windows)
    );
    assert_eq!(
        (d.exe.clone(), d.evidence.clone(), d.exe_pick, d.hint_used),
        (game.clone(), p("Gameface"), Some(ExePick::Only), false)
    );

    // What Steam launches is the bootstrapper: ignored, the game is the same.
    for bad in ["PlayGTA3.exe", "Redistributables/vc_redist.x64.exe"] {
        let d = detect_with(t.path(), Some(bad)).unwrap();
        assert_eq!((d.exe.clone(), d.hint_used), (game.clone(), false), "{bad}");
    }
    // Steam naming the game itself is used, and said so.
    let d = detect_with(t.path(), Some(r"Gameface\Binaries\Win64\LibertyCity.exe")).unwrap();
    assert_eq!(
        (d.exe, d.hint_used, d.exe_pick),
        (game, true, Some(ExePick::LaunchConfig))
    );
}

/// Poppy Playtime's real shape: an Unreal project one package folder deeper than the flat layout
/// (`WindowsNoEditor/Poppy_Playtime/Binaries/Win64/…`), with a chapter launcher beside it that is
/// itself a full Unreal pairing (`PlaytimeLauncher/PlaytimeLauncher/…`) and made the LARGER of the
/// two here, so only its name — never its size — keeps it out. A prerequisite installer sits
/// seven folders deep, far past anything either rule ever looks at.
fn poppy_playtime(t: &Tmp) {
    write(
        &t.join("WindowsNoEditor/Poppy_Playtime.exe"),
        b"MZ bootstrap",
    );
    write(
        &t.join("WindowsNoEditor/Poppy_Playtime/Binaries/Win64/Poppy_Playtime-Win64-Shipping.exe"),
        &[b'M'; 4096],
    );
    write(
        &t.join("WindowsNoEditor/Poppy_Playtime/Content/Paks/pakchunk0-WindowsNoEditor.pak"),
        &[0u8; 4096],
    );
    write(
        &t.join("WindowsNoEditor/Poppy_Playtime/Engine/Extras/Redist/en-us/UE4PrereqSetup_x64.exe"),
        &[b'M'; 8192],
    );
    write(
        &t.join(
            "PlaytimeLauncher/PlaytimeLauncher/Binaries/Win64/PlaytimeLauncher-Win64-Shipping.exe",
        ),
        &[b'M'; 1024],
    );
    write(
        &t.join("PlaytimeLauncher/PlaytimeLauncher/Content/Paks/pakchunk0-WindowsNoEditor.pak"),
        // Bigger than the whole of Poppy_Playtime's own evidence (exe + pak + the prereq the walk
        // never even reaches): proves the exclusion is the launcher's NAME, never its size.
        &[0u8; 64 * 1024],
    );
}

#[test]
fn poppy_playtimes_nested_package_finds_the_game_never_the_chapter_launcher() {
    let t = Tmp::new("poppy");
    poppy_playtime(&t);
    let game = p("WindowsNoEditor/Poppy_Playtime/Binaries/Win64/Poppy_Playtime-Win64-Shipping.exe");

    let d = detect(t.path()).unwrap();
    assert_eq!(
        (eng(&d), d.confidence, d.binary),
        (Engine::Unreal, Confidence::High, Binary::Windows)
    );
    assert_eq!(
        (d.exe.clone(), d.evidence.clone(), d.hint_used),
        (game.clone(), p("WindowsNoEditor/Poppy_Playtime"), false)
    );

    // Steam's own hint is the bootstrapper, which carries no evidence of its own and so cannot
    // pass rule 1 directly — but its stem still favours the project it names.
    let d = detect_with(t.path(), Some("WindowsNoEditor/Poppy_Playtime.exe")).unwrap();
    assert_eq!((d.exe, d.hint_used), (game, false));
}

/// Only the chapter-launcher shape exists, nowhere else to fall back to: never the launcher, so
/// `Engine::Unknown` rather than naming it anyway.
#[test]
fn a_package_holding_only_a_launcher_is_unknown() {
    let t = Tmp::new("launcher-only");
    write(
        &t.join(
            "PlaytimeLauncher/PlaytimeLauncher/Binaries/Win64/PlaytimeLauncher-Win64-Shipping.exe",
        ),
        b"MZ",
    );
    write(
        &t.join("PlaytimeLauncher/PlaytimeLauncher/Content/Paks/pakchunk0-WindowsNoEditor.pak"),
        b"pak",
    );
    let d = detect(t.path()).unwrap();
    assert_eq!((eng(&d), d.exe, d.evidence), (Engine::Unknown, None, None));
}

/// A launcher may ALSO have its own matching bootstrapper beside it (so `bootstrap_matched` ties
/// with the real game's instead of telling them apart) and still never win: the name exclusion is
/// independent of, and ranked ahead of, every other tie-break.
#[test]
fn a_launcher_is_excluded_even_when_its_own_bootstrapper_also_matches() {
    let t = Tmp::new("launcher-bootstrap-tie");
    write(&t.join("PackA/RealGame.exe"), b"MZ bootstrap");
    write(
        &t.join("PackA/RealGame/Binaries/Win64/RealGame-Win64-Shipping.exe"),
        b"MZ",
    );
    write(
        &t.join("PackA/RealGame/Content/Paks/x-Windows.pak"),
        &[0u8; 1024],
    );
    write(&t.join("PackB/SomeLauncher.exe"), b"MZ bootstrap");
    write(
        &t.join("PackB/SomeLauncher/Binaries/Win64/SomeLauncher-Win64-Shipping.exe"),
        b"MZ",
    );
    write(
        &t.join("PackB/SomeLauncher/Content/Paks/x-Windows.pak"),
        // Larger than RealGame's own evidence, and its own bootstrapper ALSO matches: only the
        // name keeps it from winning.
        &[0u8; 64 * 1024],
    );
    let game = p("PackA/RealGame/Binaries/Win64/RealGame-Win64-Shipping.exe");
    assert_eq!(detect(t.path()).unwrap().exe, game);
}

/// Neither nested project has a bootstrapper sitting beside it on disk, so size alone would
/// decide — until Steam's own hint names one by its stem, which outranks size even though the
/// named bootstrapper itself does not exist to pass rule 1 directly.
#[test]
fn a_steam_hints_stem_outranks_a_larger_unrelated_project() {
    let t = Tmp::new("stem-disambiguate");
    write(
        &t.join("PackA/GameOne/Binaries/Win64/GameOne-Win64-Shipping.exe"),
        b"MZ",
    );
    write(
        &t.join("PackA/GameOne/Content/Paks/x-Windows.pak"),
        &[0u8; 1024],
    );
    write(
        &t.join("PackB/GameTwo/Binaries/Win64/GameTwo-Win64-Shipping.exe"),
        b"MZ",
    );
    write(
        &t.join("PackB/GameTwo/Content/Paks/x-Windows.pak"),
        &[0u8; 64 * 1024],
    );
    let one = p("PackA/GameOne/Binaries/Win64/GameOne-Win64-Shipping.exe");
    let two = p("PackB/GameTwo/Binaries/Win64/GameTwo-Win64-Shipping.exe");

    // Blind: the larger project wins, there being nothing else to go by.
    assert_eq!(detect(t.path()).unwrap().exe, two);

    // `PackA/GameOne.exe` does not exist (so it cannot pass rule 1 itself), but its stem repeats
    // GameOne's own folder.
    let d = detect_with(t.path(), Some("PackA/GameOne.exe")).unwrap();
    assert_eq!((d.exe, d.hint_used), (one, false));
}

/// Steam's launch entry sometimes names an installer or an anti-cheat bootstrapper rather than
/// the game. Even one built here to carry evidence that would otherwise pass rule 2 outright
/// (real installers do not ship a `UnityPlayer.dll`, but the guard must not depend on that) is
/// never trusted by its name — and the real game, found by the ordinary folder search, answers
/// instead.
#[test]
fn a_steam_hint_naming_an_installer_or_anti_cheat_bootstrapper_is_never_chosen() {
    let t = Tmp::new("hint-wrapper");
    write(&t.join("EasyAntiCheat_Setup.exe"), b"MZ");
    write(&t.join("UnityPlayer.dll"), b"MZ");
    write(
        &t.join("EasyAntiCheat_Setup_Data/Managed/Assembly-CSharp.dll"),
        &[0u8; 64 * 1024],
    );
    write(
        &t.join("Game/Binaries/Win64/Game-Win64-Shipping.exe"),
        b"MZ",
    );
    write(&t.join("Game/Content/Paks/Game-Windows.pak"), b"pak");
    let game = p("Game/Binaries/Win64/Game-Win64-Shipping.exe");

    let d = detect_with(t.path(), Some("EasyAntiCheat_Setup.exe")).unwrap();
    assert_eq!((d.exe, d.hint_used), (game, false));
}

/// Several programs in one unshipped project's `Binaries/Win64/`: the largest, whichever its
/// name; of equal sizes the first by name; and Steam's pick over the size when it names one.
#[test]
fn of_several_unshipped_programs_the_largest_wins_and_the_hint_over_it() {
    for (big, small) in [("Zeta", "Alpha"), ("Alpha", "Zeta")] {
        let t = Tmp::new("unshipped-two");
        write(
            &t.join(&format!("Game/Binaries/Win64/{big}.exe")),
            &[b'M'; 32 * 1024],
        );
        write(
            &t.join(&format!("Game/Binaries/Win64/{small}.exe")),
            &[b'M'; 1024],
        );
        write(&t.join("Game/Content/Paks/Game-Windows.pak"), b"pak");
        let d = detect(t.path()).unwrap();
        assert_eq!(
            (d.exe, d.exe_pick, d.confidence),
            (
                p(&format!("Game/Binaries/Win64/{big}.exe")),
                Some(ExePick::Largest),
                Confidence::High
            ),
            "{big} is larger"
        );
        let hint = format!("Game/Binaries/Win64/{small}.exe");
        let d = detect_with(t.path(), Some(&hint)).unwrap();
        assert_eq!(
            (d.exe, d.hint_used, d.exe_pick),
            (p(&hint), true, Some(ExePick::LaunchConfig))
        );
    }
    let t = Tmp::new("unshipped-tie");
    for name in ["Beta", "Alpha"] {
        write(
            &t.join(&format!("Game/Binaries/Win64/{name}.exe")),
            &[b'M'; 1024],
        );
    }
    write(&t.join("Game/Content/Paks/Game-Windows.pak"), b"pak");
    for _ in 0..3 {
        assert_eq!(
            detect(t.path()).unwrap().exe,
            p("Game/Binaries/Win64/Alpha.exe")
        );
    }
}

/// A shipping program is the game whenever there is one: a larger program beside it is not, not
/// even when Steam names it.
#[test]
fn a_shipping_program_still_wins_over_a_larger_neighbour() {
    let t = Tmp::new("shipping-and-big");
    write(
        &t.join("Game/Binaries/Win64/Game-Win64-Shipping.exe"),
        b"MZ",
    );
    write(&t.join("Game/Binaries/Win64/Big.exe"), &[b'M'; 32 * 1024]);
    write(&t.join("Game/Content/Paks/Game-Windows.pak"), b"pak");
    let shipping = p("Game/Binaries/Win64/Game-Win64-Shipping.exe");
    let d = detect(t.path()).unwrap();
    assert_eq!((d.exe, d.exe_pick), (shipping.clone(), None));
    let d = detect_with(t.path(), Some("Game/Binaries/Win64/Big.exe")).unwrap();
    assert_eq!((d.exe, d.hint_used), (shipping, false));
}

/// The unshipped rule needs the whole pairing, and never takes the engine's own tools: a bare
/// `Binaries/Win64/` names nothing, and `Engine/Binaries/Win64/` is not a project even with paks.
#[test]
fn an_unshipped_program_needs_content_paks_and_is_never_the_engines() {
    let t = Tmp::new("unshipped-no-paks");
    write(&t.join("Game/Binaries/Win64/Game.exe"), b"MZ");
    let d = detect(t.path()).unwrap();
    assert_eq!((eng(&d), d.exe), (Engine::Unknown, None));
    let d = detect_with(t.path(), Some("Game/Binaries/Win64/Game.exe")).unwrap();
    assert!(!d.hint_used);

    let t = Tmp::new("unshipped-engine");
    write(
        &t.join("Engine/Binaries/Win64/CrashReportClient.exe"),
        &[b'M'; 32 * 1024],
    );
    write(&t.join("Engine/Content/Paks/Engine.pak"), &[0u8; 32 * 1024]);
    write(&t.join("Game/Binaries/Win64/Game.exe"), b"MZ");
    write(&t.join("Game/Content/Paks/Game-Windows.pak"), b"pak");
    let d = detect(t.path()).unwrap();
    assert_eq!(
        (d.exe, d.evidence),
        (p("Game/Binaries/Win64/Game.exe"), p("Game"))
    );
}

/// Paks and no program at all: still Unreal at Low, and the paks' names say which build it is,
/// so a Windows build run under Proton is never taken for a Linux one.
#[test]
fn unreal_paks_without_a_program_name_their_platform() {
    for (pak, binary) in [
        ("pakchunk0-WindowsNoEditor.pak", Binary::Windows),
        ("pakchunk0-Windows.pak", Binary::Windows),
        ("pakchunk0-WindowsNoEditor_0_P.pak", Binary::Windows),
        ("pakchunk0-LinuxNoEditor.pak", Binary::Linux),
        ("Game.pak", Binary::Unknown),
    ] {
        let t = Tmp::new("paks-only");
        write(&t.join(&format!("Gameface/Content/Paks/{pak}")), b"pak");
        let d = detect(t.path()).unwrap();
        assert_eq!(
            (eng(&d), d.confidence, d.exe, d.evidence, d.binary),
            (Engine::Unreal, Confidence::Low, None, p("Gameface"), binary),
            "{pak}"
        );
    }
}

/// Godot: the program with `<stem>.pck` beside it, Windows or Linux.
#[test]
fn godot_pairs_a_program_with_its_pck() {
    let t = Tmp::new("godot-pair");
    write(&t.join("Game.exe"), b"MZ");
    write(&t.join("Game.pck"), b"GDPC");
    write(&t.join("crash_handler.exe"), b"MZ");
    let d = detect(t.path()).unwrap();
    assert_eq!(
        (eng(&d), d.confidence, d.binary),
        (Engine::Godot, Confidence::High, Binary::Windows)
    );
    assert_eq!((d.exe, d.evidence), (p("Game.exe"), p("Game.pck")));
    assert!(detect_with(t.path(), Some("Game.exe")).unwrap().hint_used);
    assert!(
        !detect_with(t.path(), Some("crash_handler.exe"))
            .unwrap()
            .hint_used
    );

    let t = Tmp::new("godot-linux");
    write(&t.join("Game.x86_64"), b"\x7fELF");
    write(&t.join("Game.pck"), b"GDPC");
    let d = detect(t.path()).unwrap();
    assert_eq!((eng(&d), d.binary), (Engine::Godot, Binary::Linux));
    assert_eq!((d.exe, d.evidence), (p("Game.x86_64"), p("Game.pck")));
}

/// A `.pck` that repeats no program's name is not the pairing: Wwise sound banks are `.pck` too.
#[test]
fn a_pck_named_after_no_program_is_not_godot() {
    let t = Tmp::new("pck-other");
    write(&t.join("Game.exe"), b"MZ");
    write(&t.join("Audio.pck"), b"AKPK");
    let d = detect(t.path()).unwrap();
    assert_eq!(eng(&d), Engine::Unknown);
    assert_eq!(d.exe, p("Game.exe"));
    assert_eq!(d.evidence, None);
}

/// Before Unity 2017.2 the player was linked into the program: no `UnityPlayer`, but
/// `<stem>_Data/Managed/Assembly-CSharp.dll`. Mono at Low, and still the game over a newer Unity
/// tool in a subfolder.
#[test]
fn a_unity_game_from_before_2017_is_mono_at_low_confidence() {
    let t = Tmp::new("legacy");
    write(&t.join("Game.exe"), b"MZ game and player");
    write(&t.join("Game_Data/Managed/Assembly-CSharp.dll"), b"MZ");
    unity_game(&t.join("Tools"), "Tool");
    let d = detect(t.path()).unwrap();
    assert_eq!(
        (eng(&d), d.confidence),
        (Engine::UnityMono, Confidence::Low)
    );
    assert_eq!((d.exe, d.evidence), (p("Game.exe"), p("Game_Data")));
    // Not rule 2, so as a hint it is not "used".
    assert!(!detect_with(t.path(), Some("Game.exe")).unwrap().hint_used);
}

/// A Unity player and its `_Data` with neither flavour's proof: still THE program, flavour
/// unknown, so nothing engine-specific is installed into it.
#[test]
fn a_unity_game_without_a_flavour_is_named_but_unknown() {
    let t = Tmp::new("no-flavour");
    write(&t.join("Game.exe"), b"MZ");
    write(&t.join("UnityPlayer.dll"), b"MZ");
    write(&t.join("Game_Data/globalgamemanagers"), b"x");
    unity_game(&t.join("Tools"), "Tool");
    let d = detect(t.path()).unwrap();
    assert_eq!((eng(&d), d.confidence), (Engine::Unknown, Confidence::Low));
    assert_eq!((d.exe, d.evidence), (p("Game.exe"), p("Game_Data")));
}

/// A detection saved before `evidence` and `hint_used` existed still reads.
#[test]
fn an_older_detection_still_deserialises() {
    let old = r#"{"engine":"unity-mono","confidence":"high","exe":"Game.exe","binary":"windows","anti_cheat":[]}"#;
    let d: astra_game_launcher::Detection = serde_json::from_str(old).unwrap();
    assert_eq!((d.evidence, d.hint_used, d.exe_pick), (None, false, None));
}

/// At the same depth, a program that passes beats a pre-2017.2 Unity game, even a larger one.
#[test]
fn at_one_depth_a_program_that_passes_beats_a_legacy_one() {
    let t = Tmp::new("pass-vs-legacy");
    write(&t.join("A/Old.exe"), b"MZ");
    write(&t.join("A/Old_Data/Managed/Assembly-CSharp.dll"), b"MZ");
    write(
        &t.join("A/Old_Data/sharedassets0.assets"),
        &[0u8; 32 * 1024],
    );
    unity_game(&t.join("B"), "New");
    let d = detect(t.path()).unwrap();
    assert_eq!((d.exe, d.confidence), (p("B/New.exe"), Confidence::High));
}

// ---- L2: edges the built-in descriptors read exactly as 0.4.1's code did (each also C1) ----

/// A program with nothing before its extension has no stem to pair with: never Unity, whatever
/// `_Data/` and player sit beside it.
#[test]
fn a_program_with_no_stem_is_never_unity() {
    let t = Tmp::new("no-stem");
    write(&t.join(".exe"), b"MZ");
    write(&t.join("UnityPlayer.dll"), b"MZ");
    write(&t.join("_Data/Managed/Assembly-CSharp.dll"), b"MZ");
    let d = detect(t.path()).unwrap();
    assert_eq!((eng(&d), d.evidence), (Engine::Unknown, None));
}

/// `Content` spelled two ways, neither exactly: the least spelling is the one looked in, as
/// 0.4.1's `child()` did — here the one with no `Paks/`, so the pairing is half.
#[cfg(target_os = "linux")]
#[test]
fn of_two_spellings_of_a_folder_the_least_is_looked_in() {
    let t = Tmp::new("content-spellings");
    write(
        &t.join("Proj/Binaries/Win64/Proj-Win64-Shipping.exe"),
        b"MZ",
    );
    std::fs::create_dir_all(t.join("Proj/CONTENT")).unwrap();
    write(&t.join("Proj/content/Paks/pakchunk0-Windows.pak"), b"pak");
    let d = detect(t.path()).unwrap();
    assert_eq!(
        (eng(&d), d.confidence, d.evidence),
        (Engine::Unreal, Confidence::Low, p("Proj"))
    );
}

/// Paks with no program name their build's platform by the first of the project's paks that
/// carries one, in walk order — not merely the first pak.
#[test]
fn paks_name_their_platform_by_the_first_that_carries_one() {
    let t = Tmp::new("paks-first-that-says");
    write(&t.join("Gameface/Content/Paks/Game.pak"), b"pak");
    write(
        &t.join("Gameface/Content/Paks/pakchunk0-LinuxNoEditor.pak"),
        b"pak",
    );
    write(
        &t.join("Gameface/Content/Paks/pakchunk1-WindowsNoEditor.pak"),
        b"pak",
    );
    let d = detect(t.path()).unwrap();
    assert_eq!(
        (eng(&d), d.exe, d.evidence, d.binary),
        (Engine::Unreal, None, p("Gameface"), Binary::Linux)
    );
}

/// Names a Linux disk holds and a Windows one never does — `: ? " * | < > \`, a Windows device
/// name's first segment (`con.v1`), a trailing dot — are compared with a listing exactly as 0.4.1
/// compared them: a game whose program carries one is still the game, and a bootstrapper named
/// after such a project still ranks it. Nothing is opened by such a name (a stat or a read of a
/// composed name still needs one the launcher accepts everywhere). Each also C1.
#[cfg(unix)]
#[test]
fn a_name_only_compared_with_a_listing_is_compared_as_0_4_1_did() {
    let unity = |stem: &str, ext: &str, player: &str| {
        let t = Tmp::new("odd-name-unity");
        let program = if ext.is_empty() {
            stem.to_owned()
        } else {
            format!("{stem}.{ext}")
        };
        write(&t.join(&program), b"MZ game");
        write(&t.join(player), b"MZ player");
        write(
            &t.join(&format!("{stem}_Data/Managed/Assembly-CSharp.dll")),
            b"MZ cs",
        );
        let d = detect(t.path()).unwrap();
        assert_eq!(
            (eng(&d), d.confidence, d.exe, d.evidence),
            (
                Engine::UnityMono,
                Confidence::High,
                Some(PathBuf::from(&program)),
                Some(PathBuf::from(format!("{stem}_Data")))
            ),
            "{program:?}"
        );
    };
    unity("Game: X", "x86_64", "UnityPlayer.so");
    unity("Say \"Hi\"", "", "UnityPlayer.so");
    unity("con.v1", "exe", "UnityPlayer.dll");
    unity("a|b<c>*", "exe", "UnityPlayer.dll");
    unity("back\\slash", "x86_64", "UnityPlayer.so");
    unity("aux.x", "exe", "UnityPlayer.dll");

    for stem in ["Why?", "nul", "a:b", "tab\tname"] {
        let t = Tmp::new("odd-name-godot");
        write(&t.join(&format!("{stem}.x86_64")), b"\x7fELF game");
        write(&t.join(&format!("{stem}.pck")), b"GDPC");
        let d = detect(t.path()).unwrap();
        assert_eq!(
            (eng(&d), d.confidence, d.evidence),
            (
                Engine::Godot,
                Confidence::High,
                Some(PathBuf::from(format!("{stem}.pck")))
            ),
            "{stem:?}"
        );
    }

    // Two paired projects at one depth: the one a bootstrapper beside it names (`Aux.exe`,
    // `A:B.exe`) outranks a larger one, and a project leaf ending in a dot still names its
    // shipping program alike.
    for leaf in ["Aux", "A:B", "Proj."] {
        let t = Tmp::new("odd-name-unreal");
        for (project, size) in [(leaf, 8), ("Zed", 64 * 1024)] {
            write(
                &t.join(&format!(
                    "{project}/Binaries/Win64/{project}-Win64-Shipping.exe"
                )),
                b"MZ",
            );
            write(
                &t.join(&format!("{project}/Content/Paks/pakchunk0-Windows.pak")),
                &vec![0u8; size],
            );
        }
        write(&t.join(&format!("{leaf}.exe")), b"MZ bootstrapper");
        let d = detect(t.path()).unwrap();
        assert_eq!(
            (eng(&d), d.evidence),
            (Engine::Unreal, Some(PathBuf::from(leaf))),
            "{leaf:?}"
        );
    }
}

/// The embedded pck is looked for in the first eight top-level programs only, in walk order and
/// wrappers counted — 0.4.1's `take(8)`, the weak Godot rule's `first = 8, skip_wrappers =
/// false`: a pck closing the ninth program is not seen; closing the eighth, it is.
#[test]
fn only_the_first_eight_top_level_programs_are_asked_for_an_embedded_pck() {
    let mut packed = b"MZ program bytes".to_vec();
    packed.extend_from_slice(b"GDPC");
    for (plain, want) in [(7, Engine::Unknown), (6, Engine::Godot)] {
        let t = Tmp::new("eight-programs");
        for i in 0..plain {
            write(&t.join(&format!("A{i}.exe")), b"MZ plain");
        }
        // A wrapper counts: 0.4.1 took the first eight programs of any name.
        write(&t.join("Launcher.exe"), b"MZ launcher");
        write(&t.join("Z.exe"), &packed);
        let d = detect(t.path()).unwrap();
        assert_eq!(eng(&d), want, "{} programs before Z.exe", plain + 1);
        if want == Engine::Godot {
            assert_eq!(
                (d.confidence, d.exe),
                (Confidence::Low, Some(PathBuf::from("Z.exe")))
            );
        } else {
            assert_eq!((d.exe, d.evidence), (None, None));
        }
    }
}

/// A Unity game's name always repeats its evidence's (`<stem>_Data`): of a Unity game and an
/// Unreal project that ship their program under another name (`Pal/…/Palworld-Win64-Shipping.exe`)
/// at one depth, both passing, of equal size and with no bootstrapper, the Unity game wins —
/// though the project sorts first by path.
#[test]
fn of_equal_games_the_one_whose_name_repeats_its_evidence_wins() {
    let t = Tmp::new("named-alike-unity");
    write(&t.join("Zed.exe"), b"MZ zed");
    write(&t.join("UnityPlayer.dll"), b"MZ player");
    write(
        &t.join("Zed_Data/Managed/Assembly-CSharp.dll"),
        &[b'c'; 100],
    );
    write(
        &t.join("Pal/Binaries/Win64/Palworld-Win64-Shipping.exe"),
        b"MZ",
    );
    write(
        &t.join("Pal/Content/Paks/pakchunk0-Windows.pak"),
        &[0u8; 98],
    );
    let d = detect(t.path()).unwrap();
    assert_eq!(
        (eng(&d), d.exe, d.evidence),
        (Engine::UnityMono, p("Zed.exe"), p("Zed_Data"))
    );
}
