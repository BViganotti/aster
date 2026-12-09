//! Headless browser smoke test for the Playground.
//!
//! Chrome is not a build or runtime dependency. When a local Chrome binary is
//! present this test opens the embedded Playground headlessly, compiles and
//! runs the default example, and checks the DOM markers written by app.js.
//! When Chrome is absent the test is skipped.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

fn chrome() -> Option<&'static str> {
    let candidates = [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
    ];
    candidates
        .iter()
        .copied()
        .find(|path| Path::new(path).exists())
}

#[test]
fn playground_compiles_and_runs_in_a_browser() {
    let Some(chrome) = chrome() else {
        eprintln!("skipping browser smoke test: Chrome not found");
        return;
    };
    let server = aster_play::start(0, false).unwrap();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let profile = std::env::temp_dir().join(format!("aster-chrome-{nanos}"));
    std::fs::create_dir_all(&profile).unwrap();
    let url = format!("{}&run=1", server.url());
    let dom_path = profile.join("dom.html");
    let stdout = std::fs::File::create(&dom_path).expect("dom file");
    let mut child = Command::new(chrome)
        .args([
            "--headless=new",
            "--disable-gpu",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-background-networking",
            "--disable-sync",
            "--disable-extensions",
            "--virtual-time-budget=12000",
            "--dump-dom",
        ])
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg(&url)
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::null())
        .spawn()
        .expect("failed to launch Chrome");
    let mut waited = 0;
    let mut finished = false;
    while waited < 300 {
        if child.try_wait().expect("chrome wait").is_some() {
            finished = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        waited += 1;
    }
    if !finished {
        let _ = child.kill();
        let _ = child.wait();
    }
    // Best-effort cleanup of helper processes using this isolated profile.
    #[cfg(unix)]
    {
        let _ = Command::new("pkill")
            .arg("-f")
            .arg(profile.display().to_string())
            .output();
    }
    let dom = std::fs::read_to_string(&dom_path).unwrap_or_default();
    assert!(
        dom.contains("data-test-status=\"ran\""),
        "browser did not run the example: {}",
        &dom[..dom.len().min(2000)]
    );
    assert!(dom.contains("data-test-output=\"7\n\""), "unexpected output: {dom}");
    assert!(dom.contains("data-test-return=\"0\""), "unexpected return value: {dom}");
}
