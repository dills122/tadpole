//! R1 (rename to Tadpole): the wire (CR 1.2, test 5 and 10 of section 3a) and the report of a
//! repository whose old state could not be moved (CR 7.4). The old-format request bodies are
//! written with the old names on purpose: this file is on the grep test's allow-list.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::*;

fn registry_bytes(dir: &Path) -> Vec<Vec<u8>> {
    ["registry.db", "registry.db-wal", "registry.db-shm"]
        .iter()
        .map(|f| std::fs::read(dir.join(f)).unwrap_or_default())
        .collect()
}

fn call(server: &Server, line: &str) -> Value {
    let (conn, _rx) = server.connect();
    let out = server.handle_line(&conn, line);
    serde_json::from_str(&out.lines[0]).unwrap()
}

fn status_request(key: &str, version: &str) -> String {
    json!({"jsonrpc": "2.0", key: version, "id": 1, "method": "diagnostics.status", "params": {}})
        .to_string()
}

#[test]
fn a_request_with_the_old_key_is_unsupported_and_mutates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::new(Registry::open(&dir.path().join("registry.db")).unwrap());
    let before = registry_bytes(dir.path());

    let reply = call(&server, &status_request("treepool", "treepool/0")); // legacy-name: an old client
    assert_eq!(
        reply["error"]["data"]["kind"], "unsupported_version",
        "{reply}"
    );
    assert_eq!(
        reply["error"]["data"]["details"]["supported"],
        json!(["tadpole/0"])
    );

    // The new key with the old value is the same refusal, and the old key's version number
    // is reported as what was asked for.
    let reply = call(&server, &status_request("tadpole", "treepool/0")); // legacy-name: wrong value
    assert_eq!(
        reply["error"]["data"]["kind"], "unsupported_version",
        "{reply}"
    );
    assert_eq!(reply["error"]["data"]["details"]["requested"], "treepool/0"); // legacy-name

    let reply = call(&server, &status_request("tadpole", "tadpole/9"));
    assert_eq!(reply["error"]["data"]["details"]["requested"], "tadpole/9");

    assert_eq!(
        registry_bytes(dir.path()),
        before,
        "the registry is byte-identical"
    );
}

#[test]
fn a_request_with_the_new_key_works_and_the_daemon_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::new(Registry::open(&dir.path().join("registry.db")).unwrap());
    let reply = call(&server, &status_request("tadpole", "tadpole/0"));
    assert!(reply.get("error").is_none(), "{reply}");
    assert_eq!(reply["result"]["api_version"], "tadpole/0");
}

#[test]
fn a_repository_whose_old_state_could_not_be_moved_is_daemon_trouble_for_that_repository() {
    let dir = tempfile::tempdir().unwrap();
    let common: PathBuf = dir.path().join("repo/.git");
    std::fs::create_dir_all(common.join("treepool")).unwrap(); // legacy-name: unmoved old state
    std::fs::create_dir_all(common.join("tadpole")).unwrap();
    let mut reg = Registry::open(&dir.path().join("registry.db")).unwrap();
    let record = crate::registry::RepoRecord {
        id: crate::registry::derive_repo_id(&common),
        display_name: "r".into(),
        common_dir: common.clone(),
        primary_path: common.parent().unwrap().to_path_buf(),
        volume: tadpole_core::types::VolumeId(7),
        backend: tadpole_core::types::BackendId::new("clone"),
        management: crate::registry::Management::Enabled,
        availability: crate::registry::Availability::Available,
    };
    reg.upsert_repo(&record).unwrap();
    let server = Server::new(reg);

    let reply = call(&server, &status_request("tadpole", "tadpole/0"));
    let attention = reply["result"]["attention"].as_array().unwrap();
    let mine: Vec<&Value> = attention
        .iter()
        .filter(|a| a["kind"] == "daemon_trouble" && a["repo_id"] == record.id.as_str())
        .collect();
    assert_eq!(mine.len(), 1, "{attention:?}");

    // The owner fixes it by hand; the item goes away on its own.
    std::fs::remove_dir_all(common.join("treepool")).unwrap(); // legacy-name
    let reply = call(&server, &status_request("tadpole", "tadpole/0"));
    let attention = reply["result"]["attention"].as_array().unwrap();
    assert!(
        attention.iter().all(|a| a["kind"] != "daemon_trouble"),
        "{attention:?}"
    );
}

#[test]
fn a_released_repository_with_old_state_can_be_enrolled_again_without_a_restart() {
    use std::os::unix::fs::MetadataExt;
    use std::process::Command;
    use tadpole_core::types::{Capability, Support, VolumeId};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "commit.gpgsign", "false"],
        &["commit", "-q", "--allow-empty", "-m", "first"],
    ] {
        let out = Command::new("/usr/bin/git")
            .args(args)
            .current_dir(&repo)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &home)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
    }
    // What `release` (without --purge) leaves behind in a repository from before the rename.
    let old = repo.join(".git/treepool"); // legacy-name: state kept by `release`
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("journal.log"), "kept\n").unwrap();

    let enroller = crate::enroll::Enroller::with_probe(
        tadpole_core::git::Git::new().scrubbed(&home),
        Box::new(|p| {
            Ok(Capability {
                volume: VolumeId(std::fs::metadata(p).unwrap().dev()),
                support: Support::Supported,
            })
        }),
    );
    let server =
        Server::new(Registry::open(&root.join("registry.db")).unwrap()).with_enroller(enroller);
    let line = json!({"jsonrpc": "2.0", "tadpole": "tadpole/0", "id": 1, "method": "repos.enroll",
                      "params": {"path": repo.to_string_lossy()}})
    .to_string();
    let reply = call(&server, &line);
    assert!(reply.get("error").is_none(), "{reply}");
    assert_eq!(
        std::fs::read(repo.join(".git/tadpole/enabled")).unwrap(),
        b"enabled"
    );
    assert!(!old.exists(), "the old state moved");
    assert_eq!(
        std::fs::read(repo.join(".git/tadpole/journal.log")).unwrap(),
        b"kept\n"
    );
}
