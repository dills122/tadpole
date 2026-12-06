use super::*;
use std::fs;

const ALL: [FixtureKind; 6] = [
    FixtureKind::SmallFiles,
    FixtureKind::LargeAssets,
    FixtureKind::BuildHeavy,
    FixtureKind::MultiRevision,
    FixtureKind::Transforming,
    FixtureKind::Submodule,
];

fn tiny(seed: u64) -> FixtureOptions {
    FixtureOptions {
        seed,
        scale: Scale::Tiny,
    }
}

fn build(kind: FixtureKind, seed: u64) -> (ScratchDir, Fixture) {
    let dir = ScratchDir::new("fixture-test").unwrap();
    let f = Fixture::try_build(kind, dir.path(), tiny(seed)).unwrap();
    (dir, f)
}

#[test]
fn same_seed_gives_identical_tree_hashes() {
    for kind in ALL {
        let (_d1, a) = build(kind, 7);
        let (_d2, b) = build(kind, 7);
        assert_eq!(a.tree, b.tree, "{kind:?} tree differs");
        assert_eq!(a.head, b.head, "{kind:?} commit differs");
        assert_eq!(a.branches, b.branches, "{kind:?} branches differ");
        assert_eq!(a.expected_output, b.expected_output);
        assert_eq!(a.tree.len(), 40, "{kind:?} tree id is a sha1 hex");
    }
}

#[test]
fn different_seed_changes_the_tree() {
    for kind in ALL {
        let (_d1, a) = build(kind, 1);
        let (_d2, b) = build(kind, 2);
        assert_ne!(a.tree, b.tree, "{kind:?} ignores the seed");
    }
}

#[test]
fn worktree_is_clean_and_head_matches() {
    for kind in ALL {
        let (_d, f) = build(kind, 3);
        assert_eq!(f.git(&["status", "--porcelain"]).unwrap(), "", "{kind:?}");
        assert_eq!(f.git(&["rev-parse", "HEAD"]).unwrap(), f.head);
        assert_eq!(f.git(&["rev-parse", "HEAD^{tree}"]).unwrap(), f.tree);
        assert_eq!(f.git(&["branch", "--show-current"]).unwrap(), "main");
    }
}

#[test]
fn writes_only_inside_the_given_dir() {
    for kind in ALL {
        let (d, _f) = build(kind, 4);
        let mut names: Vec<String> = fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        let allowed = ["home", "repo", "sub-origin"];
        assert!(
            names.iter().all(|n| allowed.contains(&n.as_str())),
            "{kind:?} unexpected entries {names:?}"
        );
        assert!(names.contains(&"repo".to_string()));
    }
}

#[test]
fn refuses_a_non_empty_directory() {
    let d = ScratchDir::new("fixture-nonempty").unwrap();
    fs::write(d.path().join("keep.txt"), b"x").unwrap();
    let r = Fixture::try_build(FixtureKind::SmallFiles, d.path(), tiny(1));
    assert!(r.is_err());
    assert!(d.path().join("keep.txt").exists());
}

#[test]
fn history_is_secret_free_and_uses_a_fixed_identity() {
    for kind in ALL {
        let (_d, f) = build(kind, 5);
        let who = f.git(&["log", "--format=%an <%ae> %cn <%ce>"]).unwrap();
        for line in who.lines() {
            assert_eq!(
                line,
                "Treepool Fixture <fixture@example.invalid> Treepool Fixture <fixture@example.invalid>"
            );
        }
        let files = f.git(&["ls-files", "-z"]).unwrap();
        for name in files.split('\0').filter(|n| !n.is_empty()) {
            let Ok(text) = fs::read_to_string(f.root.join(name)) else {
                continue; // binary payloads
            };
            for needle in ["PRIVATE KEY", "AKIA", "ghp_", "password", "secret"] {
                assert!(!text.contains(needle), "{kind:?} {name} has {needle}");
            }
        }
    }
}

#[test]
fn small_files_standard_scale_matches_the_spike_shape() {
    let d = ScratchDir::new("fixture-small").unwrap();
    let f = Fixture::build(FixtureKind::SmallFiles, d.path());
    let listing = f.git(&["ls-files", "-z"]).unwrap();
    let payload: Vec<&str> = listing
        .split('\0')
        .filter(|n| n.starts_with("data/"))
        .collect();
    assert_eq!(payload.len(), 2000);
    for name in payload.iter().take(20) {
        assert_eq!(fs::metadata(f.root.join(name)).unwrap().len(), 2048);
    }
    assert!(listing.contains(".gitignore"));
}

#[test]
#[ignore = "writes about 160 MiB; run with --ignored"]
fn large_assets_standard_scale_matches_the_spike_shape() {
    let d = ScratchDir::new("fixture-large").unwrap();
    let f = Fixture::build(FixtureKind::LargeAssets, d.path());
    let listing = f.git(&["ls-files", "-z"]).unwrap();
    let assets: Vec<&str> = listing
        .split('\0')
        .filter(|n| n.starts_with("assets/"))
        .collect();
    assert_eq!(assets.len(), 20);
    for name in assets {
        assert_eq!(
            fs::metadata(f.root.join(name)).unwrap().len(),
            8 * 1024 * 1024
        );
    }
}

#[test]
fn build_heavy_really_builds_and_prints_the_expected_checksum() {
    let (d, f) = build(FixtureKind::BuildHeavy, 6);
    let expected = f.expected_output.clone().expect("expected output");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let target = d.path().join("home").join("target");
    let out = std::process::Command::new(cargo)
        .current_dir(&f.root)
        .env("CARGO_TARGET_DIR", &target)
        .args(["run", "--locked", "--offline", "--quiet"])
        .output()
        .unwrap();
    assert!(out.status.success(), "build failed: {}", out.status);
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), expected);
    // Build output stays private: ignored, never tracked.
    assert_eq!(f.git(&["status", "--porcelain"]).unwrap(), "");
}

#[test]
fn multi_revision_has_history_branches_a_merge_and_a_moving_main() {
    let (_d, mut f) = build(FixtureKind::MultiRevision, 8);
    let count: usize = f
        .git(&["rev-list", "--count", "HEAD"])
        .unwrap()
        .parse()
        .unwrap();
    assert!(count >= 10, "history too short: {count}");
    assert!(f.branches.contains_key("release/1"));
    assert!(f.branches.contains_key("topic/side"));
    assert!(!f.git(&["rev-list", "--merges", "HEAD"]).unwrap().is_empty());
    let before = f.head.clone();
    f.advance_main(3).unwrap();
    assert_ne!(f.head, before);
    assert_eq!(f.git(&["rev-parse", "HEAD"]).unwrap(), f.head);
    assert_eq!(f.git(&["rev-parse", "main"]).unwrap(), f.head);
    assert_eq!(f.git(&["status", "--porcelain"]).unwrap(), "");

    // Advancing is deterministic too.
    let (_d2, mut g) = build(FixtureKind::MultiRevision, 8);
    g.advance_main(3).unwrap();
    assert_eq!(f.tree, g.tree);
}

#[test]
fn transforming_fixture_carries_transforming_attributes() {
    let (_d, f) = build(FixtureKind::Transforming, 9);
    let attrs = fs::read_to_string(f.root.join(".gitattributes")).unwrap();
    for needle in ["eol=crlf", "filter=", "ident", "export-subst"] {
        assert!(attrs.contains(needle), "missing {needle}");
    }
    assert!(!f
        .git(&["config", "--local", "--get", "filter.rot13.clean"])
        .unwrap()
        .is_empty());
}

#[test]
fn submodule_fixture_has_a_gitlink_and_a_relative_url() {
    let (d, f) = build(FixtureKind::Submodule, 10);
    let modules = fs::read_to_string(f.root.join(".gitmodules")).unwrap();
    assert!(modules.contains("url = ../sub-origin"));
    assert!(f
        .git(&["ls-tree", "-r", "HEAD"])
        .unwrap()
        .contains("160000 commit"));
    assert!(d.path().join("sub-origin").is_dir());
    assert!(f.root.join("vendor/dep").is_dir());
}
