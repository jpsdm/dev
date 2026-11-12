//! Friendly terminal output: colours, status symbols, spinners and numbered choices.
//!
//! Colours follow DEV_COLOR, NO_COLOR, CLICOLOR_FORCE, CLICOLOR and TERM=dumb (the same variables
//! the original reads: strings 0x14c9020a8 / 0x14c901b16), and are only used when stderr is a
//! terminal. Spinners use the original's "arc" frames (0x14aff67d0) and status symbols ✔ ⚠ ✗
//! (0x14aff7d88); on a console without those glyphs plain ASCII is used instead.

use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Spinner frames of the original's progress template `{{ spinner(name="arc") }}` (0x14c8963ae).
pub const ARC_FRAMES: &[&str] = &["◜", "◠", "◝", "◞", "◡", "◟"];
/// Used when the console can't draw the arc characters.
pub const ASCII_FRAMES: &[&str] = &["|", "/", "-", "\\"];
/// Time between spinner frames: the "arc" entry of the spinner table is built with 0xc8 = 200 ms
/// (FUN_1420877a0, store at 0x1420881c7).
pub const FRAME_MS: u64 = 200;
/// Progress bar of the template: `progress_bar(width=20)` (0x14c8963ae) with clx's defaults
/// fill "=", head ">", empty " ", left "[", right "]" (FUN_1420a5aa0).
pub const BAR_WIDTH: usize = 20;
pub const BAR_FILL: &str = "=";
pub const BAR_HEAD: &str = ">";
pub const BAR_EMPTY: &str = " ";
pub const BAR_LEFT: &str = "[";
pub const BAR_RIGHT: &str = "]";

static NO_COLOR_FLAG: AtomicBool = AtomicBool::new(false);
static COLOR: OnceLock<bool> = OnceLock::new();
static UNICODE: OnceLock<bool> = OnceLock::new();
static VT: OnceLock<bool> = OnceLock::new();
static SPIN: Mutex<SpinState> = Mutex::new(SpinState { active: false, drawn: false, msg: String::new() });

struct SpinState {
    active: bool,
    /// A spinner line is on screen and must be cleared before printing.
    drawn: bool,
    msg: String,
}

/// `--no-color`: turns colours off for this run (call before printing anything).
pub fn disable_color() {
    NO_COLOR_FLAG.store(true, Ordering::SeqCst);
}

/// The original's "is false" test for a setting (FUN_148cb22b0): the value, lower-cased, is
/// `0`, `n`, `no`, `off` or `false`.
pub fn is_false_value(v: &str) -> bool {
    matches!(v.to_lowercase().as_str(), "0" | "n" | "no" | "off" | "false")
}

/// The colour decision, in the original's order (FUN_148cc9760, used at 0x145421e90):
/// 1. CLICOLOR_FORCE set to anything but "0" (even empty) → colours (FUN_148cc4670);
/// 2. NO_COLOR set and not empty → none (FUN_148cc9c50);
/// 3. DEV_COLOR (the original's MISE_COLOR) "false"-like → none (FUN_148cb22b0);
/// 4. CLICOLOR = "0" → none; any other CLICOLOR leaves it to the terminal;
/// 5. otherwise colours only on a terminal.
/// dev adds DEV_COLOR=always (force) and TERM=dumb (none).
pub fn decide_color(get: &dyn Fn(&str) -> Option<String>, is_tty: bool) -> bool {
    if get("CLICOLOR_FORCE").map(|v| v != "0").unwrap_or(false) {
        return true;
    }
    if get("NO_COLOR").map(|v| !v.is_empty()).unwrap_or(false) {
        return false;
    }
    if let Some(v) = get("DEV_COLOR") {
        if is_false_value(v.trim()) || v.trim().eq_ignore_ascii_case("never") {
            return false;
        }
        if v.trim().eq_ignore_ascii_case("always") {
            return true;
        }
    }
    if get("CLICOLOR").as_deref() == Some("0") {
        return false;
    }
    if get("TERM").as_deref() == Some("dumb") {
        return false;
    }
    is_tty
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

pub fn color() -> bool {
    if NO_COLOR_FLAG.load(Ordering::SeqCst) {
        return false;
    }
    *COLOR.get_or_init(|| {
        let tty = std::io::stderr().is_terminal();
        let on = decide_color(&env, tty);
        on && (!tty || enable_vt())
    })
}

/// Whether the console can draw ✔ and the arc spinner (Windows Terminal, VS Code, mintty, any
/// Linux/macOS terminal). DEV_UNICODE=0/1 overrides.
pub fn unicode() -> bool {
    *UNICODE.get_or_init(|| {
        if let Some(v) = env("DEV_UNICODE") {
            return !(v == "0" || v.eq_ignore_ascii_case("false"));
        }
        if !cfg!(windows) {
            return true;
        }
        ["WT_SESSION", "TERM_PROGRAM", "TERM", "ConEmuANSI", "VSCODE_PID"].iter().any(|v| env(v).is_some())
    })
}

/// Spinners run only on a terminal (not in pipes, logs or CI), and not with DEV_PROGRESS=0.
pub fn spinners() -> bool {
    if matches!(env("DEV_PROGRESS").as_deref(), Some("0") | Some("false")) || env("CI").is_some() {
        return false;
    }
    if env("TERM").as_deref() == Some("dumb") {
        return false;
    }
    std::io::stderr().is_terminal() && enable_vt()
}

/// Windows: turn on escape sequences (colours, clearing a line) for this console.
fn enable_vt() -> bool {
    *VT.get_or_init(|| {
        #[cfg(windows)]
        {
            win::enable_vt()
        }
        #[cfg(not(windows))]
        {
            true
        }
    })
}

#[cfg(windows)]
mod win {
    type Handle = *mut core::ffi::c_void;
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const STD_ERROR_HANDLE: u32 = -12i32 as u32;
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;

    #[repr(C)]
    #[derive(Default)]
    struct Coord {
        x: i16,
        y: i16,
    }
    #[repr(C)]
    #[derive(Default)]
    struct SmallRect {
        left: i16,
        top: i16,
        right: i16,
        bottom: i16,
    }
    #[repr(C)]
    #[derive(Default)]
    struct BufferInfo {
        size: Coord,
        cursor: Coord,
        attributes: u16,
        window: SmallRect,
        max_size: Coord,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(n: u32) -> Handle;
        fn GetConsoleMode(h: Handle, mode: *mut u32) -> i32;
        fn SetConsoleMode(h: Handle, mode: u32) -> i32;
        fn GetConsoleScreenBufferInfo(h: Handle, info: *mut BufferInfo) -> i32;
    }

    pub fn enable_vt() -> bool {
        let mut ok = false;
        for n in [STD_ERROR_HANDLE, STD_OUTPUT_HANDLE] {
            unsafe {
                let h = GetStdHandle(n);
                if h.is_null() || h as isize == -1 {
                    continue;
                }
                let mut mode = 0u32;
                if GetConsoleMode(h, &mut mode) == 0 {
                    // Not a console (mintty/Git Bash pipe, redirected): escapes pass through as is.
                    if n == STD_ERROR_HANDLE {
                        ok = true;
                    }
                    continue;
                }
                let set = mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0
                    || SetConsoleMode(h, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0;
                if n == STD_ERROR_HANDLE {
                    ok = set;
                }
            }
        }
        ok
    }

    pub fn width() -> Option<usize> {
        unsafe {
            let h = GetStdHandle(STD_ERROR_HANDLE);
            let mut info = BufferInfo::default();
            if h.is_null() || GetConsoleScreenBufferInfo(h, &mut info) == 0 {
                return None;
            }
            let w = info.window.right - info.window.left + 1;
            (w > 0).then_some(w as usize)
        }
    }
}

#[cfg(unix)]
mod unix_size {
    #[repr(C)]
    #[derive(Default)]
    struct WinSize {
        rows: u16,
        cols: u16,
        x: u16,
        y: u16,
    }
    extern "C" {
        fn ioctl(fd: i32, request: std::ffi::c_ulong, ...) -> i32;
    }
    #[cfg(target_os = "macos")]
    const TIOCGWINSZ: std::ffi::c_ulong = 0x4008_7468;
    #[cfg(not(target_os = "macos"))]
    const TIOCGWINSZ: std::ffi::c_ulong = 0x5413;

    pub fn width() -> Option<usize> {
        let mut ws = WinSize::default();
        let r = unsafe { ioctl(2, TIOCGWINSZ, &mut ws as *mut WinSize) };
        (r == 0 && ws.cols > 0).then_some(ws.cols as usize)
    }
}

/// Terminal width: COLUMNS, then the console's own size, then 80.
pub fn width() -> usize {
    if let Some(c) = env("COLUMNS").and_then(|c| c.trim().parse::<usize>().ok()).filter(|c| *c > 10) {
        return c;
    }
    #[cfg(windows)]
    let w = win::width();
    #[cfg(unix)]
    let w = unix_size::width();
    #[cfg(not(any(windows, unix)))]
    let w: Option<usize> = None;
    w.unwrap_or(80)
}

pub fn paint(code: &str, s: impl AsRef<str>) -> String {
    if color() {
        format!("\x1b[{}m{}\x1b[0m", code, s.as_ref())
    } else {
        s.as_ref().to_string()
    }
}

pub fn bold(s: impl AsRef<str>) -> String {
    paint("1", s)
}
pub fn dim(s: impl AsRef<str>) -> String {
    paint("2", s)
}
pub fn green(s: impl AsRef<str>) -> String {
    paint("32", s)
}
pub fn yellow(s: impl AsRef<str>) -> String {
    paint("33", s)
}
pub fn red(s: impl AsRef<str>) -> String {
    paint("31", s)
}
pub fn cyan(s: impl AsRef<str>) -> String {
    paint("36", s)
}

/// `tool@version`, highlighted.
pub fn tv(tool: &str, version: &str) -> String {
    format!("{}{}", paint("1;36", tool), paint("36", format!("@{}", version)))
}

/// A path or command the person may copy, highlighted.
pub fn code(s: impl AsRef<str>) -> String {
    paint("1;34", s)
}

pub fn ok_sym() -> String {
    green(if unicode() { "✔" } else { "√" })
}
pub fn warn_sym() -> String {
    yellow(if unicode() { "⚠" } else { "!" })
}
pub fn err_sym() -> String {
    red(if unicode() { "✗" } else { "×" })
}

/// The "dev" at the start of every message.
pub fn prefix() -> String {
    paint("1;35", crate::util::NAME)
}

/// Prints one message line on stderr, clearing a spinner line first if one is showing.
pub fn line(text: &str) {
    let mut st = SPIN.lock().unwrap_or_else(|e| e.into_inner());
    let mut err = std::io::stderr().lock();
    if st.drawn {
        let _ = write!(err, "\r\x1b[2K");
        st.drawn = false;
    }
    let _ = writeln!(err, "{}", text);
    let _ = err.flush();
}

pub fn info(msg: &str) {
    line(&format!("{} {}", prefix(), msg));
}
pub fn warn(msg: &str) {
    line(&format!("{} {} {}", prefix(), paint("1;33", "WARN "), msg));
}
pub fn error(msg: &str) {
    line(&format!("{} {} {}", prefix(), paint("1;31", "ERROR"), msg));
}
pub fn success(msg: &str) {
    line(&format!("{} {} {}", prefix(), ok_sym(), msg));
}
pub fn failure(msg: &str) {
    line(&format!("{} {} {}", prefix(), err_sym(), msg));
}

/// Cuts a message to fit on one terminal line (counting characters, ignoring colour codes).
pub fn fit(msg: &str, max: usize) -> String {
    let mut out = String::new();
    let mut visible = 0;
    let mut chars = msg.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            out.push(c);
            for d in chars.by_ref() {
                out.push(d);
                if d.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        if visible + 1 >= max {
            out.push_str(if unicode() { "…" } else { "." });
            if color() {
                out.push_str("\x1b[0m");
            }
            return out;
        }
        out.push(c);
        visible += 1;
    }
    out
}

/// `{% if total %}{{ bytes(total=false, hide_complete=true) }} {{ eta(hide_complete=true) }}
/// {{ progress_bar(width=20, hide_complete=true) }}{% endif %}` (0x14c8963ae): without a total
/// only the bytes so far; once complete, nothing.
pub fn progress_text(done: u64, total: Option<u64>, elapsed: Duration) -> String {
    match total {
        None => format!(" {}", human_bytes(done)),
        Some(t) if done >= t => String::new(),
        Some(t) => {
            let secs = elapsed.as_secs_f64();
            let eta = if done > 0 && secs > 0.5 {
                let rate = done as f64 / secs;
                format!(" {}", human_secs(((t - done) as f64 / rate).ceil() as u64))
            } else {
                String::new()
            };
            format!(" {}{} {}", human_bytes(done), eta, progress_bar(done, t, BAR_WIDTH))
        }
    }
}

pub fn progress_bar(done: u64, total: u64, width: usize) -> String {
    let filled = ((done.min(total) as f64 / total.max(1) as f64) * width as f64) as usize;
    let mut s = String::from(BAR_LEFT);
    for i in 0..width {
        s.push_str(if i < filled {
            BAR_FILL
        } else if i == filled {
            BAR_HEAD
        } else {
            BAR_EMPTY
        });
    }
    s.push_str(BAR_RIGHT);
    s
}

fn human_secs(s: u64) -> String {
    if s >= 3600 {
        format!("{}h{:02}m", s / 3600, (s % 3600) / 60)
    } else if s >= 60 {
        format!("{}m{:02}s", s / 60, s % 60)
    } else {
        format!("{}s", s)
    }
}

fn human_bytes(n: u64) -> String {
    let n = n as f64;
    if n >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} GiB", n / 1024.0 / 1024.0 / 1024.0)
    } else if n >= 1024.0 * 1024.0 {
        format!("{:.1} MiB", n / 1024.0 / 1024.0)
    } else if n >= 1024.0 {
        format!("{:.0} KiB", n / 1024.0)
    } else {
        format!("{} B", n as u64)
    }
}

/// A spinner on stderr while a slow step runs (download, unpack, install, settings).
/// Off a terminal the step is printed once as a normal line instead. A spinner started while
/// another is running only changes its message, and gives it back when it ends.
pub struct Spinner {
    stop: Option<Arc<AtomicBool>>,
    handle: Option<JoinHandle<()>>,
    previous: Option<String>,
    watch: Arc<Mutex<Option<(PathBuf, Option<u64>)>>>,
    started: Instant,
    done: bool,
    announce: bool,
}

impl Spinner {
    pub fn start(msg: impl Into<String>) -> Spinner {
        Spinner::new(msg.into(), true)
    }

    /// Like `start`, but prints nothing when there is no terminal (for short lookups).
    pub fn transient(msg: impl Into<String>) -> Spinner {
        Spinner::new(msg.into(), false)
    }

    fn new(msg: String, announce: bool) -> Spinner {
        let watch = Arc::new(Mutex::new(None));
        let mut sp = Spinner { stop: None, handle: None, previous: None, watch: watch.clone(), started: Instant::now(), done: false, announce };
        if !spinners() {
            if announce && !quiet() {
                info(&msg);
            }
            sp.announce = announce;
            return sp;
        }
        let mut st = SPIN.lock().unwrap_or_else(|e| e.into_inner());
        if st.active {
            sp.previous = Some(std::mem::replace(&mut st.msg, msg));
            return sp;
        }
        st.active = true;
        st.msg = msg;
        drop(st);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let started = sp.started;
        sp.handle = Some(std::thread::spawn(move || {
            let frames = if unicode() { ARC_FRAMES } else { ASCII_FRAMES };
            let mut i = 0usize;
            while !flag.load(Ordering::SeqCst) {
                {
                    let mut st = SPIN.lock().unwrap_or_else(|e| e.into_inner());
                    let mut extra = String::new();
                    if let Some((p, total)) = watch.lock().ok().and_then(|w| w.clone()) {
                        if let Ok(m) = std::fs::metadata(&p) {
                            extra = progress_text(m.len(), total, started.elapsed());
                        }
                    }
                    if extra.is_empty() {
                        let secs = started.elapsed().as_secs();
                        if secs >= 2 {
                            extra = format!(" {}s", secs);
                        }
                    }
                    // Template 0x14c8963ae: prefix, message, [bytes eta bar], spinner last.
                    let text = format!("{} {}{} {}", prefix(), st.msg, dim(extra), cyan(frames[i % frames.len()]));
                    let mut err = std::io::stderr().lock();
                    let _ = write!(err, "\r\x1b[2K{}", fit(&text, width().saturating_sub(1)));
                    let _ = err.flush();
                    st.drawn = true;
                }
                i += 1;
                std::thread::sleep(Duration::from_millis(FRAME_MS));
            }
        }));
        sp.stop = Some(stop);
        sp
    }

    /// Shows the size of a file being written (a download) next to the message; with its total
    /// size known, also the time left and a progress bar.
    pub fn watch_file(&self, p: PathBuf, total: Option<u64>) {
        if let Ok(mut w) = self.watch.lock() {
            *w = Some((p, total.filter(|t| *t > 0)));
        }
    }

    pub fn set_message(&self, msg: impl Into<String>) {
        let msg = msg.into();
        if self.stop.is_none() && self.previous.is_none() {
            if self.announce && !quiet() && crate::util::verbose() {
                info(&msg);
            }
            return;
        }
        if let Ok(mut st) = SPIN.lock() {
            st.msg = msg;
        }
        if let Ok(mut w) = self.watch.lock() {
            *w = None;
        }
    }

    fn end(&mut self) {
        if self.done {
            return;
        }
        self.done = true;
        if let Some(prev) = self.previous.take() {
            if let Ok(mut st) = SPIN.lock() {
                st.msg = prev;
            }
            return;
        }
        if let Some(stop) = self.stop.take() {
            stop.store(true, Ordering::SeqCst);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
            let mut st = SPIN.lock().unwrap_or_else(|e| e.into_inner());
            if st.drawn {
                let mut err = std::io::stderr().lock();
                let _ = write!(err, "\r\x1b[2K");
                let _ = err.flush();
                st.drawn = false;
            }
            st.active = false;
        }
    }

    /// Ends with "✔ msg" (and how long it took when it was slow).
    pub fn ok(mut self, msg: impl AsRef<str>) {
        let secs = self.started.elapsed().as_secs_f32();
        self.end();
        if quiet() {
            return;
        }
        if secs >= 1.0 {
            success(&format!("{} {}", msg.as_ref(), dim(format!("({:.1}s)", secs))));
        } else {
            success(msg.as_ref());
        }
    }

    /// Ends with "✗ msg".
    pub fn fail(mut self, msg: impl AsRef<str>) {
        self.end();
        failure(msg.as_ref());
    }

    /// Ends without printing anything.
    pub fn clear(mut self) {
        self.end();
    }
}

impl Drop for Spinner {
    fn drop(&mut self) {
        self.end();
    }
}

fn quiet() -> bool {
    std::env::var("DEV_QUIET").map(|v| v == "1").unwrap_or(false)
}

/// Asks for a line of text; Enter keeps `default`. None when there is no answer (or no terminal
/// and no default).
pub fn ask(question: &str, default: Option<&str>) -> Option<String> {
    use std::io::BufRead;
    if !std::io::stdin().is_terminal() {
        return default.map(String::from);
    }
    match default {
        Some(d) => eprint!("{} {} {}: ", prefix(), bold(question), dim(format!("[{}]", d))),
        None => eprint!("{} {}: ", prefix(), bold(question)),
    }
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    if std::io::stdin().lock().read_line(&mut answer).ok()? == 0 {
        return default.map(String::from);
    }
    let a = answer.trim();
    if a.is_empty() {
        default.map(String::from)
    } else {
        Some(a.to_string())
    }
}

/// Asks the person to pick one of several items by number. None when nothing is chosen or
/// there is no terminal to ask on.
pub fn choose(question: &str, items: &[String]) -> Option<usize> {
    use std::io::BufRead;
    if items.is_empty() {
        return None;
    }
    for (i, it) in items.iter().enumerate() {
        line(&format!("  {} {}", paint("1;36", format!("{:>2})", i + 1)), it));
    }
    if !std::io::stdin().is_terminal() {
        return None;
    }
    loop {
        eprint!("{} {} [1-{}, Enter cancels]: ", prefix(), bold(question), items.len());
        let _ = std::io::stderr().flush();
        let mut answer = String::new();
        if std::io::stdin().lock().read_line(&mut answer).ok()? == 0 {
            return None;
        }
        let a = answer.trim();
        if a.is_empty() || a.eq_ignore_ascii_case("q") {
            return None;
        }
        match a.parse::<usize>() {
            Ok(n) if n >= 1 && n <= items.len() => return Some(n - 1),
            _ => line(&format!("{} {} type a number from 1 to {}", prefix(), warn_sym(), items.len())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let v: Vec<(String, String)> = vars.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        move |k: &str| v.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone())
    }

    #[test]
    fn colour_rules() {
        assert!(decide_color(&with(&[]), true));
        assert!(!decide_color(&with(&[]), false));
        assert!(!decide_color(&with(&[("NO_COLOR", "1")]), true));
        assert!(decide_color(&with(&[("NO_COLOR", "")]), true));
        assert!(decide_color(&with(&[("CLICOLOR_FORCE", "1")]), false));
        // CLICOLOR_FORCE wins over NO_COLOR, and even an empty value forces (FUN_148cc4670).
        assert!(decide_color(&with(&[("CLICOLOR_FORCE", "1"), ("NO_COLOR", "1")]), false));
        assert!(decide_color(&with(&[("CLICOLOR_FORCE", "")]), false));
        assert!(!decide_color(&with(&[("CLICOLOR_FORCE", "0")]), false));
        assert!(!decide_color(&with(&[("CLICOLOR", "0")]), true));
        // Any other CLICOLOR doesn't force colours into a pipe.
        assert!(!decide_color(&with(&[("CLICOLOR", "1")]), false));
        assert!(!decide_color(&with(&[("TERM", "dumb")]), true));
        for v in ["0", "n", "No", "OFF", "false", "never"] {
            assert!(!decide_color(&with(&[("DEV_COLOR", v)]), true), "{}", v);
        }
        assert!(decide_color(&with(&[("DEV_COLOR", "yes")]), true));
        assert!(!decide_color(&with(&[("DEV_COLOR", "yes")]), false));
        assert!(decide_color(&with(&[("DEV_COLOR", "always")]), false));
    }

    #[test]
    fn fitting() {
        assert_eq!(fit("abc", 10), "abc");
        assert_eq!(fit("abcdefghij", 5).chars().count(), 5);
        assert_eq!(human_bytes(2048), "2 KiB");
        assert_eq!(human_bytes(3 * 1024 * 1024), "3.0 MiB");
        assert_eq!(progress_bar(0, 100, 20), "[>                   ]");
        assert_eq!(progress_bar(50, 100, 20), "[==========>         ]");
        assert_eq!(progress_bar(100, 100, 4), "[====]");
        assert_eq!(progress_text(10, Some(10), Duration::from_secs(1)), "");
        assert_eq!(progress_text(2048, None, Duration::from_secs(1)), " 2 KiB");
        assert!(progress_text(512, Some(1024), Duration::from_secs(2)).ends_with("[==========>         ]"));
    }
}
