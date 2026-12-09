//! R1 (rename to Tadpole), change request section 7.3: the dependency-seed key keeps its
//! hash-domain string. Changing it would change every key and orphan every seed on disk, so
//! the key of a fixed input is pinned here. The hex below was computed on `main` BEFORE the
//! rename; it must never change in R1.

use std::collections::BTreeMap;

use treepool_core::deps::key::DepsKey;
use treepool_core::deps::pm::PmKind;
use treepool_core::deps::scripts::ScriptsPolicy;

fn fixed_key() -> DepsKey {
    let mut config = BTreeMap::new();
    config.insert(".nvmrc".to_owned(), "0123456789abcdef".to_owned());
    DepsKey {
        lockfile: "package-lock.json".to_owned(),
        lockfile_sha256: "ab".repeat(32),
        pm: PmKind::Npm,
        pm_version: "10.9.9".to_owned(),
        node_version: "22.1.0".to_owned(),
        platform: "macos".to_owned(),
        arch: "aarch64".to_owned(),
        scripts_policy: ScriptsPolicy::Strict,
        workspace: vec!["package.json".to_owned()],
        config,
    }
}

#[test]
fn the_deps_key_of_a_fixed_lockfile_equals_the_key_computed_before_the_rename() {
    let key = fixed_key();
    assert!(
        key.canonical().starts_with("treepool-deps-key/1\n"), // legacy-name: hash domain, changing it invalidates every seed
        "the hash domain string must not change in R1"
    );
    assert_eq!(
        key.hex(),
        "2d47bf4c2e58a5ebc5a469c84a7c581cd49341a41752829d97125bbbe67ab57b",
        "seed key changed: every seed on disk would be orphaned"
    );
}
