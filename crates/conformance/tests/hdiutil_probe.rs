//! THROWAWAY probe. Never merged. Fails on purpose so CI prints the output.
use std::process::Command;

fn run(args: &[&str]) -> String {
    let o = Command::new(args[0]).args(&args[1..]).output();
    match o {
        Ok(o) => format!(
            "$ {}\nstatus={:?}\nstdout={}\nstderr={}\n",
            args.join(" "),
            o.status.code(),
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        ),
        Err(e) => format!("$ {} => spawn error {e}\n", args.join(" ")),
    }
}

#[test]
fn probe() {
    let t = std::env::temp_dir().join(format!("tp-probe-{}", std::process::id()));
    std::fs::create_dir_all(t.join("mnt")).unwrap();
    let dmg = t.join("p.dmg");
    let mnt = t.join("mnt");
    let mut log = String::new();
    log += &run(&["id", "-u"]);
    log += &run(&["sw_vers", "-productVersion"]);
    log += &run(&[
        "hdiutil",
        "create",
        "-size",
        "64m",
        "-fs",
        "APFS",
        "-volname",
        "tpprobe",
        dmg.to_str().unwrap(),
    ]);
    log += &run(&[
        "hdiutil",
        "attach",
        "-nobrowse",
        "-noverify",
        "-noautoopen",
        "-mountpoint",
        mnt.to_str().unwrap(),
        dmg.to_str().unwrap(),
    ]);
    log += &run(&["df", "-k", mnt.to_str().unwrap()]);
    log += &run(&["hdiutil", "detach", mnt.to_str().unwrap()]);
    panic!("PROBE OUTPUT\n{log}");
}
