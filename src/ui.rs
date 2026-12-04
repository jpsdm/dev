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
    const STD_INPUT_HANDLE: u32 = -10i32 as u32;
    const ENABLE_PROCESSED_INPUT: u32 = 0x0001;
    const ENABLE_LINE_INPUT: u32 = 0x0002;
    const ENABLE_ECHO_INPUT: u32 = 0x0004;
    const ENABLE_VIRTUAL_TERMINAL_INPUT: u32 = 0x0200;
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
        fn FlushConsoleInputBuffer(h: Handle) -> i32;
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

    pub fn height() -> Option<usize> {
        unsafe {
            let h = GetStdHandle(STD_ERROR_HANDLE);
            let mut info = BufferInfo::default();
            if h.is_null() || GetConsoleScreenBufferInfo(h, &mut info) == 0 {
                return None;
            }
            let r = info.window.bottom - info.window.top + 1;
            (r > 0).then_some(r as usize)
        }
    }

    /// Key-by-key input: no line editing, echo or Ctrl+C signal; keys arrive as VT sequences.
    /// Returns the old mode.
    pub fn raw_input() -> Option<u32> {
        unsafe {
            let h = GetStdHandle(STD_INPUT_HANDLE);
            let mut old = 0u32;
            if h.is_null() || h as isize == -1 || GetConsoleMode(h, &mut old) == 0 {
                return None;
            }
            let mode = (old & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT)) | ENABLE_VIRTUAL_TERMINAL_INPUT;
            if SetConsoleMode(h, mode) == 0 {
                return None;
            }
            // Keys typed before the list appeared would act on it unseen: drop them.
            FlushConsoleInputBuffer(h);
            Some(old)
        }
    }

    pub fn restore_input(old: u32) {
        unsafe {
            let h = GetStdHandle(STD_INPUT_HANDLE);
            if !h.is_null() {
                SetConsoleMode(h, old);
            }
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

    pub fn height() -> Option<usize> {
        let mut ws = WinSize::default();
        let r = unsafe { ioctl(2, TIOCGWINSZ, &mut ws as *mut WinSize) };
        (r == 0 && ws.rows > 0).then_some(ws.rows as usize)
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


/// Terminal rows: LINES, then the console's own size, then 24.
pub fn height() -> usize {
    if let Some(c) = env("LINES").and_then(|c| c.trim().parse::<usize>().ok()).filter(|c| *c > 5) {
        return c;
    }
    #[cfg(windows)]
    let h = win::height();
    #[cfg(unix)]
    let h = unix_size::height();
    #[cfg(not(any(windows, unix)))]
    let h: Option<usize> = None;
    h.unwrap_or(24)
}

/// Key-by-key input without echo (for the picker); the old mode comes back when dropped.
pub struct RawMode {
    #[cfg(windows)]
    old: u32,
    #[cfg(unix)]
    saved: String,
}

impl RawMode {
    pub fn enter() -> Option<RawMode> {
        if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() || !enable_vt() {
            return None;
        }
        #[cfg(windows)]
        {
            win::raw_input().map(|old| RawMode { old })
        }
        #[cfg(unix)]
        {
            let tty = || std::fs::File::open("/dev/tty").ok();
            let out = std::process::Command::new("stty").arg("-g").stdin(tty()?).output().ok()?;
            let saved = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !out.status.success() || saved.is_empty() {
                return None;
            }
            let ok = std::process::Command::new("stty")
                .args(["-icanon", "-echo", "-isig", "-ixon", "min", "1", "time", "0"])
                .stdin(tty()?)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            ok.then_some(RawMode { saved })
        }
        #[cfg(not(any(windows, unix)))]
        {
            None
        }
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        #[cfg(windows)]
        win::restore_input(self.old);
        #[cfg(unix)]
        if let Ok(tty) = std::fs::File::open("/dev/tty") {
            let _ = std::process::Command::new("stty").arg(&self.saved).stdin(tty).status();
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Key {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Space,
    Enter,
    Backspace,
    Escape,
    Cancel,
    ToggleAll,
    Char(char),
}

/// Turns what the terminal sent into keys (VT sequences on every platform).
pub fn parse_keys(input: &str) -> Vec<Key> {
    let mut keys = vec![];
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        match c {
            '\x1b' => {
                if i < chars.len() && (chars[i] == '[' || chars[i] == 'O') {
                    let mut j = i + 1;
                    let mut seq = String::new();
                    while j < chars.len() {
                        seq.push(chars[j]);
                        j += 1;
                        if chars[j - 1].is_ascii_alphabetic() || chars[j - 1] == '~' {
                            break;
                        }
                    }
                    i = j;
                    match seq.as_str() {
                        "A" => keys.push(Key::Up),
                        "B" => keys.push(Key::Down),
                        "D" => keys.push(Key::PageUp),
                        "C" => keys.push(Key::PageDown),
                        "5~" => keys.push(Key::PageUp),
                        "6~" => keys.push(Key::PageDown),
                        "H" | "1~" | "7~" => keys.push(Key::Home),
                        "F" | "4~" | "8~" => keys.push(Key::End),
                        _ => {}
                    }
                } else {
                    keys.push(Key::Escape);
                }
            }
            '\r' | '\n' => keys.push(Key::Enter),
            ' ' => keys.push(Key::Space),
            '\x7f' | '\x08' => keys.push(Key::Backspace),
            '\x03' => keys.push(Key::Cancel),
            '\x01' => keys.push(Key::ToggleAll),
            c if !c.is_control() => keys.push(Key::Char(c)),
            _ => {}
        }
    }
    keys
}

/// The picker's state, kept apart from the terminal so it can be tested.
pub struct Picker {
    pub labels: Vec<String>,
    pub chosen: Vec<bool>,
    pub filter: String,
    pub cursor: usize,
    pub top: usize,
}

impl Picker {
    pub fn new(labels: Vec<String>) -> Picker {
        let n = labels.len();
        Picker { labels, chosen: vec![false; n], filter: String::new(), cursor: 0, top: 0 }
    }

    /// Indexes of the items the filter lets through.
    pub fn visible(&self) -> Vec<usize> {
        let f = self.filter.to_lowercase();
        (0..self.labels.len()).filter(|i| f.is_empty() || self.labels[*i].to_lowercase().contains(&f)).collect()
    }

    /// Applies one key; Some(true) = done, Some(false) = cancelled.
    pub fn key(&mut self, k: Key, page: usize) -> Option<bool> {
        let vis = self.visible();
        let last = vis.len().saturating_sub(1);
        match k {
            Key::Up => self.cursor = if self.cursor == 0 { last } else { self.cursor - 1 },
            Key::Down => self.cursor = if self.cursor >= last { 0 } else { self.cursor + 1 },
            Key::PageUp => self.cursor = self.cursor.saturating_sub(page),
            Key::PageDown => self.cursor = (self.cursor + page).min(last),
            Key::Home => self.cursor = 0,
            Key::End => self.cursor = last,
            Key::Space => {
                if let Some(&i) = vis.get(self.cursor) {
                    self.chosen[i] = !self.chosen[i];
                }
            }
            Key::ToggleAll => {
                let all = vis.iter().all(|&i| self.chosen[i]);
                for &i in &vis {
                    self.chosen[i] = !all;
                }
            }
            Key::Enter => {
                // Enter with nothing marked takes the item under the cursor.
                if !self.chosen.iter().any(|c| *c) {
                    match vis.get(self.cursor) {
                        Some(&i) => self.chosen[i] = true,
                        None => return None,
                    }
                }
                return Some(true);
            }
            // demand's multiselect: "esc clear filter" while there is a filter; mise's picker:
            // "Esc cancel" otherwise.
            Key::Escape if !self.filter.is_empty() => {
                self.filter.clear();
                self.cursor = 0;
            }
            Key::Escape | Key::Cancel => return Some(false),
            Key::Backspace => {
                self.filter.pop();
                self.cursor = 0;
            }
            Key::Char(c) => {
                self.filter.push(c);
                self.cursor = 0;
            }
        }
        let n = self.visible().len();
        if n == 0 {
            self.cursor = 0;
        } else if self.cursor >= n {
            self.cursor = n - 1;
        }
        if self.cursor < self.top {
            self.top = self.cursor;
        } else if self.cursor >= self.top + page {
            self.top = self.cursor + 1 - page;
        }
        None
    }

    pub fn selected(&self) -> Vec<usize> {
        (0..self.labels.len()).filter(|i| self.chosen[*i]).collect()
    }
}

/// mise's picker (FUN_147debec0, crates\mise-interactive-config\src\picker.rs) shows the
/// console's window rows (Bottom - Top) minus 5 items, none under 6 rows; dev keeps at least 3.
pub fn picker_rows(window_rows: usize) -> usize {
    window_rows.saturating_sub(6).max(3)
}
/// Strings of mise's picker: 0x14c808b20, 0x14c808b2d, 0x14c808b3d.
pub const FILTER_LABEL: &str = "Filter: ";
pub const MORE_ABOVE: &str = "  ↑ more above";
pub const MORE_BELOW: &str = "  ↓ more below";
/// Help items are joined like demand's ("confirm • ", 0x14abd9720).
pub const HELP_SEPARATOR: &str = " • ";

/// The help line: mise's picker wording ("Type to filter • ↑/↓ select • Enter add • Esc cancel",
/// 0x14c808b4d) with demand's multiselect keys (toggle, toggle all, prev/next page only when there
/// are several pages, "esc clear filter" while filtering — FUN_147381260).
pub fn picker_help(filtering: bool, pages: bool) -> String {
    let mut items = vec!["Type to filter", "↑/↓ select"];
    if pages {
        items.push("←/→ page");
    }
    items.extend(["Space mark", "Ctrl+A mark all", "Enter install"]);
    items.push(if filtering { "Esc clear filter" } else { "Esc cancel" });
    items.join(HELP_SEPARATOR)
}

/// Lets the person mark several items with the arrow keys and Space, then Enter. Typing filters
/// the list. `details` are shown dimmed after each label. None when cancelled. Without a terminal
/// that can do this, falls back to typing numbers or names.
pub fn multi_select(title: &str, labels: &[String], details: &[String]) -> Option<Vec<usize>> {
    use std::io::Read;
    if labels.is_empty() {
        return None;
    }
    let raw = match RawMode::enter() {
        Some(r) => r,
        None => return multi_select_typed(title, labels, details),
    };
    let mut p = Picker::new(labels.to_vec());
    let page = picker_rows(height()).min(labels.len());
    // title, filter, "more above", the rows, "more below", help
    let lines = page + 5;
    let w = width().saturating_sub(1).max(20);
    let mut err = std::io::stderr();
    let _ = write!(err, "\x1b[?25l");
    let mut first = true;
    let result = loop {
        let vis = p.visible();
        let mut frame = String::new();
        if !first {
            frame.push_str(&format!("\x1b[{}F", lines));
        }
        first = false;
        let count = p.selected().len();
        let marked = if count > 0 { format!(" {}", green(format!("({} marked)", count))) } else { String::new() };
        frame.push_str(&format!("\x1b[2K{} {}{}\n", prefix(), bold(title), marked));
        // "Filter: " then the text and a reversed space as the cursor (0x14c808b20, 0x14c808b28).
        frame.push_str(&format!("\x1b[2K  {}{}{}\n", bold(FILTER_LABEL), cyan(&p.filter), paint("7", " ")));
        frame.push_str("\x1b[2K");
        if p.top > 0 {
            frame.push_str(&dim(MORE_ABOVE));
        }
        frame.push('\n');
        for row in 0..page {
            frame.push_str("\x1b[2K");
            if let Some(&i) = vis.get(p.top + row) {
                let here = p.top + row == p.cursor;
                let mark = if p.chosen[i] { green(if unicode() { "◉" } else { "[x]" }) } else { dim(if unicode() { "○" } else { "[ ]" }) };
                let pointer = if here { cyan(">") } else { " ".to_string() };
                let label = if here { paint("1;32", &labels[i]) } else { labels[i].clone() };
                let detail = details.get(i).map(|d| format!("  {}", dim(d))).unwrap_or_default();
                frame.push_str(&fit(&format!(" {} {} {}{}", pointer, mark, label, detail), w));
            } else if row == 0 && vis.is_empty() {
                frame.push_str(&dim("  nothing matches"));
            }
            frame.push('\n');
        }
        frame.push_str("\x1b[2K");
        if p.top + page < vis.len() {
            frame.push_str(&dim(MORE_BELOW));
        }
        frame.push('\n');
        frame.push_str(&format!("\x1b[2K  {}\n", fit(&dim(picker_help(!p.filter.is_empty(), vis.len() > page)), w)));
        let _ = write!(err, "{}", frame);
        let _ = err.flush();
        // Wait for keys.
        let mut buf = [0u8; 64];
        let n = match std::io::stdin().read(&mut buf) {
            Ok(0) | Err(_) => break None,
            Ok(n) => n,
        };
        if let Some(trace) = env("DEV_PICKER_TRACE") {
            use std::io::Write as _;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(trace) {
                let _ = writeln!(f, "{:?}", String::from_utf8_lossy(&buf[..n]));
            }
        }
        let mut done = None;
        for k in parse_keys(&String::from_utf8_lossy(&buf[..n])) {
            if let Some(d) = p.key(k, page) {
                done = Some(d);
                break;
            }
        }
        match done {
            Some(true) => break Some(p.selected()),
            Some(false) => break None,
            None => {}
        }
    };
    // Wipe the picker and give the cursor back.
    let _ = write!(err, "\x1b[{}F\x1b[J\x1b[?25h", lines);
    let _ = err.flush();
    drop(raw);
    result
}

/// The picker without key-by-key input: a numbered list, then numbers or names on one line.
fn multi_select_typed(title: &str, labels: &[String], details: &[String]) -> Option<Vec<usize>> {
    use std::io::BufRead;
    if !std::io::stdin().is_terminal() {
        return None;
    }
    line(&format!("{} {}", prefix(), bold(title)));
    for (i, l) in labels.iter().enumerate() {
        let d = details.get(i).map(|d| format!("  {}", dim(d))).unwrap_or_default();
        line(&format!("  {} {}{}", paint("1;36", format!("{:>3})", i + 1)), l, d));
    }
    eprint!("{} {} ", prefix(), bold("Numbers or names, separated by spaces or commas (Enter cancels):"));
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).ok()?;
    let picked = pick_typed(&answer, labels);
    (!picked.is_empty()).then_some(picked)
}

/// "1 3, JetBrainsMono" → item indexes (numbers are 1-based; names any case).
pub fn pick_typed(answer: &str, labels: &[String]) -> Vec<usize> {
    let mut out = vec![];
    for w in answer.split(|c: char| c == ',' || c.is_whitespace()).filter(|w| !w.is_empty()) {
        let hit = match w.parse::<usize>() {
            Ok(n) if n >= 1 && n <= labels.len() => Some(n - 1),
            _ => labels.iter().position(|l| l.eq_ignore_ascii_case(w)),
        };
        if let Some(i) = hit {
            if !out.contains(&i) {
                out.push(i);
            }
        }
    }
    out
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
    fn keys_and_picker() {
        assert_eq!(parse_keys("\x1b[A\x1b[B \r"), vec![Key::Up, Key::Down, Key::Space, Key::Enter]);
        assert_eq!(parse_keys("\x1b"), vec![Key::Escape]);
        assert_eq!(parse_keys("ab\x7f\x01\x1b[6~\x1bOA"), vec![Key::Char('a'), Key::Char('b'), Key::Backspace, Key::ToggleAll, Key::PageDown, Key::Up]);
        let mut p = Picker::new(vec!["FiraCode".into(), "Hack".into(), "JetBrainsMono".into(), "FiraMono".into()]);
        assert_eq!(p.key(Key::Down, 3), None);
        assert_eq!(p.key(Key::Space, 3), None);
        assert_eq!(p.selected(), vec![1]);
        for c in "fira".chars() {
            p.key(Key::Char(c), 3);
        }
        assert_eq!(p.visible(), vec![0, 3]);
        p.key(Key::ToggleAll, 3);
        assert_eq!(p.selected(), vec![0, 1, 3]);
        p.key(Key::Up, 3);
        assert_eq!(p.cursor, 1);
        assert_eq!(p.key(Key::Enter, 3), Some(true));
        let mut q = Picker::new(vec!["A".into(), "B".into()]);
        q.key(Key::Down, 2);
        assert_eq!(q.key(Key::Enter, 2), Some(true));
        assert_eq!(q.selected(), vec![1]);
        assert_eq!(Picker::new(vec!["A".into()]).key(Key::Escape, 1), Some(false));
        // Esc first clears a filter, then cancels; Ctrl+C always cancels.
        let mut r = Picker::new(vec!["Hack".into(), "Meslo".into()]);
        r.key(Key::Char('m'), 2);
        assert_eq!(r.key(Key::Escape, 2), None);
        assert_eq!(r.filter, "");
        assert_eq!(r.key(Key::Escape, 2), Some(false));
        r.key(Key::Char('h'), 2);
        assert_eq!(r.key(Key::Cancel, 2), Some(false));
        assert_eq!(parse_keys("\x1b[D\x1b[C\x03"), vec![Key::PageUp, Key::PageDown, Key::Cancel]);
        assert_eq!(picker_rows(30), 24);
        assert_eq!(picker_rows(5), 3);
        assert_eq!(picker_help(false, false), "Type to filter • ↑/↓ select • Space mark • Ctrl+A mark all • Enter install • Esc cancel");
        assert!(picker_help(true, true).contains("←/→ page • ") && picker_help(true, true).ends_with("Esc clear filter"));
        let labels: Vec<String> = vec!["Hack".into(), "FiraCode".into(), "Meslo".into()];
        assert_eq!(pick_typed("3, firacode 1 9 x", &labels), vec![2, 1, 0]);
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
