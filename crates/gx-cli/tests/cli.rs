use std::path::PathBuf;
use std::process::Command;

use gx_formats::coli::HEADER_SIZE;
use gx_project::ProjectFolder;
use gx_track::{CourseSlot, OpaqueAsset};

fn gx(args: &[&std::ffi::OsStr]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_gx"))
        .args(args)
        .output()
        .unwrap()
}

fn env_path(var: &str) -> Option<PathBuf> {
    match std::env::var_os(var) {
        Some(p) => Some(PathBuf::from(p)),
        None if std::env::var_os("GX_REQUIRE_RETAIL").is_some() => {
            panic!("{var} must be set when GX_REQUIRE_RETAIL is set")
        }
        None => {
            eprintln!("{var} not set; skipping retail test");
            None
        }
    }
}

#[test]
fn lz_compress_then_decompress_restores_input() {
    let dir = tempfile::tempdir().unwrap();
    let (raw, lz, back) = (
        dir.path().join("raw"),
        dir.path().join("raw.lz"),
        dir.path().join("back"),
    );
    std::fs::write(&raw, b"F-ZERO GX ".repeat(300)).unwrap();
    let ok = gx(&[
        "lz".as_ref(),
        "compress".as_ref(),
        raw.as_os_str(),
        lz.as_os_str(),
    ]);
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let ok = gx(&[
        "lz".as_ref(),
        "decompress".as_ref(),
        lz.as_os_str(),
        back.as_os_str(),
    ]);
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(std::fs::read(&raw).unwrap(), std::fs::read(&back).unwrap());
}

#[test]
fn decompressing_garbage_fails_with_a_message() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.lz");
    std::fs::write(&bad, [1, 2, 3]).unwrap();
    let out = gx(&[
        "lz".as_ref(),
        "decompress".as_ref(),
        bad.as_os_str(),
        dir.path().join("o").as_os_str(),
    ]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("lz:"));
}

#[test]
fn coli_info_lists_retail_sections() {
    let Some(files) = env_path("GX_RETAIL_FILES") else {
        return;
    };
    let path = files.join("stage/COLI_COURSE01.lz");
    let out = gx(&["coli".as_ref(), "info".as_ref(), path.as_os_str()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("size 0x2928e"), "{text}");
    assert!(text.contains("track_nodes"), "{text}");
    assert!(text.contains("checkpoint_grid"), "{text}");
}

fn synthetic_coli() -> gx_formats::coli::ColiFile {
    let mut bytes = vec![0; HEADER_SIZE];
    bytes[0x08..0x0c].copy_from_slice(&1u32.to_be_bytes());
    bytes[0x0c..0x10].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
    bytes[0x20..0x24].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
    bytes[0x24..0x28].copy_from_slice(&0xFCu32.to_be_bytes());
    bytes[0x58..0x5c].copy_from_slice(&1u32.to_be_bytes());
    bytes[0x90..0x94].copy_from_slice(&((HEADER_SIZE + 12) as u32).to_be_bytes());
    bytes.extend_from_slice(&[0; 12]);
    gx_formats::coli::ColiFile::from_bytes(&bytes).unwrap()
}

fn synthetic_surface_coli() -> gx_formats::coli::ColiFile {
    let mut bytes = synthetic_coli().bytes().to_vec();
    bytes[0x10..0x14].copy_from_slice(&1u32.to_be_bytes());
    bytes[0x14..0x18].copy_from_slice(&((HEADER_SIZE + 12) as u32).to_be_bytes());
    bytes.extend_from_slice(&10.0f32.to_be_bytes());
    bytes.extend_from_slice(&20.0f32.to_be_bytes());
    bytes.extend_from_slice(&(-2.0f32).to_be_bytes());
    bytes.extend_from_slice(&2.0f32.to_be_bytes());
    bytes.extend_from_slice(&[3, 4, 0, 0, 0, 0]);
    gx_formats::coli::ColiFile::from_bytes(&bytes).unwrap()
}

fn fixture_project(path: &std::path::Path) {
    let mut project = ProjectFolder::new(CourseSlot::new(1).unwrap(), synthetic_coli());
    project.assets = vec![
        OpaqueAsset {
            name: "z.gma".into(),
            bytes: vec![3, 2, 1],
        },
        OpaqueAsset {
            name: "a.tpl".into(),
            bytes: vec![9, 8],
        },
    ];
    project.save(path).unwrap();
}

#[test]
fn project_verify_checks_digests_and_provenance() {
    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("project");
    let mut project = ProjectFolder::new(CourseSlot::new(1).unwrap(), synthetic_coli());
    project.assets = vec![
        OpaqueAsset {
            name: "stage/COLI_COURSE01.lz".into(),
            bytes: gx_formats::lz::compress(project.coli.bytes()),
        },
        OpaqueAsset {
            name: "opaque.bin".into(),
            bytes: vec![1, 2, 3],
        },
    ];
    project.save(&project_dir).unwrap();

    let out = gx(&["project".as_ref(), "verify".as_ref(), project_dir.as_os_str()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["manifest_version"], 3);
    assert_eq!(report["coli_provenance_matches"], true);
    assert!(report["assets"].as_array().unwrap().iter().all(|asset| asset["matches"] == true));

    std::fs::write(project_dir.join("assets/opaque.bin"), [9, 2, 3]).unwrap();
    let out = gx(&["project".as_ref(), "verify".as_ref(), project_dir.as_os_str()]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("\"matches\": false"));
}

#[test]
fn project_import_load_and_save_preserve_opaque_assets() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    let imported = dir.path().join("imported");
    fixture_project(&source);

    let out = gx(&[
        "project".as_ref(),
        "import".as_ref(),
        source.as_os_str(),
        imported.as_os_str(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read(imported.join("assets/a.tpl")).unwrap(),
        [9, 8]
    );
    assert_eq!(
        std::fs::read(imported.join("assets/z.gma")).unwrap(),
        [3, 2, 1]
    );

    let out = gx(&["project".as_ref(), "load".as_ref(), imported.as_os_str()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!(
            "project {}\ntarget_slot 1\ncoli_bytes 244\nassets 2\nasset a.tpl 2\nasset z.gma 3\n",
            imported.display()
        )
    );

    let out = gx(&[
        "project".as_ref(),
        "node-info".as_ref(),
        imported.as_os_str(),
        "0".as_ref(),
    ]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let node_info = String::from_utf8_lossy(&out.stdout);
    assert!(node_info.contains("node_index=0"), "{node_info}");
    assert!(node_info.contains("checkpoint_count=0"), "{node_info}");
    assert!(node_info.contains("target_0x04=None"), "{node_info}");

    let before = std::fs::read(imported.join("coli.bin")).unwrap();
    let out = gx(&["project".as_ref(), "save".as_ref(), imported.as_os_str()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(std::fs::read(imported.join("coli.bin")).unwrap(), before);
}

#[test]
fn project_import_iso_extracts_course_files_and_preserves_destination_on_failure() {
    let dir = tempfile::tempdir().unwrap();
    let iso = dir.path().join("course.iso");
    let project = dir.path().join("project");
    write_synthetic_iso(&iso, 1, true);
    let out = gx(&[
        "project".as_ref(),
        "import-iso".as_ref(),
        iso.as_os_str(),
        project.as_os_str(),
        "--slot".as_ref(),
        "1".as_ref(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let loaded = ProjectFolder::load(&project).unwrap();
    assert_eq!(loaded.target_slot.get(), 1);
    assert_eq!(loaded.coli.bytes().len(), HEADER_SIZE + 12);
    assert_eq!(loaded.assets.len(), 4);
    assert_eq!(loaded.assets[0].name, "enemy_line/line__.bin");
    assert_eq!(loaded.assets[1].name, "stage/COLI_COURSE01.lz");
    assert_eq!(loaded.assets[2].name, "stage/st01.gma.lz");
    assert_eq!(loaded.assets[3].name, "stage/st01.tpl.lz");
    assert_eq!(loaded.assets[2].bytes, [0x47, 0x4d, 0x41]);
    let patched = dir.path().join("patched.iso");
    let out = gx(&[
        "project".as_ref(),
        "patch-iso".as_ref(),
        iso.as_os_str(),
        project.as_os_str(),
        patched.as_os_str(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(patched.is_file());

    let original_coli = std::fs::read(project.join("coli.bin")).unwrap();
    let original_lz = loaded.assets[1].bytes.clone();
    let mut edited_coli = None;
    for value in 1..=u8::MAX {
        let mut candidate = original_coli.clone();
        *candidate.last_mut().unwrap() = value;
        if gx_formats::lz::compress(&candidate).len() <= original_lz.len() {
            edited_coli = Some(candidate);
            break;
        }
    }
    let edited_coli = edited_coli.expect("synthetic COLI must have an edit that fits its extent");
    std::fs::write(project.join("coli.bin"), edited_coli).unwrap();
    let edited_iso = dir.path().join("edited.iso");
    let out = gx(&[
        "project".as_ref(),
        "patch-iso".as_ref(),
        iso.as_os_str(),
        project.as_os_str(),
        edited_iso.as_os_str(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let out = gx(&[
        "iso".as_ref(),
        "diff".as_ref(),
        iso.as_os_str(),
        edited_iso.as_os_str(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("stage/COLI_COURSE01.lz"), "{stdout}");
    assert!(stdout.contains("1 changed file(s)"), "{stdout}");

    let transplant = dir.path().join("slot3.iso");
    let out = gx(&[
        "project".as_ref(),
        "patch-iso".as_ref(),
        iso.as_os_str(),
        project.as_os_str(),
        transplant.as_os_str(),
        "--slot".as_ref(),
        "3".as_ref(),
    ]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("COLI_COURSE03"));
    assert!(!transplant.exists());

    let before = std::fs::read(project.join("project.json")).unwrap();
    let bad_iso = dir.path().join("missing.iso");
    write_synthetic_iso(&bad_iso, 1, false);
    let out = gx(&[
        "project".as_ref(),
        "import-iso".as_ref(),
        bad_iso.as_os_str(),
        project.as_os_str(),
        "--slot".as_ref(),
        "1".as_ref(),
    ]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("COLI_COURSE01"));
    assert_eq!(std::fs::read(project.join("project.json")).unwrap(), before);
}

fn write_synthetic_iso(path: &std::path::Path, slot: u8, include_coli: bool) {
    use gx_formats::disc_writer::{DiscFile, FstWriterOptions, build_synthetic_iso};
    let coli = synthetic_coli().bytes().to_vec();
    let mut files = vec![
        DiscFile {
            raw_path: format!("stage/COLI_COURSE{slot:02}.lz").into_bytes(),
            bytes: gx_formats::lz::compress(&coli),
        },
        DiscFile {
            raw_path: format!("stage/st{slot:02}.gma.lz").into_bytes(),
            bytes: vec![0x47, 0x4d, 0x41],
        },
        DiscFile {
            raw_path: format!("stage/st{slot:02}.tpl.lz").into_bytes(),
            bytes: vec![0x54, 0x50, 0x4c],
        },
        DiscFile {
            raw_path: b"enemy_line/line__.bin".to_vec(),
            bytes: vec![0x4c, 0x49, 0x4e, 0x45],
        },
    ];
    if !include_coli {
        files.remove(0);
    }
    let image = build_synthetic_iso(&files, FstWriterOptions::default()).unwrap();
    std::fs::write(path, image).unwrap();
}

#[test]
fn roundtrip_rewrites_project_without_changing_opaque_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    let output = dir.path().join("roundtrip");
    fixture_project(&source);
    let before_coli = std::fs::read(source.join("coli.bin")).unwrap();
    let before_a = std::fs::read(source.join("assets/a.tpl")).unwrap();
    let out = gx(&["roundtrip".as_ref(), source.as_os_str(), output.as_os_str()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(std::fs::read(output.join("coli.bin")).unwrap(), before_coli);
    assert_eq!(
        std::fs::read(output.join("assets/a.tpl")).unwrap(),
        before_a
    );
}

#[test]
fn repack_puts_an_unpacked_disc_together_again() {
    use gx_formats::disc_writer::{DiscFile, FstWriterOptions, build_synthetic_iso};
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let files = [("stage/a.bin", vec![1; 50]), ("b.bin", vec![2; 70])].map(|(path, bytes)| DiscFile { raw_path: path.into(), bytes });
    std::fs::write(at("game.iso"), build_synthetic_iso(&files, FstWriterOptions::default()).unwrap()).unwrap();
    let run = |args: &[&std::path::Path]| {
        let out = gx(&args.iter().map(|a| a.as_os_str()).collect::<Vec<_>>());
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    };
    assert!(run(&["unpack".as_ref(), &at("game.iso"), &at("files")]).0);
    std::fs::write(at("files/b.bin"), [3; 9000]).unwrap();
    std::fs::write(at("files/stage/c.bin"), [4; 10]).unwrap();
    let repack = || run(&["repack".as_ref(), &at("game.iso"), &at("files"), &at("out.iso")]);
    let (ok, said) = repack();
    assert!(ok && said.contains("moved: b.bin") && said.contains("added: stage/c.bin") && said.contains("1 files as they were"), "{said}");
    assert!(run(&["unpack".as_ref(), &at("out.iso"), &at("again")]).0);
    assert_eq!(std::fs::read(at("again/b.bin")).unwrap(), [3; 9000]);
    assert_eq!(std::fs::read(at("again/stage/c.bin")).unwrap(), [4; 10]);
    let (ok, said) = repack();
    assert!(!ok && said.contains("exists already"), "{said}");
}

#[test]
fn test_course_validates_inputs_before_launching_dolphin() {
    let dir = tempfile::tempdir().unwrap();
    let template = dir.path().join("template");
    std::fs::create_dir(&template).unwrap();
    let iso = dir.path().join("game.iso");
    std::fs::write(&iso, b"not launched").unwrap();
    let never = dir.path().join("dolphin-must-not-run");

    let run = |iso: &std::path::Path, course: &str, template: &std::path::Path| {
        gx(&[
            "test".as_ref(),
            "course".as_ref(),
            "--iso".as_ref(),
            iso.as_os_str(),
            "--course".as_ref(),
            course.as_ref(),
            "--template".as_ref(),
            template.as_os_str(),
            "--dolphin".as_ref(),
            never.as_os_str(),
        ])
    };
    let bad_slot = run(&iso, "2", &template);
    assert!(!bad_slot.status.success());
    assert!(String::from_utf8_lossy(&bad_slot.stderr).contains("slot"));
    let missing_iso = run(&dir.path().join("missing.iso"), "1", &template);
    assert!(!missing_iso.status.success());
    assert!(String::from_utf8_lossy(&missing_iso.stderr).contains("missing.iso"));
    let missing_template = run(&iso, "1", &dir.path().join("no-template"));
    assert!(!missing_template.status.success());
    assert!(String::from_utf8_lossy(&missing_template.stderr).contains("no-template"));
    let missing_dolphin = run(&iso, "1", &template);
    assert!(!missing_dolphin.status.success());
    assert!(String::from_utf8_lossy(&missing_dolphin.stderr).contains("dolphin-must-not-run"));
}

#[test]
fn project_track_length_reads_and_sets_the_course_length() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project");
    let mut bytes = synthetic_coli().bytes().to_vec();
    bytes.extend_from_slice(&7958.5f32.to_be_bytes());
    let project = ProjectFolder::new(
        CourseSlot::new(1).unwrap(),
        gx_formats::coli::ColiFile::from_bytes(&bytes).unwrap(),
    );
    project.save(&path).unwrap();

    let track_length = |extra: &[&str]| {
        let mut args: Vec<&std::ffi::OsStr> = vec![
            "project".as_ref(),
            "track-length".as_ref(),
            path.as_os_str(),
        ];
        args.extend(extra.iter().map(|arg| std::ffi::OsStr::new(*arg)));
        gx(&args)
    };
    let out = track_length(&[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "7958.5");

    let out = track_length(&["--set", "9000.25"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let reloaded = ProjectFolder::load(&path).unwrap();
    assert_eq!(reloaded.coli.track_length_value().unwrap(), 9000.25);
    assert_eq!(
        reloaded.coli.bytes()[..bytes.len() - 4],
        bytes[..bytes.len() - 4]
    );

    let out = track_length(&["--set", "-1"]);
    assert!(!out.status.success());
    assert_eq!(
        ProjectFolder::load(&path)
            .unwrap()
            .coli
            .track_length_value()
            .unwrap(),
        9000.25
    );
}

#[test]
fn project_surface_area_reads_and_sets_proven_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project");
    let project = ProjectFolder::new(CourseSlot::new(1).unwrap(), synthetic_surface_coli());
    project.save(&path).unwrap();

    let out = gx(&[
        "project".as_ref(),
        "surface-area".as_ref(),
        path.as_os_str(),
        "0".as_ref(),
    ]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("start_distance=10"), "{text}");
    assert!(text.contains("end_distance=20"), "{text}");
    assert!(text.contains("sentinel=false"), "{text}");

    let out = gx(&[
        "project".as_ref(),
        "surface-area".as_ref(),
        path.as_os_str(),
        "0".as_ref(),
        "--set-start".as_ref(),
        "30".as_ref(),
    ]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let reloaded = ProjectFolder::load(&path).unwrap();
    assert_eq!(
        reloaded
            .coli
            .surface_attribute_area(0)
            .unwrap()
            .unwrap()
            .start_distance(),
        30.0
    );
}

#[test]
fn project_checkpoint_grid_reads_and_sets_a_same_length_list() {
    let Some(files) = env_path("GX_RETAIL_FILES") else {
        return;
    };
    let compressed = std::fs::read(files.join("stage/COLI_COURSE01.lz")).unwrap();
    let decompressed = gx_formats::lz::decompress(&compressed).unwrap();
    let coli = gx_formats::coli::ColiFile::from_bytes(&decompressed).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project");
    ProjectFolder::new(CourseSlot::new(1).unwrap(), coli)
        .save(&path)
        .unwrap();

    let grid = |extra: &[&str]| {
        let mut args: Vec<&std::ffi::OsStr> = vec![
            "project".as_ref(),
            "checkpoint-grid".as_ref(),
            path.as_os_str(),
            "56".as_ref(),
        ];
        args.extend(extra.iter().map(|arg| std::ffi::OsStr::new(*arg)));
        gx(&args)
    };
    let out = grid(&[]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("cell=56 offset=0x15bec nodes=128,129"), "{text}");

    let out = grid(&["--set", "128,130"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains("nodes=128,130"));
    let reloaded = ProjectFolder::load(&path).unwrap();
    let grid_after = reloaded.coli.checkpoint_grid().unwrap();
    let nodes: Vec<u16> = grid_after.get(56).unwrap().indices().collect();
    assert_eq!(nodes, [128, 130]);

    for rejected in ["130,128", "128", "128,130,131"] {
        let out = grid(&["--set", rejected]);
        assert!(!out.status.success(), "{rejected} was accepted");
    }
}

#[test]
fn coli_relocations_lists_loader_relocated_words() {
    let Some(files) = env_path("GX_RETAIL_FILES") else {
        return;
    };
    let path = files.join("stage/COLI_COURSE01.lz");
    let out = gx(&["coli".as_ref(), "relocations".as_ref(), path.as_os_str()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(text.lines().count(), 1962);
    assert_eq!(text.lines().next(), Some("0xc 0x1bd04"));
}

#[test]
fn project_coli_gap_rewrites_the_saved_coli() {
    let Some(files) = env_path("GX_RETAIL_FILES") else {
        return;
    };
    let compressed = std::fs::read(files.join("stage/COLI_COURSE01.lz")).unwrap();
    let decompressed = gx_formats::lz::decompress(&compressed).unwrap();
    let coli = gx_formats::coli::ColiFile::from_bytes(&decompressed).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project");
    ProjectFolder::new(CourseSlot::new(1).unwrap(), coli)
        .save(&path)
        .unwrap();

    let run = |gap: &str| {
        gx(&[
            "project".as_ref(),
            "coli-gap".as_ref(),
            path.as_os_str(),
            "--gap".as_ref(),
            gap.as_ref(),
        ])
    };
    let out = run("0x1000");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains("0x2928e -> 0x2a28e"));
    let reloaded = ProjectFolder::load(&path).unwrap();
    assert_eq!(reloaded.coli.bytes().len(), decompressed.len() + 0x1000);

    assert!(!run("24").status.success());
}

#[test]
fn project_generate_loop_replaces_the_track_graph() {
    let Some(_files) = env_path("GX_RETAIL_FILES") else {
        return;
    };
    let iso = env_path("GX_RETAIL_ISO").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project");
    ProjectFolder::import_iso(&iso, &path, 1).unwrap();

    let run = |extra: &[&str]| {
        let mut args: Vec<&std::ffi::OsStr> =
            vec!["project".as_ref(), "generate-loop".as_ref(), path.as_os_str()];
        args.extend(extra.iter().map(|arg| std::ffi::OsStr::new(*arg)));
        gx(&args)
    };
    assert!(!run(&["--nodes", "3"]).status.success());
    let out = run(&["--nodes", "32"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains("generated track: 32 nodes, 1 segments"));
    let reloaded = ProjectFolder::load(&path).unwrap();
    assert_eq!(reloaded.coli.header().track_nodes.count, 32);
}

#[test]
fn project_generate_layout_takes_a_tube_shape_and_writes_the_axis() {
    let Some(_files) = env_path("GX_RETAIL_FILES") else {
        return;
    };
    let iso = env_path("GX_RETAIL_ISO").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project");
    ProjectFolder::import_iso(&iso, &path, 1).unwrap();
    // Tubes take no effects (they would sit on the axis): the demo layout without them.
    let demo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/layouts/demo-effects.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(demo).unwrap()).unwrap();
    json["effects"] = serde_json::json!({});
    let layout = dir.path().join("layout.json");
    std::fs::write(&layout, json.to_string()).unwrap();
    let axis = dir.path().join("axis.json");
    let run = |extra: &[&std::ffi::OsStr]| {
        let mut args: Vec<&std::ffi::OsStr> =
            vec!["project".as_ref(), "generate-layout".as_ref(), path.as_os_str(), layout.as_os_str()];
        args.extend_from_slice(extra);
        gx(&args)
    };
    let bad = run(&["--shape".as_ref(), "pipe".as_ref(), "--radius".as_ref(), "5".as_ref()]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("radius"), "{}", String::from_utf8_lossy(&bad.stderr));
    let out = run(&["--shape".as_ref(), "pipe".as_ref(), "--centreline".as_ref(), axis.as_os_str()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let samples: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(&axis).unwrap()).unwrap();
    assert!(samples.len() > 64 && samples[0]["distance"] == 0.0, "{}", samples.len());
    // An existing axis file is not overwritten.
    let again = run(&["--shape".as_ref(), "pipe".as_ref(), "--centreline".as_ref(), axis.as_os_str()]);
    assert!(!again.status.success(), "the existing {} must be refused", axis.display());
    // The leaf is a pipe: the last generated segment carries PIPE_FLAGS.
    let project = ProjectFolder::load(&path).unwrap();
    let bytes = project.coli.bytes();
    let u = |o: usize| u32::from_be_bytes(bytes[o..o + 4].try_into().unwrap()) as usize;
    let root = u(u(0x0c) + 8);
    assert_eq!(gx_track::curve::leaf_flags(bytes, root).unwrap(), Some(gx_track::generate::PIPE_FLAGS));
    // A whole-lap --shape and layout sections are exclusive.
    json["sections"] = serde_json::json!([{ "from": 1500, "to": 3200, "shape": { "kind": "pipe", "radius": 60 } }]);
    let sectioned = dir.path().join("sectioned.json");
    std::fs::write(&sectioned, json.to_string()).unwrap();
    let both = gx(&["project".as_ref(), "generate-layout".as_ref(), path.as_os_str(), sectioned.as_os_str(), "--shape".as_ref(), "cylinder".as_ref()]);
    assert!(!both.status.success());
    assert!(String::from_utf8_lossy(&both.stderr).contains("sections"), "{}", String::from_utf8_lossy(&both.stderr));
    let sections_only = gx(&["project".as_ref(), "generate-layout".as_ref(), path.as_os_str(), sectioned.as_os_str()]);
    assert!(sections_only.status.success(), "{}", String::from_utf8_lossy(&sections_only.stderr));
}

#[test]
fn project_dump_track_and_edit_track_edit_the_imported_course() {
    let Some(_files) = env_path("GX_RETAIL_FILES") else {
        return;
    };
    let iso = env_path("GX_RETAIL_ISO").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project");
    ProjectFolder::import_iso(&iso, &path, 1).unwrap();
    let run = |sub: &str, extra: &[&str]| {
        let mut args: Vec<&std::ffi::OsStr> = vec!["project".as_ref(), sub.as_ref(), path.as_os_str()];
        args.extend(extra.iter().map(|arg| std::ffi::OsStr::new(*arg)));
        gx(&args)
    };
    let dump = run("dump-track", &[]);
    assert!(dump.status.success(), "{}", String::from_utf8_lossy(&dump.stderr));
    let text = String::from_utf8_lossy(&dump.stdout).into_owned();
    assert!(text.contains("root 0: nodes 0..="), "{text}");
    assert!(text.contains("segment []"), "{text}");

    // Malformed edit lists fail with a message and leave the project alone.
    let before = ProjectFolder::load(&path).unwrap().coli.bytes().to_vec();
    for bad in ["[", "{}", r#"[{"op":"nope"}]"#, r#"[{"op":"translate_root","root":99,"delta":[0,0,0]}]"#, r#"[{"op":"scale_root","root":0,"factor":0}]"#, "/nonexistent/edits.json"] {
        let out = run("edit-track", &["--edit", bad]);
        assert!(!out.status.success(), "{bad}");
        assert!(!out.stderr.is_empty(), "{bad}");
    }
    assert_eq!(ProjectFolder::load(&path).unwrap().coli.bytes(), &before[..]);

    // Inline JSON, then a JSON file.
    let out = run("edit-track", &["--edit", r#"[{"op":"translate_root","root":0,"delta":[10,0,-20]}]"#]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains("shifted"));
    let file = dir.path().join("edits.json");
    std::fs::write(&file, r#"[{"op":"set_width","root":0,"width":70}]"#).unwrap();
    let out = run("edit-track", &["--edit", file.to_str().unwrap()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let after = ProjectFolder::load(&path).unwrap();
    let graph = gx_formats::coli_layout::read_track_graph(after.coli.bytes()).unwrap();
    let retail = gx_formats::coli_layout::read_track_graph(&before).unwrap();
    assert_ne!(graph.nodes[0].checkpoints, retail.nodes[0].checkpoints);
    after.coli.validate_bounds().unwrap();
}

#[test]
fn project_generate_layout_applies_custom_textures_and_scenery() {
    let Some(_files) = env_path("GX_RETAIL_FILES") else {
        return;
    };
    let iso = env_path("GX_RETAIL_ISO").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project");
    ProjectFolder::import_iso(&iso, &path, 1).unwrap();
    let png = |name: &str, side: u32| {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, side, side);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let data: Vec<u8> = (0..side * side).flat_map(|i| [(i % side * 255 / side) as u8, (i / side * 255 / side) as u8, 128]).collect();
        encoder.write_header().unwrap().write_image_data(&data).unwrap();
        let file = dir.path().join(name);
        std::fs::write(&file, &out).unwrap();
        (file, out)
    };
    let (_, road_bytes) = png("road.png", 64);
    let (flag_png, flag_bytes) = png("flag.png", 32);
    // A one-triangle glb whose only texture is the flag PNG.
    let glb = {
        let mut bin = Vec::new();
        for v in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0] {
            bin.extend(v.to_le_bytes());
        }
        for v in [0.0f32, 1.0, 0.0].repeat(3) {
            bin.extend(v.to_le_bytes());
        }
        for v in [0.0f32, 0.0, 1.0, 0.0, 0.0, 1.0] {
            bin.extend(v.to_le_bytes());
        }
        let png_at = bin.len();
        bin.extend(&flag_bytes);
        let doc = serde_json::json!({
            "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2}, "material": 0}]}],
            "materials": [{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}}],
            "textures": [{"source": 0}], "images": [{"bufferView": 3}], "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 36}, {"buffer": 0, "byteOffset": 36, "byteLength": 36},
                {"buffer": 0, "byteOffset": 72, "byteLength": 24}, {"buffer": 0, "byteOffset": png_at, "byteLength": flag_bytes.len()},
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC2"},
            ],
        });
        let pad = |mut v: Vec<u8>, b: u8| {
            while !v.len().is_multiple_of(4) {
                v.push(b);
            }
            v
        };
        let (json, bin) = (pad(serde_json::to_vec(&doc).unwrap(), b' '), pad(bin, 0));
        let mut out = b"glTF".to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend(((12 + 8 + json.len() + 8 + bin.len()) as u32).to_le_bytes());
        out.extend((json.len() as u32).to_le_bytes());
        out.extend(0x4E4F_534Au32.to_le_bytes());
        out.extend(json);
        out.extend((bin.len() as u32).to_le_bytes());
        out.extend(0x004E_4942u32.to_le_bytes());
        out.extend(bin);
        out
    };
    std::fs::write(dir.path().join("flag.glb"), &glb).unwrap();
    let demo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/layouts/demo-effects.json");
    let mut json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(demo).unwrap()).unwrap();
    json["effects"] = serde_json::json!({});
    json["road_texture"] = "road.png".into();
    json["scenery"] = serde_json::json!([{"model": "flag.glb", "position": [40, 2, -200], "yaw": 45, "scale": 3}]);
    let layout = dir.path().join("layout.json");
    std::fs::write(&layout, json.to_string()).unwrap();
    let visuals = ["--road-model", "C01_ROAD01", "--barrier-model", "C01_GUARDRAIL01", "--surface-model", "C01_ROAD07", "--hide-prefix", "C01_ROAD,C01_GUARDRAIL,C01_POWER_UP"];
    let run = |extra: &[&std::ffi::OsStr]| {
        let mut args: Vec<&std::ffi::OsStr> = vec!["project".as_ref(), "generate-layout".as_ref(), path.as_os_str(), layout.as_os_str()];
        args.extend(visuals.iter().map(|v| std::ffi::OsStr::new(*v)));
        args.extend_from_slice(extra);
        gx(&args)
    };
    let out = run(&["--barrier-texture".as_ref(), flag_png.as_os_str()]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(text.contains("custom texture: stage TPL #") && text.contains("64x64 CMPR"), "{text}");
    assert!(text.contains("custom scenery: 1 model(s), 1 triangles"), "{text}");
    let project = ProjectFolder::load(&path).unwrap();
    let asset = |name: &str| project.assets.iter().find(|a| a.name == name).map(|a| a.bytes.clone());
    assert_eq!(asset("custom/road_texture.png"), Some(road_bytes), "the layout's PNG, resolved next to the layout file");
    assert_eq!(asset("custom/barrier_texture.png"), Some(flag_bytes), "the flag overrides the layout");
    assert_eq!(asset("custom/scenery/01-flag.glb"), Some(glb));
    // Missing and malformed inputs fail with the path or reason and leave the project alone.
    let before = std::fs::read(path.join("project.json")).unwrap();
    json["road_texture"] = "missing.png".into();
    std::fs::write(&layout, json.to_string()).unwrap();
    let out = run(&[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("missing.png"), "{}", String::from_utf8_lossy(&out.stderr));
    json["road_texture"] = serde_json::Value::Null;
    json["scenery"][0]["scale"] = 0.into();
    std::fs::write(&layout, json.to_string()).unwrap();
    let out = run(&[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("scale"), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(std::fs::read(path.join("project.json")).unwrap(), before);
}

#[test]
fn generate_layout_takes_retail_iso_and_the_old_scenery_iso_name() {
    let help = gx(&["project".as_ref(), "generate-layout".as_ref(), "--help".as_ref()]);
    assert!(String::from_utf8_lossy(&help.stdout).contains("--retail-iso"));
    let dir = tempfile::tempdir().unwrap();
    for flag in ["--retail-iso", "--scenery-iso"] {
        let missing = dir.path().join("no-project");
        let out = gx(&["project".as_ref(), "generate-layout".as_ref(), missing.as_os_str(), "layout.json".as_ref(), flag.as_ref(), "game.iso".as_ref()]);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success());
        assert!(!stderr.contains("unexpected argument"), "{flag} is accepted: {stderr}");
    }
}
