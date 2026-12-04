//! `dev add font`: install Nerd Fonts (fonts patched with icons for terminals and editors) for
//! this user, picked from a list in the terminal or named on the command line, and show how to
//! use them in VS Code's settings.json.

use crate::ui;
use crate::util::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where the fonts are published.
pub const NERD_FONTS_REPO: &str = "ryanoasis/nerd-fonts";
/// How long the list of fonts of the latest release is kept.
const LIST_CACHE: Duration = Duration::from_secs(24 * 3600);
/// Release assets that aren't fonts.
const NOT_FONTS: &[&str] = &["FontPatcher"];

/// Used when GitHub can't be asked (offline, rate limit): the archives of Nerd Fonts 3.x.
pub const KNOWN_FONTS: &[&str] = &[
    "0xProto", "3270", "AdwaitaMono", "Agave", "AnonymousPro", "Arimo", "AtkinsonHyperlegibleMono",
    "AurulentSansMono", "BigBlueTerminal", "BitstreamVeraSansMono", "CascadiaCode", "CascadiaMono",
    "CodeNewRoman", "ComicShannsMono", "CommitMono", "Cousine", "D2Coding", "DaddyTimeMono",
    "DejaVuSansMono", "DepartureMono", "DroidSansMono", "EnvyCodeR", "FantasqueSansMono", "FiraCode",
    "FiraMono", "GeistMono", "Go-Mono", "Gohu", "Hack", "Hasklig", "HeavyData", "Hermit", "iA-Writer",
    "IBMPlexMono", "Inconsolata", "InconsolataGo", "InconsolataLGC", "IntelOneMono", "Iosevka",
    "IosevkaTerm", "IosevkaTermSlab", "JetBrainsMono", "Lekton", "LiberationMono", "Lilex",
    "MartianMono", "Meslo", "Monaspace", "Monofur", "Monoid", "Mononoki", "MPlus",
    "NerdFontsSymbolsOnly", "Noto", "OpenDyslexic", "Overpass", "ProFont", "ProggyClean",
    "Recursive", "RobotoMono", "ShareTechMono", "SourceCodePro", "SpaceMono", "Terminus", "Tinos",
    "Ubuntu", "UbuntuMono", "UbuntuSans", "VictorMono", "ZedMono",
];

#[derive(Clone, Debug)]
pub struct FontAsset {
    /// The archive's name without its ending, as Nerd Fonts names it (`JetBrainsMono`).
    pub name: String,
    pub url: String,
    /// Archive size in bytes (0 when unknown).
    pub size: u64,
}

/// What dev installed, so the list can mark it and `--list` can show it.
#[derive(Serialize, Deserialize, Default, Debug, Clone)]
pub struct Installed {
    pub release: String,
    pub files: Vec<String>,
    pub families: Vec<String>,
}

/// Windows and macOS read .zip archives with their own tar; Linux tar reads .tar.xz.
fn archive_ending() -> &'static str {
    if cfg!(windows) {
        ".zip"
    } else {
        ".tar.xz"
    }
}

/// The user's font folder (no administrator rights needed). DEV_FONTS_DIR overrides it, and then
/// nothing is registered with the system.
pub fn fonts_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("DEV_FONTS_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(d);
    }
    if cfg!(windows) {
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| home().join("AppData").join("Local"));
        local.join("Microsoft").join("Windows").join("Fonts")
    } else if cfg!(target_os = "macos") {
        home().join("Library").join("Fonts")
    } else {
        let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local").join("share"));
        data.join("fonts").join("NerdFonts")
    }
}

fn custom_dir() -> bool {
    std::env::var_os("DEV_FONTS_DIR").map(|v| !v.is_empty()).unwrap_or(false)
}

fn record_file() -> PathBuf {
    data_dir().join("nerd-fonts.json")
}

pub fn installed() -> BTreeMap<String, Installed> {
    fs::read_to_string(record_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_installed(m: &BTreeMap<String, Installed>) -> Res<()> {
    write_file(&record_file(), &serde_json::to_string_pretty(m).map_err(|e| e.to_string())?)
}

/// The fonts of a release (the latest by default): its tag and archives, from GitHub's API
/// (GITHUB_TOKEN raises the limit), cached for a day; the known list when GitHub can't answer.
pub fn release_fonts(release: Option<&str>) -> (String, Vec<FontAsset>) {
    let ending = archive_ending();
    let (api, cache) = match release {
        Some(tag) => (
            format!("https://api.github.com/repos/{}/releases/tags/{}", NERD_FONTS_REPO, tag),
            cache_dir().join("nerd-fonts").join(format!("{}.json", tag)),
        ),
        None => (
            format!("https://api.github.com/repos/{}/releases/latest", NERD_FONTS_REPO),
            cache_dir().join("nerd-fonts").join("latest.json"),
        ),
    };
    let text = read_cache(&cache, LIST_CACHE).or_else(|| {
        let spin = ui::Spinner::transient("fetching the list of Nerd Fonts");
        let t = http_get(&api, Some("GITHUB_TOKEN")).ok();
        spin.clear();
        if let Some(t) = &t {
            let _ = write_file(&cache, t);
        }
        t
    });
    if let Some(j) = text.and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) {
        let tag = j["tag_name"].as_str().unwrap_or("latest").to_string();
        let mut fonts: Vec<FontAsset> = j["assets"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| {
                        let file = x["name"].as_str()?;
                        let name = file.strip_suffix(ending)?;
                        if NOT_FONTS.contains(&name) {
                            return None;
                        }
                        Some(FontAsset {
                            name: name.to_string(),
                            url: x["browser_download_url"].as_str()?.to_string(),
                            size: x["size"].as_u64().unwrap_or(0),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !fonts.is_empty() {
            fonts.sort_by_key(|f| f.name.to_lowercase());
            return (tag, fonts);
        }
    }
    let base = match release {
        Some(tag) => format!("https://github.com/{}/releases/download/{}", NERD_FONTS_REPO, tag),
        None => format!("https://github.com/{}/releases/latest/download", NERD_FONTS_REPO),
    };
    let fonts = KNOWN_FONTS
        .iter()
        .map(|n| FontAsset { name: n.to_string(), url: format!("{}/{}{}", base, n, ending), size: 0 })
        .collect();
    (release.unwrap_or("latest").to_string(), fonts)
}

/// Finds a font by name: exact (any case), else the only one starting with it, else the only one
/// containing it.
pub fn find_font<'a>(fonts: &'a [FontAsset], want: &str) -> Res<&'a FontAsset> {
    let w = want.to_lowercase().replace([' ', '_'], "");
    let norm = |n: &str| n.to_lowercase().replace([' ', '_', '-'], "");
    if let Some(f) = fonts.iter().find(|f| norm(&f.name) == w.replace('-', "")) {
        return Ok(f);
    }
    for test in [
        &(|f: &&FontAsset| norm(&f.name).starts_with(&w.replace('-', ""))) as &dyn Fn(&&FontAsset) -> bool,
        &(|f: &&FontAsset| norm(&f.name).contains(&w.replace('-', ""))),
    ] {
        let hits: Vec<&FontAsset> = fonts.iter().filter(|f| test(f)).collect();
        match hits.len() {
            0 => continue,
            1 => return Ok(hits[0]),
            _ => {
                return err(format!(
                    "{} matches several fonts: {}",
                    want,
                    hits.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ")
                ))
            }
        }
    }
    err(format!("no Nerd Font named {} (see `dev add font --list`)", want))
}

fn human_size(n: u64) -> String {
    if n == 0 {
        String::new()
    } else if n >= 1024 * 1024 {
        format!("{:.0} MB", n as f64 / 1024.0 / 1024.0)
    } else {
        format!("{} KB", (n / 1024).max(1))
    }
}

/// `dev add font --list`.
pub fn list(release: Option<&str>) -> Res<i32> {
    let (tag, fonts) = release_fonts(release);
    let have = installed();
    println!("Nerd Fonts {} ({} fonts)", tag, fonts.len());
    for f in &fonts {
        let mark = if have.contains_key(&f.name) { ui::green("installed") } else { String::new() };
        println!("  {:<28} {:>7}  {}", f.name, human_size(f.size), mark);
    }
    Ok(0)
}

/// `dev add font [NAMES...]`: with no names, the picker.
pub fn add(names: &[String], release: Option<&str>, force: bool, quiet: bool) -> Res<i32> {
    let (tag, fonts) = release_fonts(release);
    let have = installed();
    let chosen: Vec<FontAsset> = if names.is_empty() {
        let labels: Vec<String> = fonts.iter().map(|f| f.name.clone()).collect();
        let details: Vec<String> = fonts
            .iter()
            .map(|f| {
                let mut d = human_size(f.size);
                if have.contains_key(&f.name) {
                    d = format!("{} {}", d, if ui::unicode() { "✔ installed" } else { "installed" }).trim().to_string();
                }
                d
            })
            .collect();
        match ui::multi_select(&format!("Nerd Fonts {} — choose the fonts to install", tag), &labels, &details) {
            Some(idx) if !idx.is_empty() => idx.into_iter().map(|i| fonts[i].clone()).collect(),
            Some(_) | None if !std::io::IsTerminal::is_terminal(&std::io::stdin()) => {
                return err("name the fonts to install, such as `dev add font JetBrainsMono FiraCode` (see `dev add font --list`)")
            }
            _ => return err("no font chosen; nothing installed"),
        }
    } else {
        let mut v: Vec<FontAsset> = vec![];
        for n in names.iter().flat_map(|n| n.split(',')).map(str::trim).filter(|n| !n.is_empty()) {
            let f = find_font(&fonts, n)?.clone();
            if !v.iter().any(|x| x.name == f.name) {
                v.push(f);
            }
        }
        v
    };

    let dir = fonts_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {}", dir.display(), e))?;
    let mut record = installed();
    let mut done: Vec<(String, Vec<String>)> = vec![];
    let mut failed = 0;
    for f in &chosen {
        if !force {
            if let Some(i) = record.get(&f.name).filter(|i| i.files.iter().all(|x| Path::new(x).exists()) && !i.files.is_empty()) {
                if !quiet {
                    ui::success(&format!("{} is already installed {}", ui::bold(&f.name), ui::dim("(--force reinstalls)")));
                }
                done.push((f.name.clone(), i.families.clone()));
                continue;
            }
        }
        match install_one(f, &dir) {
            Ok(inst) => {
                if !quiet {
                    ui::success(&format!(
                        "{} installed {}",
                        ui::bold(&f.name),
                        ui::dim(format!("({} file{})", inst.files.len(), if inst.files.len() == 1 { "" } else { "s" }))
                    ));
                }
                done.push((f.name.clone(), inst.families.clone()));
                record.insert(f.name.clone(), Installed { release: tag.clone(), ..inst });
                let _ = save_installed(&record);
            }
            Err(e) => {
                ui::error(&format!("{}: {}", f.name, e));
                failed += 1;
            }
        }
    }
    if cfg!(windows) && !custom_dir() && done.len() > failed {
        notify_windows_font_change();
    }
    if cfg!(target_os = "linux") && !custom_dir() {
        refresh_font_cache(&dir);
    }
    if !done.is_empty() && !quiet {
        print_vscode_example(&done);
    }
    Ok(if failed > 0 { 1 } else { 0 })
}

/// Downloads one font archive, unpacks it and copies its font files into `dir`.
fn install_one(f: &FontAsset, dir: &Path) -> Res<Installed> {
    let file = format!("{}{}", f.name, archive_ending());
    let dl = cache_dir().join("downloads").join(format!("nerd-font-{}", file));
    let spin = ui::Spinner::start(format!("{} downloading {}", ui::bold(&f.name), ui::dim(&file)));
    spin.watch_file(dl.clone(), (f.size > 0).then_some(f.size));
    if let Err(e) = download(&f.url, &dl) {
        spin.fail(format!("{} download failed", f.name));
        return Err(e);
    }
    spin.set_message(format!("{} unpacking", ui::bold(&f.name)));
    let tmp = cache_dir().join("nerd-fonts").join(format!(".tmp-{}", f.name));
    let _ = remove_path(&tmp);
    if let Err(e) = extract(&dl, &tmp) {
        spin.fail(format!("{} could not be unpacked", f.name));
        let _ = remove_path(&tmp);
        return Err(e);
    }
    let files = font_files(&tmp);
    if files.is_empty() {
        spin.fail(format!("{} has no font files", f.name));
        let _ = remove_path(&tmp);
        return err("the archive holds no .ttf or .otf files");
    }
    spin.set_message(format!("{} installing {} files", ui::bold(&f.name), files.len()));
    let mut placed = vec![];
    let mut families = BTreeSet::new();
    let mut registry: Vec<(String, String)> = vec![];
    let mut busy = 0;
    for src in &files {
        let name = src.file_name().unwrap().to_string_lossy().into_owned();
        let dest = dir.join(&name);
        let data = fs::read(src).map_err(|e| e.to_string())?;
        let names = font_names(&data);
        if let Err(e) = fs::write(&dest, &data) {
            // A font Windows has loaded can't be replaced while apps use it.
            if dest.exists() {
                busy += 1;
            } else {
                spin.fail(format!("{} could not be installed", f.name));
                let _ = remove_path(&tmp);
                return err(format!("{}: {}", dest.display(), e));
            }
        }
        if let Some(n) = &names {
            families.insert(n.family.clone());
            let kind = if name.to_ascii_lowercase().ends_with(".otf") { "OpenType" } else { "TrueType" };
            registry.push((format!("{} ({})", n.full, kind), dest.display().to_string()));
        }
        placed.push(dest.display().to_string());
    }
    let _ = remove_path(&tmp);
    let _ = fs::remove_file(&dl);
    if cfg!(windows) && !custom_dir() {
        spin.set_message(format!("{} registering with Windows", ui::bold(&f.name)));
        if let Err(e) = register_windows(&registry) {
            spin.clear();
            ui::warn(&format!("{}: the files are in place but Windows wasn't told about them: {}", f.name, e));
        } else {
            spin.clear();
        }
    } else {
        spin.clear();
    }
    if busy > 0 {
        ui::warn(&format!("{}: {} file(s) are in use and were kept; close the apps using them and run with --force", f.name, busy));
    }
    Ok(Installed { release: String::new(), files: placed, families: families.into_iter().collect() })
}

/// The .ttf files of an unpacked archive (or its .otf files when it has no .ttf).
fn font_files(dir: &Path) -> Vec<PathBuf> {
    let mut all = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(rd) = fs::read_dir(&d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    all.push(p);
                }
            }
        }
    }
    let with = |ext: &str| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = all
            .iter()
            .filter(|p| p.extension().map(|e| e.eq_ignore_ascii_case(ext)).unwrap_or(false))
            .cloned()
            .collect();
        v.sort();
        v
    };
    let ttf = with("ttf");
    if ttf.is_empty() {
        with("otf")
    } else {
        ttf
    }
}

/// Names a font file gives itself (its `name` table).
#[derive(Debug, PartialEq)]
pub struct FontNames {
    /// What editors call it: the typographic family (name 16), else the family (name 1).
    pub family: String,
    /// The full name (name 4), used to register it on Windows.
    pub full: String,
}

fn be16(d: &[u8], o: usize) -> Option<usize> {
    d.get(o..o + 2).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize)
}
fn be32(d: &[u8], o: usize) -> Option<usize> {
    d.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
}

/// Reads the family and full names from a TrueType/OpenType file (the first font of a collection).
pub fn font_names(d: &[u8]) -> Option<FontNames> {
    let base = if d.get(0..4) == Some(b"ttcf") { be32(d, 12)? } else { 0 };
    let tables = be16(d, base + 4)?;
    let mut name_off = None;
    for i in 0..tables {
        let rec = base + 12 + i * 16;
        if d.get(rec..rec + 4) == Some(b"name") {
            name_off = Some(be32(d, rec + 8)?);
        }
    }
    let t = name_off?;
    let count = be16(d, t + 2)?;
    let strings = t + be16(d, t + 4)?;
    // (score, name id) → text; Windows English names first.
    let mut best: BTreeMap<usize, (u8, String)> = BTreeMap::new();
    for i in 0..count {
        let r = t + 6 + i * 12;
        let (platform, _enc, lang, id, len, off) = (be16(d, r)?, be16(d, r + 2)?, be16(d, r + 4)?, be16(d, r + 6)?, be16(d, r + 8)?, be16(d, r + 10)?);
        if ![1, 4, 16].contains(&id) {
            continue;
        }
        let raw = match d.get(strings + off..strings + off + len) {
            Some(b) => b,
            None => continue,
        };
        let (score, text) = match platform {
            3 | 0 => {
                let u: Vec<u16> = raw.chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                (if platform == 3 && lang == 0x409 { 3 } else { 2 }, String::from_utf16_lossy(&u))
            }
            1 => (1, raw.iter().map(|&b| b as char).collect()),
            _ => continue,
        };
        if text.trim().is_empty() {
            continue;
        }
        if best.get(&id).map(|(s, _)| score > *s).unwrap_or(true) {
            best.insert(id, (score, text.trim().to_string()));
        }
    }
    let family = best.get(&16).or_else(|| best.get(&1))?.1.clone();
    let full = best.get(&4).map(|x| x.1.clone()).unwrap_or_else(|| family.clone());
    Some(FontNames { family, full })
}

/// Windows: lists each font under HKCU\...\Fonts (so it stays after a restart) and loads it now.
fn register_windows(entries: &[(String, String)]) -> Res<()> {
    if entries.is_empty() {
        return Ok(());
    }
    // name<TAB>path lines, passed in DEV_VALUE.
    let value: String = entries.iter().map(|(n, p)| format!("{}\t{}\n", n, p)).collect();
    let script = r#"
$ErrorActionPreference = 'Stop'
Add-Type -Namespace DevFonts -Name Gdi -MemberDefinition '[DllImport("gdi32.dll", CharSet = CharSet.Unicode)] public static extern int AddFontResourceW(string file);'
$key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Software\Microsoft\Windows NT\CurrentVersion\Fonts')
foreach ($line in ($env:DEV_VALUE -split "`n")) {
  if (-not $line) { continue }
  $name, $path = $line -split "`t", 2
  $key.SetValue($name, $path, [Microsoft.Win32.RegistryValueKind]::String)
  [void][DevFonts.Gdi]::AddFontResourceW($path)
}
$key.Close()
"#;
    crate::setup::powershell(script, &value).map(|_| ())
}

/// Tells open Windows apps that the fonts changed (WM_FONTCHANGE).
fn notify_windows_font_change() {
    let script = r#"
Add-Type -Namespace DevFonts -Name Msg -MemberDefinition '[DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr h, uint m, UIntPtr w, IntPtr l, uint f, uint t, out UIntPtr r);'
$r = [UIntPtr]::Zero
[void][DevFonts.Msg]::SendMessageTimeout([IntPtr]0xffff, 0x1D, [UIntPtr]::Zero, [IntPtr]::Zero, 2, 2000, [ref]$r)
"#;
    let _ = crate::setup::powershell(script, "");
}

/// Linux: fontconfig learns about the new files.
fn refresh_font_cache(dir: &Path) {
    let path = split_path_var(&std::env::var("PATH").unwrap_or_default());
    if let Some(fc) = find_in_path("fc-cache", &path) {
        let spin = ui::Spinner::transient("refreshing the font cache");
        let _ = std::process::Command::new(fc).arg("-f").arg(dir).output();
        spin.clear();
    }
}

/// VS Code's settings.json for this user.
pub fn vscode_settings_path() -> String {
    if cfg!(windows) {
        r"%APPDATA%\Code\User\settings.json".into()
    } else if cfg!(target_os = "macos") {
        "~/Library/Application Support/Code/User/settings.json".into()
    } else {
        "~/.config/Code/User/settings.json".into()
    }
}

/// VS Code's own default fonts for this system, kept after the Nerd Font as fallbacks.
pub fn vscode_fallback() -> &'static str {
    if cfg!(windows) {
        "Consolas, 'Courier New', monospace"
    } else if cfg!(target_os = "macos") {
        "Menlo, Monaco, 'Courier New', monospace"
    } else {
        "'Droid Sans Mono', 'monospace', monospace"
    }
}

/// The editor family (`X Nerd Font`) and the terminal family (`X Nerd Font Mono`, whose icons
/// keep to one cell) among a font's families.
pub fn pick_families(families: &[String]) -> Option<(String, String)> {
    if families.is_empty() {
        return None;
    }
    let shortest = |v: Vec<&String>| v.into_iter().min_by_key(|f| f.len()).cloned();
    let plain = shortest(families.iter().filter(|f| f.ends_with("Nerd Font")).collect())
        .or_else(|| shortest(families.iter().filter(|f| !f.ends_with(" Mono") && !f.ends_with(" Propo")).collect()))
        .or_else(|| shortest(families.iter().collect()))?;
    let mono = shortest(families.iter().filter(|f| f.ends_with("Nerd Font Mono")).collect())
        .or_else(|| shortest(families.iter().filter(|f| f.ends_with(" Mono")).collect()))
        .unwrap_or_else(|| plain.clone());
    Some((plain, mono))
}

/// The settings.json lines for one font.
pub fn vscode_snippet(editor: &str, terminal: &str) -> String {
    format!(
        "{{\n  \"editor.fontFamily\": \"'{}', {}\",\n  \"editor.fontLigatures\": true,\n  \"terminal.integrated.fontFamily\": \"'{}'\"\n}}",
        editor,
        vscode_fallback(),
        terminal
    )
}

fn print_vscode_example(done: &[(String, Vec<String>)]) {
    let named: Vec<(String, (String, String))> =
        done.iter().filter_map(|(n, fam)| pick_families(fam).map(|p| (n.clone(), p))).collect();
    let Some((first_name, (editor, terminal))) = named.first() else { return };
    eprintln!();
    ui::info(&format!(
        "{} {} {}",
        ui::bold(format!("To use {} in VS Code", first_name)),
        ui::dim("add to"),
        ui::code(vscode_settings_path())
    ));
    ui::info(&ui::dim("(Ctrl+Shift+P → \"Preferences: Open User Settings (JSON)\")"));
    for l in vscode_snippet(editor, terminal).lines() {
        // Keys cyan, values green.
        let painted = match l.split_once(": ") {
            Some((k, v)) => format!("{}: {}", ui::cyan(k), ui::green(v)),
            None => l.to_string(),
        };
        println!("    {}", painted);
    }
    if named.len() > 1 {
        ui::info(&ui::dim("Other fonts you installed (swap the names above):"));
        for (n, (e, t)) in &named[1..] {
            println!("    {:<20} editor: '{}'   terminal: '{}'", n, e, t);
        }
    }
    ui::info(&ui::dim("Restart VS Code if the font doesn't show up yet."));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal font file with a `name` table holding Windows names 1, 4 and 16.
    fn fake_font(names: &[(u16, &str)]) -> Vec<u8> {
        let mut strings: Vec<u8> = vec![];
        let mut records: Vec<u8> = vec![];
        for (id, text) in names {
            let utf16: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
            for v in [3u16, 1, 0x409, *id, utf16.len() as u16, strings.len() as u16] {
                records.extend_from_slice(&v.to_be_bytes());
            }
            strings.extend_from_slice(&utf16);
        }
        let mut name_table = vec![];
        for v in [0u16, names.len() as u16, (6 + records.len()) as u16] {
            name_table.extend_from_slice(&v.to_be_bytes());
        }
        name_table.extend_from_slice(&records);
        name_table.extend_from_slice(&strings);
        let mut f = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        f.extend_from_slice(b"name");
        f.extend_from_slice(&0u32.to_be_bytes());
        f.extend_from_slice(&28u32.to_be_bytes());
        f.extend_from_slice(&(name_table.len() as u32).to_be_bytes());
        f.extend_from_slice(&name_table);
        f
    }

    #[test]
    fn reads_font_names() {
        let f = fake_font(&[(1, "JetBrainsMono NF"), (4, "JetBrainsMono Nerd Font Bold"), (16, "JetBrainsMono Nerd Font")]);
        assert_eq!(
            font_names(&f),
            Some(FontNames { family: "JetBrainsMono Nerd Font".into(), full: "JetBrainsMono Nerd Font Bold".into() })
        );
        let g = fake_font(&[(1, "Hack Nerd Font Mono")]);
        assert_eq!(font_names(&g).unwrap().full, "Hack Nerd Font Mono");
        assert_eq!(font_names(b"not a font"), None);
    }

    #[test]
    fn families_and_snippet() {
        let fam = vec!["JetBrainsMono Nerd Font".to_string(), "JetBrainsMono Nerd Font Mono".into(), "JetBrainsMono Nerd Font Propo".into()];
        assert_eq!(pick_families(&fam), Some(("JetBrainsMono Nerd Font".into(), "JetBrainsMono Nerd Font Mono".into())));
        assert_eq!(pick_families(&["Only One".to_string()]), Some(("Only One".into(), "Only One".into())));
        let s = vscode_snippet("Hack Nerd Font", "Hack Nerd Font Mono");
        let j: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert!(j["editor.fontFamily"].as_str().unwrap().starts_with("'Hack Nerd Font', "));
        assert_eq!(j["terminal.integrated.fontFamily"], "'Hack Nerd Font Mono'");
        assert_eq!(j["editor.fontLigatures"], true);
    }

    #[test]
    fn finds_fonts_by_name() {
        let fonts: Vec<FontAsset> = ["FiraCode", "FiraMono", "JetBrainsMono", "Go-Mono", "Hack"]
            .iter()
            .map(|n| FontAsset { name: n.to_string(), url: String::new(), size: 0 })
            .collect();
        assert_eq!(find_font(&fonts, "jetbrainsmono").unwrap().name, "JetBrainsMono");
        assert_eq!(find_font(&fonts, "jetbrains").unwrap().name, "JetBrainsMono");
        assert_eq!(find_font(&fonts, "Fira Code").unwrap().name, "FiraCode");
        assert_eq!(find_font(&fonts, "gomono").unwrap().name, "Go-Mono");
        assert!(find_font(&fonts, "fira").unwrap_err().contains("several"));
        assert!(find_font(&fonts, "nope").is_err());
    }
}
