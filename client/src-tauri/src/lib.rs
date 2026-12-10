pub mod engine;
mod sys;
mod vault;

use engine::{Ctx, Limiter, Progress};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder,
};

const DEFAULT_API: &str = match option_env!("IRAQI_API") {
    Some(v) => v,
    None => "http://127.0.0.1:8080",
};

/// Which launcher this is (iraqi, assem, swat): its update channel on the server.
pub const BRAND: &str = match option_env!("IRAQI_BRAND") {
    Some(v) => v,
    None => "iraqi",
};
/// Name shown to players (window, tray, messages).
pub const BRAND_NAME: &str = match option_env!("IRAQI_BRAND_NAME") {
    Some(v) => v,
    None => "iraqi.gg",
};

// ---------------------------------------------------------------- persisted data

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub api: String,
    pub library: String,
    pub connections: u32,
    pub speed_limit_kbps: u64,
    /// Destroy the launcher window while a game runs to give the RAM back.
    pub close_on_launch: bool,
    pub auto_update: bool,
    /// GPU compositing for the launcher UI. Off by default: halves the WebView's memory.
    pub gpu_ui: bool,
    /// Settings format: 1 = parallel downloads raised from 8 to 16 (0.3.4).
    pub rev: u32,
}

impl Default for Settings {
    fn default() -> Self {
        let drive = engine::drives().first().map(|d| d.root.clone()).unwrap_or_else(|| "C:\\".into());
        Settings {
            api: DEFAULT_API.into(),
            library: format!("{drive}{BRAND_NAME}\\Games"),
            connections: 16,
            speed_limit_kbps: 0,
            close_on_launch: true,
            auto_update: true,
            gpu_ui: false,
            rev: 1,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct InstallRec {
    pub dir: String,
    pub title: String,
    /// Installed build (None while the first download is still in progress).
    pub build: Option<String>,
    pub version: Option<String>,
    pub size: u64,
    pub exe: String,
    pub args: String,
    pub installed_at: i64,
    /// Build being downloaded (resume target).
    pub pending: Option<String>,
    /// Paused by the player: never auto-resumed.
    #[serde(default)]
    pub paused: bool,
    /// Last "Verify files": when, and how many damaged pieces were re-downloaded.
    #[serde(default)]
    pub verified_at: i64,
    #[serde(default)]
    pub verify_repaired: u64,
    /// Installed runner build (in `<dir>/runner`), if the game ships one.
    #[serde(default)]
    pub runner_build: Option<String>,
    #[serde(default)]
    pub runner_version: Option<String>,
    #[serde(default)]
    pub runner_size: u64,
    /// "game" or "runner": which folder `exe` is in.
    #[serde(default)]
    pub launch_from: String,
    /// First-run app of the installed version, and the key of the last time it finished.
    #[serde(default)]
    pub first_run: Option<FirstRun>,
    #[serde(default)]
    pub first_run_done: Option<String>,
    #[serde(default)]
    pub launch_options: Vec<LaunchOption>,
    /// Per-PC files of the installed version (for playing offline).
    #[serde(default)]
    pub templates: Vec<TemplateFile>,
    /// Per-PC files this launcher wrote ("game:path" / "runner:path"), removed when they go away.
    #[serde(default)]
    pub template_files: Vec<String>,
}

/// A text file written into the game or runner folder with this PC's values filled in.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
pub struct TemplateFile {
    /// "game" or "runner".
    #[serde(default)]
    pub folder: String,
    pub path: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub crlf: bool,
}

/// Values a per-PC file can use. Keep the names in step with the dashboard.
fn fill_template(text: &str, game: &std::path::Path, runner: &std::path::Path, username: &str, pc: &str) -> String {
    let (g, r) = (game.display().to_string(), runner.display().to_string());
    [
        ("{gamePathForward}", g.replace('\\', "/")),
        ("{runnerPathForward}", r.replace('\\', "/")),
        ("{gamePath}", g.clone()),
        ("{runnerPath}", r.clone()),
        ("{game}", g),
        ("{runner}", r),
        ("{username}", username.to_string()),
        ("{pcName}", pc.to_string()),
    ]
    .iter()
    .fold(text.to_string(), |t, (k, v)| t.replace(k, v))
}

/// Write the game's per-PC files and remove the ones it no longer has. Returns what was written.
fn write_templates(rec: &InstallRec, list: &[TemplateFile], username: &str) -> Result<Vec<String>, String> {
    let game = PathBuf::from(&rec.dir);
    let runner = runner_dir(&game);
    let pc = sys::device_name();
    let mut written = Vec::new();
    for t in list {
        let base = if t.folder == "runner" {
            if rec.runner_build.is_none() {
                continue;
            }
            &runner
        } else {
            &game
        };
        let dest = iraqi_core::paths::join_safe(base, &t.path).map_err(|e| format!("{}: {e}", t.path))?;
        let mut text = fill_template(&t.content, &game, &runner, username, &pc).replace("\r\n", "\n");
        if t.crlf {
            text = text.replace('\n', "\r\n");
        }
        if std::fs::read(&dest).ok().as_deref() != Some(text.as_bytes()) {
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", t.path))?;
            }
            std::fs::write(&dest, text.as_bytes()).map_err(|e| format!("Couldn't write {}: {e}", t.path))?;
        }
        written.push(format!("{}:{}", if t.folder == "runner" { "runner" } else { "game" }, t.path));
    }
    // files from an earlier list: remove them, unless the game itself ships that file
    for old in &rec.template_files {
        if written.iter().any(|w| w.eq_ignore_ascii_case(old)) {
            continue;
        }
        let Some((folder, path)) = old.split_once(':') else { continue };
        let base = if folder == "runner" { &runner } else { &game };
        let shipped = engine::read_installed(base).is_some_and(|m| m.files.iter().any(|f| f.path.eq_ignore_ascii_case(path)));
        if !shipped {
            if let Ok(p) = iraqi_core::paths::join_safe(base, path) {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    Ok(written)
}

/// An extra launch button: its own app and arguments.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
pub struct LaunchOption {
    pub label: String,
    pub exe: String,
    #[serde(default)]
    pub args: String,
    #[serde(default)]
    pub from: String,
}

/// An app started once before the game (installs redistributables, sets things up).
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
pub struct FirstRun {
    pub exe: String,
    #[serde(default)]
    pub args: String,
    /// "game" or "runner".
    #[serde(default)]
    pub from: String,
    /// "install": once; "update": again after every update.
    #[serde(default)]
    pub when: String,
}

/// Identifies one first run; Play runs the app again when this changes.
fn first_run_key(f: &FirstRun, rec: &InstallRec) -> String {
    let mut h = blake3::Hasher::new();
    h.update(serde_json::to_string(f).unwrap_or_default().as_bytes());
    if f.when == "update" {
        h.update(format!("|{}|{}", rec.build.as_deref().unwrap_or(""), rec.runner_build.as_deref().unwrap_or("")).as_bytes());
    }
    h.finalize().to_hex()[..16].to_string()
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct CatalogBuild {
    pub id: String,
    pub version: String,
    pub notes: String,
    pub created: i64,
    pub size: u64,
    pub manifest: String,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct CatalogGame {
    pub slug: String,
    pub title: String,
    pub tagline: String,
    pub description: String,
    pub exe: String,
    pub args: String,
    pub cover: Option<String>,
    pub hero: Option<String>,
    pub logo: Option<String>,
    pub build: CatalogBuild,
    /// Second part (the app that runs the game), installed into `<dir>/runner`.
    #[serde(default)]
    pub runner: Option<CatalogBuild>,
    #[serde(default)]
    pub launch_from: String,
    /// Runners for one graphics card brand ("nvidia", "amd").
    #[serde(default)]
    pub runners: BTreeMap<String, CatalogBuild>,
    #[serde(default)]
    pub first_run: Option<FirstRun>,
    #[serde(default)]
    pub requirements: sys::Requirements,
    #[serde(default)]
    pub launch_options: Vec<LaunchOption>,
    #[serde(default)]
    pub developer: String,
    #[serde(default)]
    pub publisher: String,
    #[serde(default)]
    pub released: String,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub screenshots: Vec<String>,
    #[serde(default)]
    pub trailer: Option<String>,
    #[serde(default)]
    pub templates: Vec<TemplateFile>,
}

impl CatalogGame {
    /// Use the runner made for this PC's graphics card, if the game has one.
    fn pick_runner(&mut self) {
        if let Some(r) = self.runners.get(sys::info().brand()) {
            self.runner = Some(r.clone());
        }
    }
    /// Why this PC can't play the game.
    fn blocked(&self) -> Option<String> {
        sys::blocked(&self.requirements, sys::info())
    }
}

pub fn runner_dir(dir: &std::path::Path) -> PathBuf {
    dir.join("runner")
}

/// The install differs from the live catalog entry (game files or runner).
fn outdated(rec: &InstallRec, g: &CatalogGame) -> bool {
    rec.build.as_deref() != Some(g.build.id.as_str()) || rec.runner_build.as_deref() != g.runner.as_ref().map(|r| r.id.as_str())
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Catalog {
    pub cdn: String,
    pub games: Vec<CatalogGame>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Account {
    pub username: String,
}

/// What `/api/v1/catalog` returns for the signed-in player.
#[derive(Deserialize)]
struct CatalogResp {
    cdn: String,
    games: Vec<CatalogGame>,
    download_token: String,
    user: Account,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Debug)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Install,
    Update,
    Verify,
}

struct Current {
    slug: String,
    kind: Kind,
    cancel: Arc<AtomicBool>,
    stop: Mutex<Option<&'static str>>,
    progress: Arc<Progress>,
    /// Which part is being worked on: "game" or "runner".
    part: Mutex<&'static str>,
}

struct Inner {
    settings: Settings,
    installs: BTreeMap<String, InstallRec>,
    catalog: Catalog,
    online: bool,
    queue: VecDeque<(String, Kind)>,
    current: Option<Arc<Current>>,
    running: HashMap<String, u32>,
    /// Games whose first-run app is running (part of `running`).
    setup: HashSet<String>,
    errors: HashMap<String, String>,
    account: Option<Account>,
    /// Session token. Lives only in Rust (never sent to the WebView); on disk only via DPAPI.
    session: Option<String>,
    /// Shown on the sign-in screen, e.g. "your session ended".
    auth_notice: Option<String>,
    /// Launcher self-update: {version, notes, required, state: downloading|ready|error, error}
    self_update: Option<Value>,
}

pub struct Launcher {
    inner: Mutex<Inner>,
    http: reqwest::Client,
    limiter: Arc<Limiter>,
    /// Download token for manifests/chunks, shared with running downloads.
    dl_token: Arc<RwLock<String>>,
    cfg_dir: PathBuf,
    wake: tokio::sync::Notify,
    /// The window was closed to free RAM for a game; keep the app alive until it is back.
    hidden_for_game: AtomicBool,
    /// This launcher's version.
    version: String,
    /// A verified launcher update, downloaded and waiting to be installed.
    pending_update: tokio::sync::Mutex<Option<(tauri_plugin_updater::Update, Vec<u8>)>>,
    checking_update: AtomicBool,
}

type L<'a> = State<'a, Arc<Launcher>>;

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

impl Launcher {
    fn load<T: for<'de> Deserialize<'de> + Default>(&self, name: &str) -> T {
        std::fs::read(self.cfg_dir.join(name)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn save<T: Serialize>(&self, name: &str, v: &T) {
        let _ = std::fs::create_dir_all(&self.cfg_dir);
        let tmp = self.cfg_dir.join(format!("{name}.tmp"));
        if std::fs::write(&tmp, serde_json::to_vec_pretty(v).unwrap()).is_ok() {
            let _ = std::fs::rename(tmp, self.cfg_dir.join(name));
        }
    }
    fn save_installs(&self, i: &Inner) {
        self.save("installs.json", &i.installs);
    }

    fn snapshot(&self) -> Value {
        let i = self.inner.lock().unwrap();
        json!({
            "settings": i.settings,
            "installs": i.installs,
            "catalog": i.catalog,
            "online": i.online,
            "queue": i.queue.iter().map(|(s, k)| json!({"slug": s, "kind": k})).collect::<Vec<_>>(),
            "current": i.current.as_ref().map(|c| json!({"slug": c.slug, "kind": c.kind})),
            "running": i.running.keys().collect::<Vec<_>>(),
            "setup": i.setup,
            "system": sys::info(),
            "blocked": i.catalog.games.iter().filter_map(|g| Some((g.slug.clone(), g.blocked()?))).collect::<HashMap<_, _>>(),
            "errors": i.errors,
            "account": i.account,
            "auth_notice": i.auth_notice,
            "launcher": { "version": self.version, "update": i.self_update },
        })
    }

    fn emit_state(&self, app: &AppHandle) {
        let _ = app.emit("state", self.snapshot());
    }

    fn busy(&self) -> bool {
        let i = self.inner.lock().unwrap();
        i.current.is_some() || !i.queue.is_empty() || !i.running.is_empty() || self.hidden_for_game.load(Relaxed)
    }

    fn api(&self) -> (String, Option<String>) {
        let i = self.inner.lock().unwrap();
        (i.settings.api.trim_end_matches('/').to_string(), i.session.clone())
    }

    /// Forget the session: catalog, download token and the remembered sign-in. Installed games stay.
    fn sign_out_locally(&self, i: &mut Inner, notice: Option<&str>) {
        i.session = None;
        i.account = None;
        i.auth_notice = notice.map(str::to_string);
        i.catalog = Catalog::default();
        i.queue.clear();
        i.errors.clear();
        if let Some(c) = &i.current {
            c.cancel.store(true, Relaxed); // progress is kept; resumes after the next sign-in
        }
        self.dl_token.write().unwrap().clear();
        vault::clear(&self.cfg_dir);
        let _ = std::fs::remove_file(self.cfg_dir.join("catalog.json"));
    }

    async fn refresh_catalog(&self) -> Result<(), String> {
        let (api, session) = self.api();
        let Some(session) = session else { return Err("Sign in first".into()) };
        let res = async {
            let r = self.http.get(format!("{api}/api/v1/catalog")).bearer_auth(&session).timeout(Duration::from_secs(15)).send().await?;
            if r.status() == reqwest::StatusCode::UNAUTHORIZED {
                // the server says why (e.g. the account signed in from another place)
                let why = r.json::<Value>().await.ok().and_then(|v| v["error"].as_str().map(str::to_string));
                return Ok(Err(why));
            }
            Ok::<_, reqwest::Error>(Ok(r.error_for_status()?.json::<CatalogResp>().await?))
        }
        .await;
        let mut i = self.inner.lock().unwrap();
        if i.session.as_deref() != Some(session.as_str()) {
            return Err("Signed out".into()); // signed out or switched account meanwhile
        }
        match res {
            Ok(Err(why)) => {
                i.online = true;
                let why = why.filter(|w| w.contains("another place") || w.contains("disabled") || w.contains("another PC"));
                self.sign_out_locally(&mut i, Some(why.as_deref().unwrap_or("Your session ended. Sign in again to keep playing.")));
                Err("Signed out".into())
            }
            Ok(Ok(c)) => {
                *self.dl_token.write().unwrap() = c.download_token;
                let mut games = c.games;
                games.iter_mut().for_each(CatalogGame::pick_runner);
                i.catalog = Catalog { cdn: c.cdn, games };
                i.account = Some(c.user);
                i.online = true;
                // back online: unfinished downloads that failed (network, server) get retried
                let unfinished: Vec<String> = i.installs.iter().filter(|(_, r)| r.build.is_none() || r.pending.is_some()).map(|(s, _)| s.clone()).collect();
                i.errors.retain(|s, _| !unfinished.contains(s));
                self.save("catalog.json", &i.catalog);
                Ok(())
            }
            Err(e) => {
                i.online = false;
                Err(format!("Can't reach the {BRAND_NAME} servers ({e})"))
            }
        }
    }

    /// Queue updates for installed games whose live build changed, and resume unfinished downloads.
    fn queue_auto_work(&self) {
        let mut i = self.inner.lock().unwrap();
        if !i.settings.auto_update {
            return;
        }
        let mut add = Vec::new();
        for (slug, rec) in &i.installs {
            let Some(g) = i.catalog.games.iter().find(|g| &g.slug == slug) else { continue };
            let busy = i.queue.iter().any(|(s, _)| s == slug) || i.current.as_ref().is_some_and(|c| &c.slug == slug) || i.running.contains_key(slug);
            if busy || rec.paused || i.errors.contains_key(slug) || g.blocked().is_some() {
                continue;
            }
            if rec.build.is_none() {
                add.push((slug.clone(), Kind::Install));
            } else if outdated(rec, g) {
                add.push((slug.clone(), Kind::Update));
            }
        }
        if !add.is_empty() {
            i.queue.extend(add);
            self.wake.notify_one();
        }
    }
}

// ---------------------------------------------------------------- scheduler

async fn scheduler(app: AppHandle, l: Arc<Launcher>) {
    loop {
        let next = l.inner.lock().unwrap().queue.pop_front();
        match next {
            Some((slug, kind)) => run_task(&app, &l, slug, kind).await,
            None => l.wake.notified().await,
        }
    }
}

async fn run_task(app: &AppHandle, l: &Arc<Launcher>, slug: String, kind: Kind) {
    let prep = {
        let mut i = l.inner.lock().unwrap();
        let game = i.catalog.games.iter().find(|g| g.slug == slug).cloned();
        let rec = i.installs.get(&slug).cloned();
        let err = if i.running.contains_key(&slug) {
            Some("Close the game first".to_string())
        } else if rec.is_none() {
            None.or(Some("Game is not installed".into()))
        } else if kind != Kind::Verify && !i.online {
            Some("You're offline — the download will continue when the connection is back".into())
        } else if kind != Kind::Verify && game.is_none() {
            Some("Your account doesn't have access to this game".into())
        } else {
            None
        };
        if let Some(e) = err {
            i.errors.insert(slug.clone(), e);
            None
        } else {
            let cur = Arc::new(Current {
                slug: slug.clone(),
                kind,
                cancel: Arc::new(AtomicBool::new(false)),
                stop: Mutex::new(None),
                progress: Arc::new(Progress::default()),
                part: Mutex::new("game"),
            });
            i.current = Some(cur.clone());
            i.errors.remove(&slug);
            if let (Some(g), Some(r)) = (&game, i.installs.get_mut(&slug)) {
                if kind != Kind::Verify {
                    r.pending = Some(g.build.id.clone());
                    r.paused = false;
                }
            }
            l.save_installs(&i);
            let s = &i.settings;
            l.limiter.rate.store(s.speed_limit_kbps * 1024, Relaxed);
            Some((cur, game, rec.unwrap(), i.catalog.cdn.clone(), s.connections.clamp(1, 32) as usize))
        }
    };
    l.emit_state(app);
    let Some((cur, game, rec, cdn, connections)) = prep else { return };

    // progress ticker
    let ticker = {
        let (app, cur) = (app.clone(), cur.clone());
        tokio::spawn(async move {
            let (mut last, mut t, mut speed) = (0u64, Instant::now(), 0f64);
            loop {
                tokio::time::sleep(Duration::from_millis(400)).await;
                let p = &cur.progress;
                let done = p.dl_done.load(Relaxed);
                let dt = t.elapsed().as_secs_f64();
                let inst = done.saturating_sub(last) as f64 / dt;
                speed = if speed == 0.0 { inst } else { speed * 0.8 + inst * 0.2 };
                (last, t) = (done, Instant::now());
                let total = p.dl_total.load(Relaxed);
                let _ = app.emit(
                    "progress",
                    json!({
                        "slug": cur.slug, "kind": cur.kind, "phase": *p.phase.lock().unwrap(), "part": *cur.part.lock().unwrap(),
                        "dl_done": done, "dl_total": total,
                        "disk_done": p.disk_done.load(Relaxed), "disk_total": p.disk_total.load(Relaxed),
                        "speed": speed as u64,
                        "eta": if speed > 1.0 { ((total.saturating_sub(done)) as f64 / speed) as u64 } else { 0 },
                    }),
                );
            }
        })
    };

    let ctx = Arc::new(Ctx { http: l.http.clone(), cdn, token: l.dl_token.clone(), connections, limiter: l.limiter.clone(), cancel: cur.cancel.clone(), progress: cur.progress.clone() });
    let dir = PathBuf::from(&rec.dir);
    let result: Result<Option<String>, anyhow::Error> = match kind {
        Kind::Install | Kind::Update => {
            let g = game.clone().unwrap();
            let game_changed = rec.build.as_deref() != Some(g.build.id.as_str());
            install_parts(l, &ctx, &cur, &slug, &dir, &g).await.map(|_| {
                Some(match (kind, game_changed, &g.runner) {
                    (Kind::Install, ..) => format!("{} is ready to play", g.title),
                    (_, false, Some(r)) => format!("{}: runner updated to {}", g.title, r.version),
                    _ => format!("{} updated to {}", g.title, g.build.version),
                })
            })
        }
        Kind::Verify => async {
            let mut n = engine::verify(ctx.clone(), dir.clone()).await?;
            if rec.runner_build.is_some() {
                *cur.part.lock().unwrap() = "runner";
                reset_progress(&ctx.progress);
                n += engine::verify(ctx.clone(), runner_dir(&dir)).await?;
            }
            Ok(n)
        }
        .await
        .map(|n| {
            let mut i = l.inner.lock().unwrap();
            if let Some(r) = i.installs.get_mut(&slug) {
                r.verified_at = now();
                r.verify_repaired = n as u64;
            }
            l.save_installs(&i);
            Some(if n == 0 {
                format!("{}: all files are OK", rec.title)
            } else {
                format!("{}: found and repaired {n} damaged part{}", rec.title, if n == 1 { "" } else { "s" })
            })
        }),
    };
    ticker.abort();

    let denied = result.as_ref().err().is_some_and(engine::is_denied);
    let notice = {
        let mut i = l.inner.lock().unwrap();
        i.current = None;
        match result {
            Ok(msg) => msg,
            Err(e) if engine::is_cancelled(&e) => {
                if *cur.stop.lock().unwrap() == Some("pause") && kind != Kind::Verify {
                    if let Some(r) = i.installs.get_mut(&slug) {
                        r.paused = true;
                    }
                    l.save_installs(&i);
                }
                if *cur.stop.lock().unwrap() == Some("cancel") && kind != Kind::Verify {
                    engine::discard_partial(&dir);
                    engine::discard_partial(&runner_dir(&dir));
                    let remove = i.installs.get_mut(&slug).map(|r| {
                        r.pending = None;
                        r.build.is_none()
                    });
                    if remove == Some(true) {
                        i.installs.remove(&slug);
                    }
                    l.save_installs(&i);
                }
                None
            }
            Err(e) => {
                i.errors.insert(slug.clone(), format!("{e:#}"));
                None
            }
        }
    };
    if let Some(n) = notice {
        let _ = app.emit("notice", n);
    }
    l.emit_state(app);
    if denied {
        // find out why: session ended (-> sign-in screen) or the game was taken away
        let _ = l.refresh_catalog().await;
        l.emit_state(app);
    }
}

fn reset_progress(p: &Progress) {
    for a in [&p.dl_done, &p.dl_total, &p.disk_done, &p.disk_total] {
        a.store(0, Relaxed);
    }
}

/// Bring both parts of a game to the live builds: game files into `dir`, the runner into
/// `dir/runner`. Each part is recorded as soon as it finishes, so a failure halfway keeps
/// the finished part.
async fn install_parts(l: &Launcher, ctx: &Arc<Ctx>, cur: &Current, slug: &str, dir: &std::path::Path, g: &CatalogGame) -> anyhow::Result<()> {
    let rec = l.inner.lock().unwrap().installs.get(slug).cloned().unwrap_or_default();
    let update = |f: &dyn Fn(&mut InstallRec)| {
        let mut i = l.inner.lock().unwrap();
        if let Some(r) = i.installs.get_mut(slug) {
            f(r);
        }
        l.save_installs(&i);
    };
    if rec.build.as_deref() != Some(g.build.id.as_str()) {
        *cur.part.lock().unwrap() = "game";
        reset_progress(&ctx.progress);
        let r = engine::install(ctx.clone(), dir.to_path_buf(), &g.build.id, &g.build.manifest).await?;
        update(&|rec| {
            rec.build = Some(g.build.id.clone());
            rec.version = Some(g.build.version.clone());
            rec.size = r.manifest.total;
        });
    }
    let rdir = runner_dir(dir);
    match &g.runner {
        Some(rb) if rec.runner_build.as_deref() != Some(rb.id.as_str()) => {
            *cur.part.lock().unwrap() = "runner";
            reset_progress(&ctx.progress);
            let r = engine::install(ctx.clone(), rdir, &rb.id, &rb.manifest).await?;
            update(&|rec| {
                rec.runner_build = Some(rb.id.clone());
                rec.runner_version = Some(rb.version.clone());
                rec.runner_size = r.manifest.total;
            });
        }
        None if rec.runner_build.is_some() => {
            // the game no longer ships a runner
            tokio::task::spawn_blocking(move || engine::uninstall(&rdir)).await??;
            update(&|rec| {
                rec.runner_build = None;
                rec.runner_version = None;
                rec.runner_size = 0;
            });
        }
        _ => {}
    }
    // per-PC files right away, so tools started outside the launcher find them too
    let (rec2, user) = {
        let i = l.inner.lock().unwrap();
        (i.installs.get(slug).cloned(), i.account.as_ref().map(|a| a.username.clone()).unwrap_or_default())
    };
    if let Some(r) = rec2 {
        let mut r = r;
        r.runner_build = r.runner_build.or_else(|| g.runner.as_ref().map(|b| b.id.clone()));
        let written = write_templates(&r, &g.templates, &user).map_err(anyhow::Error::msg)?;
        update(&|rec| rec.template_files = written.clone());
    }
    update(&|rec| {
        rec.exe = g.exe.clone();
        rec.args = g.args.clone();
        rec.launch_from = g.launch_from.clone();
        rec.first_run = g.first_run.clone();
        rec.launch_options = g.launch_options.clone();
        rec.templates = g.templates.clone();
        rec.title = g.title.clone();
        rec.pending = None;
        if rec.installed_at == 0 {
            rec.installed_at = now();
        }
    });
    Ok(())
}

// ---------------------------------------------------------------- commands

#[tauri::command]
fn state(l: L) -> Value {
    l.snapshot()
}

#[tauri::command]
async fn refresh(app: AppHandle, l: L<'_>) -> Result<Value, String> {
    let r = l.refresh_catalog().await;
    l.queue_auto_work();
    l.emit_state(&app);
    r.map(|_| l.snapshot())
}

#[tauri::command]
fn install(app: AppHandle, l: L, slug: String, dir: String) -> Result<(), String> {
    let mut i = l.inner.lock().unwrap();
    let g = i.catalog.games.iter().find(|g| g.slug == slug).cloned().ok_or("Unknown game")?;
    if i.installs.get(&slug).is_some_and(|r| r.build.is_some()) {
        return Err("Already installed".into());
    }
    if let Some(why) = g.blocked() {
        return Err(why);
    }
    let dir = PathBuf::from(dir.trim());
    if !dir.is_absolute() {
        return Err("Choose a full folder path".into());
    }
    // Never install into a folder that already holds other files (uninstall would be ambiguous).
    if dir.exists() && std::fs::read_dir(&dir).map(|mut d| d.next().is_some()).unwrap_or(false) && !engine::has_partial(&dir) {
        return Err("That folder is not empty — pick an empty folder or a new one".into());
    }
    i.installs.insert(
        slug.clone(),
        InstallRec { dir: dir.display().to_string(), title: g.title.clone(), exe: g.exe.clone(), args: g.args.clone(), pending: Some(g.build.id.clone()), ..Default::default() },
    );
    i.errors.remove(&slug);
    if !i.queue.iter().any(|(s, _)| s == &slug) {
        i.queue.push_back((slug, Kind::Install));
    }
    l.save_installs(&i);
    drop(i);
    l.wake.notify_one();
    l.emit_state(&app);
    Ok(())
}

/// Queue an update / resume / verify for an installed (or partially installed) game.
#[tauri::command]
fn enqueue(app: AppHandle, l: L, slug: String, kind: String) -> Result<(), String> {
    let mut i = l.inner.lock().unwrap();
    let rec = i.installs.get(&slug).ok_or("Game is not installed")?;
    let kind = match kind.as_str() {
        "verify" if rec.build.is_some() => Kind::Verify,
        "verify" => return Err("Finish the download first".into()),
        _ if rec.build.is_none() => Kind::Install,
        _ => Kind::Update,
    };
    i.errors.remove(&slug);
    if !i.queue.iter().any(|(s, _)| s == &slug) && i.current.as_ref().map_or(true, |c| c.slug != slug) {
        i.queue.push_back((slug, kind));
    }
    drop(i);
    l.wake.notify_one();
    l.emit_state(&app);
    Ok(())
}

/// Stop the active task. `mode` = "pause" (keep progress) or "cancel" (throw it away).
#[tauri::command]
fn stop(app: AppHandle, l: L, slug: String, mode: String) -> Result<(), String> {
    let mut i = l.inner.lock().unwrap();
    let before = i.queue.len();
    i.queue.retain(|(s, _)| s != &slug);
    let was_queued = before != i.queue.len();
    if let Some(c) = i.current.as_ref().filter(|c| c.slug == slug) {
        *c.stop.lock().unwrap() = Some(if mode == "cancel" { "cancel" } else { "pause" });
        c.cancel.store(true, Relaxed);
    } else if mode == "cancel" {
        if let Some(r) = i.installs.get(&slug).cloned() {
            engine::discard_partial(&PathBuf::from(&r.dir));
            engine::discard_partial(&runner_dir(&PathBuf::from(&r.dir)));
            if r.build.is_none() {
                i.installs.remove(&slug);
            } else if let Some(r) = i.installs.get_mut(&slug) {
                r.pending = None;
            }
            l.save_installs(&i);
        }
    }
    if was_queued && mode != "cancel" {
        if let Some(r) = i.installs.get_mut(&slug) {
            r.paused = true;
        }
        l.save_installs(&i);
    }
    i.errors.remove(&slug);
    drop(i);
    l.emit_state(&app);
    Ok(())
}

#[tauri::command]
async fn uninstall(app: AppHandle, l: L<'_>, slug: String) -> Result<(), String> {
    let rec = {
        let i = l.inner.lock().unwrap();
        if i.running.contains_key(&slug) {
            return Err("Close the game first".into());
        }
        if i.current.as_ref().is_some_and(|c| c.slug == slug) || i.queue.iter().any(|(s, _)| s == &slug) {
            return Err("Stop the download first".into());
        }
        i.installs.get(&slug).cloned().ok_or("Game is not installed")?
    };
    let dir = PathBuf::from(&rec.dir);
    let gone = InstallRec { templates: vec![], ..rec.clone() };
    let _ = write_templates(&gone, &[], "");
    tokio::task::spawn_blocking(move || engine::uninstall(&runner_dir(&dir)).and_then(|_| engine::uninstall(&dir))).await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
    let mut i = l.inner.lock().unwrap();
    i.installs.remove(&slug);
    i.errors.remove(&slug);
    l.save_installs(&i);
    drop(i);
    l.emit_state(&app);
    Ok(())
}

fn split_args(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut q, mut any) = (Vec::new(), String::new(), false, false);
    for ch in s.chars() {
        match ch {
            '"' => {
                q = !q;
                any = true;
            }
            c if c.is_whitespace() && !q => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

struct Step {
    exe: PathBuf,
    args: Vec<String>,
}

#[tauri::command]
fn launch(app: AppHandle, l: L, slug: String, option: Option<usize>) -> Result<(), String> {
    let tpl: Option<(InstallRec, Vec<TemplateFile>, String)>;
    let (main, first, close, game_dir, rdir, title) = {
        let i = l.inner.lock().unwrap();
        if i.running.contains_key(&slug) {
            return Err("Already running".into());
        }
        if i.current.as_ref().is_some_and(|c| c.slug == slug) {
            return Err("Wait for the download to finish".into());
        }
        let rec = i.installs.get(&slug).filter(|r| r.build.is_some()).ok_or("Game is not installed")?;
        if i.account.is_none() {
            return Err("Sign in first".into());
        }
        // Offline play works with a remembered sign-in; online, the account must still own the game.
        if i.online && !i.catalog.games.iter().any(|g| g.slug == slug) {
            return Err("Your account doesn't have access to this game any more".into());
        }
        let live = i.catalog.games.iter().find(|g| g.slug == slug);
        if let Some(why) = live.and_then(|g| g.blocked()) {
            return Err(why);
        }
        // Launch options can change on the dashboard without a new build: prefer the live catalog.
        let (mut exe_rel, mut args, mut from, first_run, options) = match live {
            Some(g) if !g.exe.is_empty() || !g.launch_options.is_empty() => (g.exe.clone(), g.args.clone(), g.launch_from.clone(), g.first_run.clone(), g.launch_options.clone()),
            _ => (rec.exe.clone(), rec.args.clone(), rec.launch_from.clone(), rec.first_run.clone(), rec.launch_options.clone()),
        };
        // an extra launch button: same game, another app / arguments
        if let Some(n) = option {
            let o = options.get(n).ok_or("That launch option was removed — refresh the launcher")?;
            (exe_rel, args, from) = (o.exe.clone(), o.args.clone(), o.from.clone());
        }
        if exe_rel.is_empty() {
            return Err("This game has no app to start configured yet".into());
        }
        let game_dir = PathBuf::from(&rec.dir);
        let rdir = runner_dir(&game_dir);
        let (gs, rs) = (game_dir.display().to_string(), rdir.display().to_string());
        let step = |rel: &str, args: &str, from: &str| -> Result<Step, String> {
            let base = if from == "runner" {
                if rec.runner_build.is_none() {
                    return Err("The runner for this game isn't installed yet — update the game first".into());
                }
                &rdir
            } else {
                &game_dir
            };
            let exe = iraqi_core::paths::join_safe(base, rel).map_err(|e| e.to_string())?;
            if !exe.exists() {
                return Err("Game files are missing — run Verify files".into());
            }
            // {game} / {runner} in the arguments become the folders on this PC
            let args = split_args(args).into_iter().map(|a| a.replace("{game}", &gs).replace("{runner}", &rs)).collect();
            Ok(Step { exe, args })
        };
        let main = step(&exe_rel, &args, &from)?;
        // per-PC files: the live list (it changes without an update), else the installed one
        let templates = live.map(|g| g.templates.clone()).unwrap_or_else(|| rec.templates.clone());
        let user = i.account.as_ref().map(|a| a.username.clone()).unwrap_or_default();
        tpl = Some((rec.clone(), templates, user));
        let first = match first_run {
            Some(f) if rec.first_run_done.as_deref() != Some(first_run_key(&f, rec).as_str()) => Some((step(&f.exe, &f.args, &f.from)?, first_run_key(&f, rec))),
            _ => None,
        };
        (main, first, i.settings.close_on_launch, game_dir.clone(), rdir.clone(), rec.title.clone())
    };
    if let Some((rec, list, user)) = tpl {
        let written = write_templates(&rec, &list, &user)?;
        let mut i = l.inner.lock().unwrap();
        if let Some(r) = i.installs.get_mut(&slug) {
            if r.template_files != written {
                r.template_files = written;
                l.save_installs(&i);
            }
        }
    }
    let env = [("IRAQI_GAME_DIR", game_dir.as_path()), ("IRAQI_RUNNER_DIR", rdir.as_path())];
    let start = |s: &Step| sys::spawn(&s.exe, &s.args, s.exe.parent().unwrap(), &env);
    let l = l.inner().clone();
    match first {
        None => {
            let p = start(&main).map_err(|e| format!("Couldn't start the game: {e}"))?;
            started(&app, &l, &slug, p, close);
        }
        Some((setup, key)) => {
            let p = start(&setup).map_err(|e| format!("Couldn't start the first-time setup: {e}"))?;
            {
                let mut i = l.inner.lock().unwrap();
                i.running.insert(slug.clone(), p.id());
                i.setup.insert(slug.clone());
            }
            l.emit_state(&app);
            let (app, gd, rd) = (app.clone(), game_dir.clone(), rdir.clone());
            std::thread::spawn(move || {
                let code = p.wait();
                let fail = |msg: String| {
                    let mut i = l.inner.lock().unwrap();
                    i.running.remove(&slug);
                    i.setup.remove(&slug);
                    drop(i);
                    let _ = app.emit("notice", msg);
                    l.emit_state(&app);
                };
                if !sys::setup_succeeded(code) {
                    let c = code.map_or("unknown".to_string(), |c| c.to_string());
                    return fail(format!("{title}: first-time setup didn't finish (exit code {c}). Press Play to try again."));
                }
                {
                    let mut i = l.inner.lock().unwrap();
                    if let Some(r) = i.installs.get_mut(&slug) {
                        r.first_run_done = Some(key);
                    }
                    i.setup.remove(&slug);
                    l.save_installs(&i);
                }
                let env = [("IRAQI_GAME_DIR", gd.as_path()), ("IRAQI_RUNNER_DIR", rd.as_path())];
                match sys::spawn(&main.exe, &main.args, main.exe.parent().unwrap(), &env) {
                    Ok(p) => started(&app, &l, &slug, p, close),
                    Err(e) => fail(format!("{title}: couldn't start the game: {e}")),
                }
            });
        }
    }
    Ok(())
}

/// Track a started game until it exits. With `close`, the launcher window is destroyed to give
/// its RAM to the game and comes back when the game exits.
fn started(app: &AppHandle, l: &Arc<Launcher>, slug: &str, p: sys::Proc, close: bool) {
    l.inner.lock().unwrap().running.insert(slug.to_string(), p.id());
    l.emit_state(app);
    if close {
        l.hidden_for_game.store(true, Relaxed);
        let app2 = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(w) = app2.get_webview_window("main") {
                let _ = w.destroy();
            }
        });
    }
    let (app2, l2, slug) = (app.clone(), l.clone(), slug.to_string());
    std::thread::spawn(move || {
        p.wait();
        l2.inner.lock().unwrap().running.remove(&slug);
        l2.emit_state(&app2);
        if l2.hidden_for_game.load(Relaxed) {
            // the old window may still be tearing down if the game exited very quickly
            for _ in 0..60 {
                if app2.get_webview_window("main").is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let (app3, l3) = (app2.clone(), l2.clone());
            let _ = app2.run_on_main_thread(move || {
                let _ = show_window(&app3);
                l3.hidden_for_game.store(false, Relaxed);
            });
        }
    });
}

/// Change the download speed limit at once (KB/s, 0 = unlimited), also during a download.
#[tauri::command]
fn set_speed_limit(app: AppHandle, l: L, kbps: u64) -> Result<(), String> {
    let mut i = l.inner.lock().unwrap();
    i.settings.speed_limit_kbps = kbps.min(10 << 20);
    l.limiter.rate.store(i.settings.speed_limit_kbps * 1024, Relaxed);
    l.save("settings.json", &i.settings);
    drop(i);
    l.emit_state(&app);
    Ok(())
}

#[tauri::command]
fn save_settings(app: AppHandle, l: L, settings: Settings) -> Result<(), String> {
    let mut i = l.inner.lock().unwrap();
    let api_changed = i.settings.api.trim_end_matches('/') != settings.api.trim_end_matches('/');
    if api_changed && !settings.api.is_empty() {
        secure_api(&settings.api)?;
    }
    i.settings = settings;
    if api_changed && i.account.is_some() {
        l.sign_out_locally(&mut i, Some("Server changed. Sign in again."));
    }
    i.settings.connections = i.settings.connections.clamp(1, 32);
    l.limiter.rate.store(i.settings.speed_limit_kbps * 1024, Relaxed);
    l.save("settings.json", &i.settings);
    drop(i);
    l.emit_state(&app);
    if api_changed {
        let (app, l) = (app.clone(), l.inner().clone());
        tauri::async_runtime::spawn(async move {
            let _ = l.refresh_catalog().await;
            l.emit_state(&app);
        });
    }
    Ok(())
}

/// Credentials only travel over HTTPS (plain HTTP is allowed for a server on this PC).
fn secure_api(api: &str) -> Result<(), String> {
    let lower = api.trim().to_ascii_lowercase();
    if lower.starts_with("https://") {
        return Ok(());
    }
    if let Some(rest) = lower.strip_prefix("http://") {
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        let host = host.rsplit_once(':').map(|(h, _)| h).unwrap_or(host);
        if matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
            return Ok(());
        }
    }
    Err("The server address must start with https://".into())
}

async fn post_json(l: &Launcher, path: &str, session: Option<&str>, body: Value) -> Result<Value, String> {
    let (api, _) = l.api();
    secure_api(&api)?;
    let mut rb = l.http.post(format!("{api}{path}")).json(&body).timeout(Duration::from_secs(20));
    if let Some(t) = session {
        rb = rb.bearer_auth(t);
    }
    let r = rb.send().await.map_err(|_| format!("Can't reach the {BRAND_NAME} servers. Check your connection and try again."))?;
    let status = r.status();
    let v: Value = r.json().await.unwrap_or(Value::Null);
    if status.is_success() {
        Ok(v)
    } else {
        Err(v["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("The server answered {status}")))
    }
}

#[tauri::command]
async fn login(app: AppHandle, l: L<'_>, username: String, password: String, remember: bool) -> Result<(), String> {
    if username.trim().is_empty() || password.is_empty() {
        return Err("Enter your username and password".into());
    }
    let v = post_json(&l, "/api/v1/auth/login", None, json!({"username": username.trim(), "password": password, "remember": remember, "device_name": sys::device_name()})).await?;
    let token = v["token"].as_str().ok_or("Unexpected answer from the server")?.to_string();
    let username = v["user"]["username"].as_str().unwrap_or(username.trim()).to_string();
    let api = {
        let mut i = l.inner.lock().unwrap();
        i.session = Some(token.clone());
        i.account = Some(Account { username: username.clone() });
        i.auth_notice = None;
        i.errors.clear();
        i.settings.api.trim_end_matches('/').to_string()
    };
    if remember {
        vault::store(&l.cfg_dir, &vault::Saved { api, username, token });
    } else {
        vault::clear(&l.cfg_dir);
    }
    let _ = l.refresh_catalog().await;
    l.queue_auto_work();
    l.emit_state(&app);
    Ok(())
}

#[tauri::command]
async fn logout(app: AppHandle, l: L<'_>) -> Result<(), String> {
    let (_, session) = l.api();
    if let Some(t) = session {
        let _ = post_json(&l, "/api/v1/auth/logout", Some(&t), json!({})).await; // best effort
    }
    {
        let mut i = l.inner.lock().unwrap();
        l.sign_out_locally(&mut i, None);
    }
    l.emit_state(&app);
    Ok(())
}

#[tauri::command]
async fn change_password(l: L<'_>, current: String, new: String) -> Result<(), String> {
    let (_, session) = l.api();
    let session = session.ok_or("Sign in first")?;
    if new.chars().count() < 8 {
        return Err("The new password needs at least 8 characters".into());
    }
    post_json(&l, "/api/v1/auth/password", Some(&session), json!({"current": current, "new": new})).await.map(|_| ())
}

// ---------------------------------------------------------------- launcher self-update

fn set_self_update(app: &AppHandle, l: &Launcher, v: Option<Value>) {
    l.inner.lock().unwrap().self_update = v;
    l.emit_state(app);
}

/// Ask the server for a newer launcher; download and verify it in the background.
/// Returns whether an update is ready to install.
async fn check_self_update(app: &AppHandle, l: &Arc<Launcher>) -> Result<bool, String> {
    if cfg!(debug_assertions) {
        return Ok(false); // dev builds are not installed, nothing to update
    }
    if l.checking_update.swap(true, Relaxed) {
        return Ok(false);
    }
    let r = check_self_update_inner(app, l).await;
    l.checking_update.store(false, Relaxed);
    if let Err(e) = &r {
        eprintln!("launcher update check failed: {e}");
    }
    r
}

async fn check_self_update_inner(app: &AppHandle, l: &Arc<Launcher>) -> Result<bool, String> {
    use tauri_plugin_updater::UpdaterExt;
    let es = |e: tauri_plugin_updater::Error| e.to_string();
    let (api, _) = l.api();
    let url: tauri::Url = format!("{api}/api/v1/launcher/update/{}?brand={BRAND}", l.version).parse().map_err(|e: <tauri::Url as std::str::FromStr>::Err| e.to_string())?;
    let updater = app.updater_builder().endpoints(vec![url]).map_err(es)?.timeout(Duration::from_secs(60)).build().map_err(es)?;
    let Some(u) = updater.check().await.map_err(es)? else {
        *l.pending_update.lock().await = None;
        set_self_update(app, l, None);
        return Ok(false);
    };
    let required = u.raw_json["required"].as_bool().unwrap_or(false);
    let info = |state: &str, err: Option<String>| Some(json!({"version": u.version, "notes": u.body, "required": required, "state": state, "error": err}));
    if l.pending_update.lock().await.as_ref().is_some_and(|(p, _)| p.version == u.version) {
        set_self_update(app, l, info("ready", None));
    } else {
        set_self_update(app, l, info("downloading", None));
        // `download` checks the signature against the key built into this launcher
        match u.download(|_, _| {}, || {}).await {
            Ok(bytes) => {
                set_self_update(app, l, info("ready", None));
                *l.pending_update.lock().await = Some((u, bytes));
            }
            Err(e) => {
                set_self_update(app, l, info("error", Some(e.to_string())));
                return Err(e.to_string());
            }
        }
    }
    if required {
        // required update: install as soon as no game is running
        let (app, l) = (app.clone(), l.clone());
        tauri::async_runtime::spawn(async move {
            loop {
                if l.inner.lock().unwrap().running.is_empty() && !l.hidden_for_game.load(Relaxed) {
                    let _ = do_install_update(&l).await;
                    return;
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
                let _ = &app;
            }
        });
    }
    Ok(true)
}

/// Runs the signed installer and exits; the installer starts the new launcher when done.
/// An interrupted game download resumes on the next start.
async fn do_install_update(l: &Launcher) -> Result<(), String> {
    let guard = l.pending_update.lock().await;
    let (u, bytes) = guard.as_ref().ok_or("No launcher update has been downloaded")?;
    {
        let i = l.inner.lock().unwrap();
        l.save_installs(&i);
    }
    u.install(bytes).map_err(|e| e.to_string())
}

#[tauri::command]
async fn check_launcher_update(app: AppHandle, l: L<'_>) -> Result<bool, String> {
    if cfg!(debug_assertions) {
        return Err("Updates only work in the installed launcher".into());
    }
    check_self_update(&app, l.inner()).await
}

#[tauri::command]
async fn install_launcher_update(l: L<'_>) -> Result<(), String> {
    if !l.inner.lock().unwrap().running.is_empty() {
        return Err("Close the game first".into());
    }
    do_install_update(&l).await
}

#[tauri::command]
fn disk_info(path: String) -> Value {
    json!({ "free": engine::free_space(&PathBuf::from(path)), "drives": engine::drives() })
}

#[tauri::command]
fn open_dir(l: L, slug: String) -> Result<(), String> {
    let dir = l.inner.lock().unwrap().installs.get(&slug).map(|r| r.dir.clone()).ok_or("Not installed")?;
    std::process::Command::new(if cfg!(windows) { "explorer" } else { "xdg-open" }).arg(dir).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

// ---------------------------------------------------------------- window / app

fn show_window(app: &AppHandle) -> tauri::Result<()> {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    let gpu = app.try_state::<Arc<Launcher>>().map(|l| l.inner.lock().unwrap().settings.gpu_ui).unwrap_or(false);
    // Tauri's own defaults, plus software compositing unless the player opted into GPU rendering.
    let mut args = String::from("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection");
    if !gpu {
        args.push_str(" --disable-gpu");
    }
    WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .additional_browser_args(&args)
        .title(BRAND_NAME)
        .inner_size(1280.0, 800.0)
        .min_inner_size(980.0, 620.0)
        .decorations(false)
        .background_color(tauri::window::Color(10, 10, 10, 255))
        .center()
        .build()?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            let _ = show_window(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            state, refresh, install, enqueue, stop, uninstall, launch, save_settings, set_speed_limit, disk_info, open_dir, login, logout, change_password,
            check_launcher_update, install_launcher_update
        ])
        .setup(|app| {
            let cfg_dir = app.path().app_config_dir()?;
            let l = Arc::new(Launcher {
                inner: Mutex::new(Inner {
                    settings: Settings::default(),
                    installs: BTreeMap::new(),
                    catalog: Catalog::default(),
                    online: false,
                    queue: VecDeque::new(),
                    current: None,
                    running: HashMap::new(),
                    setup: HashSet::new(),
                    errors: HashMap::new(),
                    account: None,
                    session: None,
                    auth_notice: None,
                    self_update: None,
                }),
                http: reqwest::Client::builder()
                    .user_agent(concat!("iraqi.gg-launcher/", env!("CARGO_PKG_VERSION")))
                    // every request says which PC it comes from: accounts are locked to one PC
                    .default_headers(reqwest::header::HeaderMap::from_iter([(
                        reqwest::header::HeaderName::from_static("x-device"),
                        reqwest::header::HeaderValue::from_static(sys::device_id()),
                    )]))
                    .connect_timeout(Duration::from_secs(10))
                    .read_timeout(Duration::from_secs(60))
                    .tcp_keepalive(Duration::from_secs(20))
                    // one TCP connection per download instead of HTTP/2's single shared one:
                    // on a lossy line one stalled connection then only holds up one chunk, not all of them
                    .http1_only()
                    .pool_max_idle_per_host(32)
                    .build()?,
                limiter: Arc::new(Limiter::new(0)),
                dl_token: Arc::new(RwLock::new(String::new())),
                cfg_dir,
                wake: tokio::sync::Notify::new(),
                hidden_for_game: AtomicBool::new(false),
                version: app.package_info().version.to_string(),
                pending_update: tokio::sync::Mutex::new(None),
                checking_update: AtomicBool::new(false),
            });
            {
                let mut i = l.inner.lock().unwrap();
                i.settings = l.load("settings.json");
                if i.settings.rev < 1 {
                    // the old default of 8 parallel downloads stalled on patchy lines
                    if i.settings.connections == 8 {
                        i.settings.connections = 16;
                    }
                    i.settings.rev = 1;
                }
                if i.settings.api.is_empty() {
                    i.settings = Settings::default();
                }
                i.installs = l.load("installs.json");
                // remembered sign-in (only valid for the server it was made on)
                let api = i.settings.api.trim_end_matches('/').to_string();
                if let Some(s) = vault::load(&l.cfg_dir).filter(|s| s.api == api) {
                    i.session = Some(s.token);
                    i.account = Some(Account { username: s.username });
                    i.catalog = l.load("catalog.json"); // for offline play until the first refresh
                } else {
                    vault::clear(&l.cfg_dir);
                    let _ = std::fs::remove_file(l.cfg_dir.join("catalog.json"));
                }
                // drop records whose folder vanished (deleted by hand)
                i.installs.retain(|_, r| PathBuf::from(&r.dir).exists() || r.build.is_none());
            }
            app.manage(l.clone());

            let open = MenuItem::with_id(app, "open", format!("Open {BRAND_NAME}"), true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &quit])?;
            TrayIconBuilder::with_id("tray")
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip(BRAND_NAME)
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| match e.id.as_ref() {
                    "open" => {
                        let _ = show_window(app);
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, e| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                        let _ = show_window(tray.app_handle());
                    }
                })
                .build(app)?;

            show_window(app.handle())?;

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(scheduler(handle.clone(), l.clone()));
            tauri::async_runtime::spawn(async move {
                let mut next_update_check = Instant::now();
                loop {
                    let _ = l.refresh_catalog().await;
                    l.queue_auto_work();
                    l.emit_state(&handle);
                    // launcher updates: at start, then every 3 hours (signed in or not)
                    if Instant::now() >= next_update_check {
                        if check_self_update(&handle, &l).await.is_ok() {
                            next_update_check = Instant::now() + Duration::from_secs(3 * 3600);
                        }
                    }
                    let wait = if l.inner.lock().unwrap().online { 600 } else { 60 };
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to start iraqi.gg");

    app.run(|app, ev| {
        if let RunEvent::ExitRequested { code: None, api, .. } = ev {
            // Last window closed: stay in the tray while downloading or a game is running.
            if app.state::<Arc<Launcher>>().busy() {
                api.prevent_exit();
            }
        }
    });
}

#[cfg(test)]
mod template_tests {
    use super::*;

    #[test]
    fn fills_in_values_and_writes_files() {
        let dir = std::env::temp_dir().join(format!("iraqi-tpl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let game = dir.join("Neon Run");
        let runner = runner_dir(&game);
        let filled = fill_template("a={gamePath}|b={gamePathForward}|c={runnerPath}|d={username}|e={game}", &game, &runner, "racer", "PC1");
        let g = game.display().to_string();
        assert_eq!(filled, format!("a={g}|b={}|c={}|d=racer|e={g}", g.replace('\\', "/"), runner.display()));

        let rec = InstallRec { dir: g.clone(), runner_build: None, ..Default::default() };
        let list = vec![
            TemplateFile { folder: "game".into(), path: "cfg/launch.ini".into(), content: "path={gamePath}\nuser={username}\n".into(), crlf: true },
            TemplateFile { folder: "runner".into(), path: "r.ini".into(), content: "x".into(), crlf: false },
        ];
        let written = write_templates(&rec, &list, "racer").unwrap();
        assert_eq!(written, vec!["game:cfg/launch.ini"]); // no runner installed: runner file skipped
        let text = std::fs::read_to_string(game.join("cfg/launch.ini")).unwrap();
        assert_eq!(text, format!("path={g}\r\nuser=racer\r\n"));
        // a path leaving the game folder is refused
        let bad = vec![TemplateFile { folder: "game".into(), path: "../evil.txt".into(), content: "x".into(), crlf: false }];
        assert!(write_templates(&rec, &bad, "racer").is_err());
        // removed from the list: the file goes away
        let rec2 = InstallRec { template_files: written, ..rec };
        assert!(write_templates(&rec2, &[], "racer").unwrap().is_empty());
        assert!(!game.join("cfg/launch.ini").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
