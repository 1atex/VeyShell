use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn preview_is_local_and_stale_or_revoked_tasks_fail() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("Veyra");
    let source = dir.path().join("Мой сайт");
    fs::create_dir(&profile).unwrap();
    fs::create_dir(&source).unwrap();
    let index = source.join("index.html");
    fs::write(&index, "first").unwrap();
    let file = profile.join("site-task.json");
    let data = serde_json::to_vec(&json!({
        "created":SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs(),
        "nonce":[0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15],
        "args":[source,"web","127.0.0.1","22","/releases"]
    }))
    .unwrap();
    fs::write(&file, &data).unwrap();
    let id = hex::encode(Sha256::digest(data));
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_veyra-mcp"))
            .env("LOCALAPPDATA", dir.path())
            .args(["--task", &id])
            .args(args)
            .output()
            .unwrap()
    };
    let output = run(&[]);
    assert!(output.status.success(), "{:?}", output.stderr);
    let preview: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(preview["files"][0]["name"], "index.html");
    assert_eq!(preview["bytes"], 5);
    let digest = preview["digest"].as_str().unwrap();
    fs::write(index, "other").unwrap();
    assert_ne!(
        serde_json::from_slice::<Value>(&run(&[]).stdout).unwrap()["digest"],
        digest
    );
    assert!(!run(&["--publish", digest]).status.success());
    fs::remove_file(file).unwrap();
    assert!(!run(&[]).status.success());
}
