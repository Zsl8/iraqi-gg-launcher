//! Headless end-to-end check of the download engine against a running iraqi.gg server.
//!   e2e install <api> <slug> <dir> <expected_dir> [cancel_after_mb]
//!   e2e verify  <api> <slug> <dir> <expected_dir>
//! Signs in with IRAQI_USER / IRAQI_PASS.
use iraqi_launcher_lib::engine::{self, Ctx, Limiter, Progress};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

fn tree(root: &Path, skip: &str) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            if rel == skip || rel == ".iraqi-delete" {
                continue;
            }
            if e.file_type().unwrap().is_dir() {
                stack.push(p);
            } else {
                m.insert(rel, blake3::hash(&std::fs::read(&p).unwrap()).to_hex().to_string());
            }
        }
    }
    m
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (mode, api, slug, dir, expected) = (&a[0], &a[1], &a[2], PathBuf::from(&a[3]), PathBuf::from(&a[4]));
    let http = reqwest::Client::new();
    let login: serde_json::Value = http
        .post(format!("{api}/api/v1/auth/login"))
        .json(&serde_json::json!({"username": std::env::var("IRAQI_USER")?, "password": std::env::var("IRAQI_PASS")?}))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let session = login["token"].as_str().unwrap().to_string();
    let cat: serde_json::Value = http.get(format!("{api}/api/v1/catalog")).bearer_auth(&session).send().await?.error_for_status()?.json().await?;
    let g = cat["games"].as_array().unwrap().iter().find(|g| g["slug"] == slug.as_str()).expect("game not in catalog");
    let progress = Arc::new(Progress::default());
    let cancel = Arc::new(AtomicBool::new(false));
    let ctx = Arc::new(Ctx {
        http,
        cdn: cat["cdn"].as_str().unwrap().into(),
        token: Arc::new(std::sync::RwLock::new(cat["download_token"].as_str().unwrap().into())),
        connections: 8,
        limiter: Arc::new(Limiter::new(0)),
        cancel: cancel.clone(),
        progress: progress.clone(),
    });
    if let Some(mb) = a.get(5).and_then(|s| s.parse::<u64>().ok()) {
        let (p, c) = (progress.clone(), cancel.clone());
        tokio::spawn(async move {
            while p.dl_done.load(Relaxed) < mb << 20 {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            c.store(true, Relaxed);
        });
    }
    let t0 = std::time::Instant::now();
    let r = match mode.as_str() {
        "install" => engine::install(ctx, dir.clone(), g["build"]["id"].as_str().unwrap(), g["build"]["manifest"].as_str().unwrap()).await.map(|_| 0),
        "verify" => engine::verify(ctx, dir.clone()).await,
        _ => panic!("mode"),
    };
    let mb = |b: u64| b as f64 / 1048576.0;
    println!(
        "{mode}: {:?} in {:.2}s — downloaded {:.2} MiB (planned {:.2}), wrote {:.2} MiB",
        r.as_ref().map_err(|e| format!("{e:#}")),
        t0.elapsed().as_secs_f64(),
        mb(progress.dl_done.load(Relaxed)),
        mb(progress.dl_total.load(Relaxed)),
        mb(progress.disk_done.load(Relaxed))
    );
    if let Err(e) = r {
        if engine::is_cancelled(&e) {
            println!("(cancelled as requested — partial state kept for resume)");
            return Ok(());
        }
        return Err(e);
    }
    let (got, want) = (tree(&dir, ".iraqi"), tree(&expected, ""));
    if got == want {
        println!("MATCH: {} files identical to {}", got.len(), expected.display());
        Ok(())
    } else {
        for (k, v) in &want {
            if got.get(k) != Some(v) {
                println!("  differs/missing: {k}");
            }
        }
        for k in got.keys().filter(|k| !want.contains_key(*k)) {
            println!("  extra: {k}");
        }
        anyhow::bail!("MISMATCH")
    }
}
