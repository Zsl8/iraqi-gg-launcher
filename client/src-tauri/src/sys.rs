//! This PC: graphics cards and memory (for runner choice and game requirements), and
//! starting apps, including ones that ask for administrator rights (installers).

use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::OnceLock;

#[derive(Serialize, Clone, Debug)]
pub struct Gpu {
    pub name: String,
    /// "nvidia", "amd", "intel" or "other".
    pub brand: &'static str,
    pub vram_mb: u64,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct SysInfo {
    pub gpus: Vec<Gpu>,
    /// The card games run on: the one with the most video memory.
    pub gpu: Option<Gpu>,
    pub ram_mb: u64,
}

impl SysInfo {
    pub fn brand(&self) -> &'static str {
        self.gpu.as_ref().map(|g| g.brand).unwrap_or("other")
    }
}

/// What a game needs from the PC (from the catalog).
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Requirements {
    /// Brands that may play; empty = any.
    pub gpus: Vec<String>,
    pub min_vram_mb: u64,
    pub min_ram_mb: u64,
    pub message: String,
}

pub fn brand_of(vendor: u32) -> &'static str {
    match vendor {
        0x10DE => "nvidia",
        0x1002 | 0x1022 => "amd",
        0x8086 => "intel",
        _ => "other",
    }
}

pub fn brand_name(b: &str) -> &'static str {
    match b {
        "nvidia" => "NVIDIA",
        "amd" => "AMD",
        "intel" => "Intel",
        _ => "other",
    }
}

fn gb(mb: u64) -> String {
    let g = mb as f64 / 1024.0;
    if g >= 10.0 || g.fract() < 0.05 {
        format!("{:.0} GB", g.round())
    } else {
        format!("{g:.1} GB")
    }
}

/// Why this PC can't play the game, or None if it can.
pub fn blocked(req: &Requirements, sys: &SysInfo) -> Option<String> {
    let card = sys.gpu.as_ref().map(|g| g.name.as_str()).unwrap_or("an unknown graphics card");
    let mut why = None;
    if !req.gpus.is_empty() && !req.gpus.iter().any(|b| b == sys.brand()) {
        let names: Vec<&str> = req.gpus.iter().filter(|b| *b != "other").map(|b| brand_name(b)).collect();
        let need = match names.len() {
            0 => "a different graphics card".to_string(),
            1 => format!("an {} graphics card", names[0]),
            _ => format!("an {} or {} graphics card", names[..names.len() - 1].join(", "), names[names.len() - 1]),
        };
        why = Some(format!("This game needs {need}. This PC has {card}."));
    }
    // small allowance: Windows reports a little less memory than the size on the box
    let short = |have: u64, need: u64| need > 0 && (have as f64) < need as f64 * 0.9;
    if why.is_none() && short(sys.gpu.as_ref().map_or(0, |g| g.vram_mb), req.min_vram_mb) {
        why = Some(format!(
            "This game needs a graphics card with {} of video memory. {card} has {}.",
            gb(req.min_vram_mb),
            gb(sys.gpu.as_ref().map_or(0, |g| g.vram_mb))
        ));
    }
    if why.is_none() && short(sys.ram_mb, req.min_ram_mb) {
        why = Some(format!("This game needs {} of memory (RAM). This PC has {}.", gb(req.min_ram_mb), gb(sys.ram_mb)));
    }
    why.map(|w| if req.message.trim().is_empty() { w } else { format!("{w} {}", req.message.trim()) })
}

pub fn info() -> &'static SysInfo {
    static INFO: OnceLock<SysInfo> = OnceLock::new();
    INFO.get_or_init(detect)
}

#[cfg(windows)]
fn detect() -> SysInfo {
    let mut gpus = Vec::new();
    unsafe {
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
        if let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut i = 0;
            while let Ok(a) = f.EnumAdapters1(i) {
                i += 1;
                let Ok(d) = a.GetDesc1() else { continue };
                // skip "Microsoft Basic Render Driver" and other software adapters
                if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 || d.VendorId == 0x1414 {
                    continue;
                }
                let n = d.Description.iter().position(|c| *c == 0).unwrap_or(d.Description.len());
                gpus.push(Gpu {
                    name: String::from_utf16_lossy(&d.Description[..n]).trim().to_string(),
                    brand: brand_of(d.VendorId),
                    vram_mb: d.DedicatedVideoMemory as u64 / (1024 * 1024),
                });
            }
        }
    }
    let ram_mb = unsafe {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut m) != 0 {
            m.ullTotalPhys / (1024 * 1024)
        } else {
            0
        }
    };
    let gpu = gpus.iter().max_by_key(|g| g.vram_mb).cloned();
    SysInfo { gpus, gpu, ram_mb }
}

#[cfg(not(windows))]
fn detect() -> SysInfo {
    SysInfo::default()
}

// ---------------------------------------------------------------- starting apps

/// A started app: a normal child, or one started through UAC (asks for admin rights).
pub enum Proc {
    Child(std::process::Child),
    #[cfg(windows)]
    Elevated(Handle),
}

#[cfg(windows)]
pub struct Handle(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
unsafe impl Send for Handle {}

impl Proc {
    pub fn id(&self) -> u32 {
        match self {
            Proc::Child(c) => c.id(),
            #[cfg(windows)]
            Proc::Elevated(h) => unsafe { windows_sys::Win32::System::Threading::GetProcessId(h.0) },
        }
    }
    /// Wait for the app to exit; its exit code if known.
    pub fn wait(self) -> Option<i32> {
        match self {
            Proc::Child(mut c) => c.wait().ok().and_then(|s| s.code()),
            #[cfg(windows)]
            Proc::Elevated(h) => unsafe {
                use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
                WaitForSingleObject(h.0, INFINITE);
                let mut code = 0u32;
                let ok = GetExitCodeProcess(h.0, &mut code) != 0;
                windows_sys::Win32::Foundation::CloseHandle(h.0);
                ok.then_some(code as i32)
            },
        }
    }
}

/// Exit codes installers use for "done" (0, reboot needed, a newer version is already installed).
pub fn setup_succeeded(code: Option<i32>) -> bool {
    matches!(code, Some(0 | 1638 | 1641 | 3010))
}

/// Start `exe`. If Windows says it needs administrator rights, start it through UAC instead.
pub fn spawn(exe: &Path, args: &[String], cwd: &Path, env: &[(&str, &Path)]) -> std::io::Result<Proc> {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args).current_dir(cwd);
    for (k, v) in env {
        cmd.env(k, v);
    }
    match cmd.spawn() {
        Ok(c) => Ok(Proc::Child(c)),
        #[cfg(windows)]
        Err(e) if e.raw_os_error() == Some(740) => spawn_elevated(exe, args, cwd),
        Err(e) => Err(e),
    }
}

#[cfg(windows)]
fn quote_arg(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"']) {
        return a.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            c => {
                out.push_str(&"\\".repeat(slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

#[cfg(windows)]
fn spawn_elevated(exe: &Path, args: &[String], cwd: &Path) -> std::io::Result<Proc> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SHELLEXECUTEINFOW};
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let verb: Vec<u16> = "runas\0".encode_utf16().collect();
    let file = wide(exe.as_os_str());
    let params = wide(std::ffi::OsStr::new(&args.iter().map(|a| quote_arg(a)).collect::<Vec<_>>().join(" ")));
    let dir = wide(cwd.as_os_str());
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = 0x40 | 0x100; // SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.lpDirectory = dir.as_ptr();
        info.nShow = 1; // SW_SHOWNORMAL
        if ShellExecuteExW(&mut info) == 0 {
            let e = std::io::Error::last_os_error();
            // 1223: the player said No on the UAC prompt
            return Err(if e.raw_os_error() == Some(1223) { std::io::Error::other("administrator permission was declined") } else { e });
        }
        if info.hProcess.is_null() {
            return Err(std::io::Error::other("Windows didn't return the started app"));
        }
        Ok(Proc::Elevated(Handle(info.hProcess)))
    }
}

// ---------------------------------------------------------------- device id

/// This PC's id, sent with every request: accounts are locked to the first PC that signs in.
/// Made from the motherboard's SMBIOS UUID + board maker/model/serial, which stay the same when
/// Windows is reinstalled and can't be changed from Windows. Only a hash leaves the PC.
/// Falls back to Windows' MachineGuid on boards without real ids (some VMs, cheap boards).
pub fn device_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        let mut h = blake3::Hasher::new();
        h.update(b"iraqi.gg device v1");
        let (uuid, board) = firmware_ids();
        let mut solid = false;
        if let Some(u) = uuid.filter(|u| real_uuid(u)) {
            h.update(b"|uuid|").update(&u);
            solid = true;
        }
        for s in board.iter().filter(|s| real_text(s)) {
            h.update(b"|board|").update(s.as_bytes());
            solid = true;
        }
        if !solid {
            h.update(b"|machine|").update(machine_guid().unwrap_or_default().as_bytes());
        }
        h.finalize().to_hex().to_string()
    })
}

/// Computer name shown to admins ("DESKTOP-4F2K"), so they can tell which PC an account is on.
pub fn device_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_default().chars().filter(|c| !c.is_control()).take(64).collect()
}

fn real_uuid(u: &[u8; 16]) -> bool {
    // all-zero / all-FF / the well-known placeholder some boards ship with
    const PLACEHOLDER: [u8; 16] = [0x03, 0x00, 0x02, 0x00, 0x04, 0x00, 0x05, 0x00, 0x00, 0x06, 0x00, 0x07, 0x00, 0x08, 0x00, 0x09];
    !u.iter().all(|b| *b == 0) && !u.iter().all(|b| *b == 0xFF) && *u != PLACEHOLDER
}

fn real_text(s: &str) -> bool {
    let t = s.trim().to_ascii_lowercase();
    !(t.is_empty()
        || t.chars().all(|c| c == '0' || c == ' ' || c == '.')
        || ["default string", "to be filled by o.e.m.", "to be filled by oem", "none", "not applicable", "n/a", "system serial number", "base board serial number", "123456789", "oem", "o.e.m."].contains(&t.as_str()))
}

/// SMBIOS: (type 1 system UUID, [type 2 board maker, model, serial]).
fn firmware_ids() -> (Option<[u8; 16]>, Vec<String>) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::GetSystemFirmwareTable;
        let rsmb = u32::from_be_bytes(*b"RSMB");
        let n = unsafe { GetSystemFirmwareTable(rsmb, 0, std::ptr::null_mut(), 0) };
        if n > 8 {
            let mut buf = vec![0u8; n as usize];
            let got = unsafe { GetSystemFirmwareTable(rsmb, 0, buf.as_mut_ptr().cast(), n) };
            if got == n {
                return parse_smbios(&buf[8..]);
            }
        }
    }
    (None, Vec::new())
}

fn parse_smbios(t: &[u8]) -> (Option<[u8; 16]>, Vec<String>) {
    let (mut uuid, mut board) = (None, Vec::new());
    let mut i = 0;
    while i + 4 <= t.len() {
        let (typ, len) = (t[i], t[i + 1] as usize);
        if len < 4 || i + len > t.len() {
            break;
        }
        let f = &t[i..i + len];
        // strings follow the formatted part, each NUL-terminated, the set ends with an extra NUL
        let mut j = i + len;
        let mut strings = Vec::new();
        while j < t.len() {
            let end = t[j..].iter().position(|b| *b == 0).map(|p| j + p).unwrap_or(t.len());
            if end == j {
                j += 1;
                break;
            }
            strings.push(String::from_utf8_lossy(&t[j..end]).trim().to_string());
            j = end + 1;
        }
        if strings.is_empty() {
            j += 1; // structure with no strings ends with two NULs
        }
        let s = |idx: u8| if idx == 0 { String::new() } else { strings.get(idx as usize - 1).cloned().unwrap_or_default() };
        match typ {
            1 if len >= 0x18 && uuid.is_none() => uuid = Some(f[8..24].try_into().unwrap()),
            2 if len >= 8 && board.is_empty() => board = vec![s(f[4]), s(f[5]), s(f[7])],
            127 => break,
            _ => {}
        }
        i = j;
    }
    (uuid, board)
}

fn machine_guid() -> Option<String> {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
        let key: Vec<u16> = "SOFTWARE\\Microsoft\\Cryptography\0".encode_utf16().collect();
        let val: Vec<u16> = "MachineGuid\0".encode_utf16().collect();
        let mut buf = [0u16; 128];
        let mut size = (buf.len() * 2) as u32;
        if RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), val.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size) == 0 {
            let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
            return Some(String::from_utf16_lossy(&buf[..n]));
        }
    }
    None
}

#[cfg(test)]
mod device_tests {
    use super::*;

    #[test]
    fn smbios_parse() {
        // type 1 (len 0x1b) with UUID 01..10, then type 2 (len 0x0f) with 3 strings, then end (127)
        let mut t = vec![1u8, 0x1b, 0, 0, 1, 2, 3, 4];
        t.extend(1..=16u8);
        t.extend([0; 3]);
        t.extend([0, 0]); // no strings
        t.extend([2u8, 0x0f, 1, 0, 1, 2, 0, 3, 0, 0, 0, 0, 0, 0, 0]);
        t.extend(b"ASUS\0ROG BOARD\0SN123\0\0");
        t.extend([127u8, 4, 0, 0, 0, 0]);
        let (u, b) = parse_smbios(&t);
        assert_eq!(u.unwrap()[0], 1);
        assert_eq!(u.unwrap()[15], 16);
        assert_eq!(b, vec!["ASUS", "ROG BOARD", "SN123"]);
    }

    #[test]
    fn junk_ids() {
        assert!(!real_text("Default string"));
        assert!(!real_text("To be filled by O.E.M."));
        assert!(!real_text("0000000"));
        assert!(real_text("MS-7D25"));
        assert!(!real_uuid(&[0; 16]));
        assert!(!real_uuid(&[0xFF; 16]));
        assert!(real_uuid(&[7; 16]));
    }

    #[test]
    fn stable() {
        let a = device_id();
        assert_eq!(a.len(), 64);
        assert_eq!(a, device_id());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc(brand: &'static str, vram: u64, ram: u64) -> SysInfo {
        let g = Gpu { name: "Test GPU".into(), brand, vram_mb: vram };
        SysInfo { gpus: vec![g.clone()], gpu: Some(g), ram_mb: ram }
    }

    #[test]
    fn requirements() {
        let any = Requirements::default();
        assert!(blocked(&any, &pc("intel", 128, 8000)).is_none());
        let nv_amd = Requirements { gpus: vec!["nvidia".into(), "amd".into()], ..Default::default() };
        assert!(blocked(&nv_amd, &pc("nvidia", 8000, 16000)).is_none());
        let msg = blocked(&nv_amd, &pc("intel", 128, 16000)).unwrap();
        assert!(msg.contains("NVIDIA or AMD") && msg.contains("Test GPU"), "{msg}");
        let vram = Requirements { min_vram_mb: 8192, ..Default::default() };
        assert!(blocked(&vram, &pc("nvidia", 8176, 16000)).is_none(), "8 GB card reports a bit less");
        assert!(blocked(&vram, &pc("nvidia", 4096, 16000)).is_some());
        let ram = Requirements { min_ram_mb: 16384, message: "Ask us on Discord.".into(), ..Default::default() };
        assert!(blocked(&ram, &pc("amd", 8000, 16200)).is_none());
        let m = blocked(&ram, &pc("amd", 8000, 8100)).unwrap();
        assert!(m.ends_with("Ask us on Discord."), "{m}");
    }

    #[cfg(windows)]
    #[test]
    fn quoting() {
        assert_eq!(quote_arg("a"), "a");
        assert_eq!(quote_arg("a b"), "\"a b\"");
        assert_eq!(quote_arg("C:\\x y\\"), "\"C:\\x y\\\\\"");
        assert_eq!(quote_arg("say \"hi\""), "\"say \\\"hi\\\"\"");
    }
}


