//! Everything that differs between Windows, Linux and macOS lives here,
//! so the rest of the code base stays platform-neutral.

use std::path::{Path, PathBuf};
use std::process::Command;

// ---------------------------------------------------------------------------
// Identity
// ---------------------------------------------------------------------------

/// Release asset key for this build, e.g. `windows-x86_64`, `linux-x86_64`, `macos-aarch64`.
pub fn platform_key() -> String {
    let os = std::env::consts::OS;
    format!("{os}-{}", std::env::consts::ARCH)
}

/// Human-readable OS name for the UI.
pub fn os_label() -> &'static str {
    match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        _ => "this platform",
    }
}

/// The OS file manager's name, for labels like "Show in Finder".
pub fn file_manager() -> &'static str {
    match std::env::consts::OS {
        "windows" => "Explorer",
        "macos" => "Finder",
        _ => "Files",
    }
}

/// How API keys are stored, for the Settings header.
pub fn key_storage_note() -> &'static str {
    if cfg!(windows) {
        "Keys are encrypted with Windows DPAPI and can only be read by your Windows account."
    } else {
        "Keys are stored in a settings file only your user account can read (permissions 0600)."
    }
}

/// File name of an executable (`pdflatex` → `pdflatex.exe` on Windows).
pub fn exe_name(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

// ---------------------------------------------------------------------------
// Folders
// ---------------------------------------------------------------------------

/// Per-user settings/data folder.
/// Windows keeps the original `%APPDATA%\PaperOrchestra` so existing installs keep their data.
pub fn app_data_dir() -> PathBuf {
    if cfg!(windows) {
        let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        return base.join("PaperOrchestra");
    }
    if cfg!(target_os = "macos") {
        return home_dir().join("Library").join("Application Support").join("PaperFlow");
    }
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home_dir().join(".config")).join("paperflow")
}

/// Default folder for generated papers.
pub fn default_output_root() -> PathBuf {
    documents_dir().join(if cfg!(windows) { "PaperOrchestra" } else { "PaperFlow" })
}

pub fn home_dir() -> PathBuf {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(windows)]
pub fn documents_dir() -> PathBuf {
    use windows::Win32::UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None) {
            let s = p.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
            if !s.is_empty() {
                return PathBuf::from(s);
            }
        }
    }
    home_dir().join("Documents")
}

#[cfg(not(windows))]
pub fn documents_dir() -> PathBuf {
    // honour the XDG user-dirs setting on Linux (e.g. a localised "Dokumente")
    if let Ok(out) = Command::new("xdg-user-dir").arg("DOCUMENTS").output() {
        let p = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        if out.status.success() && p.is_absolute() && p != home_dir() {
            return p;
        }
    }
    let docs = home_dir().join("Documents");
    if docs.is_dir() { docs } else { home_dir() }
}

// ---------------------------------------------------------------------------
// Processes
// ---------------------------------------------------------------------------

/// Prevents a console window from flashing up for child processes (Windows only).
pub fn hide_console(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// Starts the child in its own process group so it can be stopped with everything it spawned.
pub fn own_process_group(cmd: &mut Command) -> &mut Command {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd
}

/// Kills a process and all of its children (pdflatex, bibtex, …).
pub fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        let _ = hide_console(Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"])).status();
    }
    #[cfg(unix)]
    {
        // negative pid = the whole process group created by own_process_group()
        let _ = Command::new("kill").args(["-KILL", "--", &format!("-{pid}")]).status();
    }
}

/// A command that runs a CLI tool installed on PATH (`cmd /C` resolves `.cmd` shims on Windows).
pub fn shell_tool(tool: &str) -> Command {
    if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", tool]);
        hide_console(&mut c);
        c
    } else {
        Command::new(tool)
    }
}

// ---------------------------------------------------------------------------
// Desktop integration
// ---------------------------------------------------------------------------

/// Opens a file, folder or URL with the system's default handler.
pub fn open_target(target: &str) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::HSTRING;
        unsafe {
            let r = ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(target), None, None, SW_SHOWNORMAL);
            r.0 as isize > 32
        }
    }
    #[cfg(not(windows))]
    {
        let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        Command::new(opener).arg(target).spawn().is_ok()
    }
}

/// Short system sound when a run finishes.
pub fn beep(success: bool) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Diagnostics::Debug::MessageBeep;
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONASTERISK, MB_ICONHAND};
        let _ = MessageBeep(if success { MB_ICONASTERISK } else { MB_ICONHAND });
    }
    #[cfg(not(windows))]
    let _ = success;
}

/// Fatal start-up error: a message box on Windows (no console there), stderr elsewhere.
pub fn error_box(title: &str, msg: &str) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
        use windows::core::HSTRING;
        MessageBoxW(None, &HSTRING::from(msg), &HSTRING::from(title), MB_ICONERROR);
    }
    #[cfg(not(windows))]
    eprintln!("{title}: {msg}");
}

// ---------------------------------------------------------------------------
// Secrets
// ---------------------------------------------------------------------------

/// Encrypts with DPAPI on Windows (only this Windows account can decrypt).
/// Elsewhere the value is stored as-is in a settings file readable only by the user (0600).
pub fn protect_secret(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    #[cfg(windows)]
    {
        if let Some(b) = dpapi(text.as_bytes(), true) {
            return format!("dpapi:{}", b64().encode(b));
        }
    }
    format!("plain:{text}")
}

pub fn unprotect_secret(value: &str) -> String {
    if let Some(p) = value.strip_prefix("plain:") {
        return p.to_string();
    }
    let Some(_b) = value.strip_prefix("dpapi:") else { return value.to_string() };
    #[cfg(windows)]
    {
        if let Ok(bytes) = b64().decode(_b)
            && let Some(raw) = dpapi(&bytes, false)
        {
            return String::from_utf8(raw).unwrap_or_default();
        }
    }
    String::new() // DPAPI value on another OS/account: cannot be read
}

#[cfg(windows)]
fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

#[cfg(windows)]
use base64::Engine as _;

#[cfg(windows)]
fn dpapi(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptProtectData, CryptUnprotectData};
    let mut bytes = data.to_vec();
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_mut_ptr() };
        let mut out = CRYPT_INTEGER_BLOB::default();
        let ok = if encrypt {
            CryptProtectData(&input, None, None, None, None, 0, &mut out).is_ok()
        } else {
            CryptUnprotectData(&input, None, None, None, None, 0, &mut out).is_ok()
        };
        if !ok {
            return None;
        }
        let raw = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
        Some(raw)
    }
}

/// Writes a file that only the current user can read (0600 on Unix).
pub fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
        f.write_all(data)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(())
    }
    #[cfg(not(unix))]
    std::fs::write(path, data)
}

/// Marks a downloaded binary as executable (no-op on Windows).
pub fn make_executable(_path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(_path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Fonts
// ---------------------------------------------------------------------------

/// Folders searched for system fonts.
pub fn font_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if cfg!(windows) {
        v.push(PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into())).join("Fonts"));
        if let Ok(l) = std::env::var("LOCALAPPDATA") {
            v.push(PathBuf::from(l).join("Microsoft").join("Windows").join("Fonts"));
        }
    } else if cfg!(target_os = "macos") {
        v.push(PathBuf::from("/System/Library/Fonts"));
        v.push(PathBuf::from("/System/Library/Fonts/Supplemental"));
        v.push(PathBuf::from("/Library/Fonts"));
        v.push(home_dir().join("Library").join("Fonts"));
    } else {
        v.push(home_dir().join(".local").join("share").join("fonts"));
        v.push(home_dir().join(".fonts"));
        v.push(PathBuf::from("/usr/local/share/fonts"));
        v.push(PathBuf::from("/usr/share/fonts"));
    }
    v
}

/// Finds the first existing font among `files` (searching sub-folders up to 4 levels deep).
pub fn find_font(index: &std::collections::HashMap<String, PathBuf>, files: &[&str]) -> Option<PathBuf> {
    files.iter().find_map(|f| index.get(&f.to_ascii_lowercase()).cloned())
}

/// Lower-case file name → path for every font file in [`font_dirs`].
pub fn font_index() -> std::collections::HashMap<String, PathBuf> {
    fn walk(dir: &Path, depth: usize, out: &mut std::collections::HashMap<String, PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if depth < 4 {
                    walk(&p, depth + 1, out);
                }
            } else if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                let lower = name.to_ascii_lowercase();
                if lower.ends_with(".ttf") || lower.ends_with(".otf") || lower.ends_with(".ttc") {
                    out.entry(lower).or_insert(p);
                }
            }
        }
    }
    let mut map = std::collections::HashMap::new();
    for d in font_dirs() {
        walk(&d, 0, &mut map);
    }
    map
}

// ---------------------------------------------------------------------------
// LaTeX
// ---------------------------------------------------------------------------

/// Well-known TeX install locations, searched after PATH.
pub fn latex_candidates() -> Vec<PathBuf> {
    let mut cands = Vec::new();
    let mut texlive_roots = Vec::new();
    if cfg!(windows) {
        let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
        let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
        cands.push(PathBuf::from(&local).join(r"Programs\MiKTeX\miktex\bin\x64"));
        cands.push(PathBuf::from(&pf).join(r"MiKTeX\miktex\bin\x64"));
        texlive_roots.push(PathBuf::from(r"C:\texlive"));
        texlive_roots.push(PathBuf::from(&local).join("texlive"));
    } else {
        cands.push(PathBuf::from("/Library/TeX/texbin")); // MacTeX
        cands.push(PathBuf::from("/opt/homebrew/bin"));
        cands.push(PathBuf::from("/usr/local/bin"));
        cands.push(PathBuf::from("/usr/bin"));
        texlive_roots.push(PathBuf::from("/usr/local/texlive"));
        texlive_roots.push(home_dir().join("texlive"));
    }
    // TeX Live: <root>/<year>/bin/<arch>
    for root in texlive_roots {
        if let Ok(rd) = std::fs::read_dir(&root) {
            let mut years: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            years.sort();
            for y in years.iter().rev() {
                if let Ok(archs) = std::fs::read_dir(y.join("bin")) {
                    cands.extend(archs.flatten().map(|e| e.path()));
                }
            }
        }
    }
    cands
}

/// Where to get LaTeX on this OS: (label, url, hint).
pub fn latex_install_hint() -> (&'static str, &'static str, &'static str) {
    match std::env::consts::OS {
        "windows" => ("Install MiKTeX ↗", "https://miktex.org/download", "MiKTeX or TeX Live."),
        "macos" => ("Install MacTeX ↗", "https://www.tug.org/mactex/", "MacTeX, or `brew install --cask mactex-no-gui`."),
        _ => (
            "Install TeX Live ↗",
            "https://www.tug.org/texlive/",
            "TeX Live, e.g. `sudo apt install texlive-latex-extra texlive-bibtex-extra texlive-fonts-recommended`.",
        ),
    }
}
