//! The input source (#57): Japanese and other input methods are turned
//! off when Insert mode or the command line is left, so that the keys typed
//! in Normal mode are commands rather than text to convert, and when Insert
//! mode is entered, so that it always starts in the alphanumeric source
//! ('imeauto'). Bringing back the source last used in Insert mode
//! ('imerestore') was taken out (2026-11-27): one source was kept for all
//! the buffers, so going into Insert mode in another file came back in
//! Japanese, which the person found confusing.
//!
//! Only the screen's loop (`main.rs`) calls this, never `--embed` or
//! `--headless`. Nothing is done before one of the options is used: the
//! macOS framework is loaded (dlopen) the first time a source is read or
//! selected, and the thread for 'imecmd' is made when it first runs.

use std::sync::mpsc::{self, Sender};

use crate::editor::Mode;
use crate::settings::Settings;

/// Keys typed in this mode are text.
fn typing(m: Mode) -> bool {
    matches!(m, Mode::Insert | Mode::Replace)
}

/// Keys typed in this mode are commands (Normal and Visual mode).
fn commands(m: Mode) -> bool {
    !typing(m) && m != Mode::Command
}

/// What the screen's loop keeps between keys.
#[derive(Default)]
pub struct Ime {
    /// The thread that runs 'imecmd', once it has run.
    cmd: Option<Sender<String>>,
}

impl Ime {
    /// The mode went from `before` to `after` (by a key, or by an agent).
    pub fn mode_changed(&mut self, set: &Settings, before: Mode, after: Mode) {
        if before == after || !set.imeauto {
            return;
        }
        // Into Normal or Visual mode, and into Insert or Replace mode: the
        // alphanumeric source. Not into the command line (a search may be
        // typed in Japanese).
        if (commands(after) && !commands(before)) || (typing(after) && !typing(before)) {
            self.switch(set, &set.imeabc);
        }
    }

    /// At start-up, and when the terminal gets the focus back: the person
    /// may have turned the input method on elsewhere.
    pub fn refresh(&mut self, set: &Settings, mode: Mode) {
        if set.imeauto && commands(mode) {
            self.switch(set, &set.imeabc);
        }
    }

    fn switch(&mut self, set: &Settings, id: &str) {
        if set.imecmd.is_empty() {
            source::select(id);
        } else {
            let cmd = command(&set.imecmd, id);
            self.run(cmd);
        }
    }

    /// Run `cmd` on a thread of its own: a slow command never holds up the
    /// keys. Commands that came meanwhile: only the last one counts.
    fn run(&mut self, cmd: String) {
        let tx = self.cmd.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<String>();
            std::thread::spawn(move || {
                while let Ok(mut cmd) = rx.recv() {
                    while let Ok(c) = rx.try_recv() {
                        cmd = c;
                    }
                    let shell = std::env::var("SHELL").unwrap_or_else(|_| "sh".into());
                    // Its output would land on the screen.
                    let _ = std::process::Command::new(shell)
                        .arg("-c")
                        .arg(&cmd)
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status();
                }
            });
            tx
        });
        let _ = tx.send(cmd);
    }
}

/// 'imecmd' for switching to `id`: `%s` is the id (quoted for the shell);
/// without `%s` the command is run as it is (it names the source itself).
fn command(imecmd: &str, id: &str) -> String {
    imecmd.replace("%s", &format!("'{}'", id.replace('\'', r"'\''")))
}

/// The id of the input source in use now (macOS; None elsewhere).
pub fn current() -> Option<String> {
    source::current()
}

#[cfg(target_os = "macos")]
mod source {
    //! HIToolbox's Text Input Source Services, loaded at run time so that
    //! neither start-up nor `--embed` pays for the framework.
    use std::ffi::{c_char, c_int, c_long, c_void, CStr, CString};
    use std::sync::OnceLock;

    type Ref = *const c_void;

    extern "C" {
        fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
        fn pthread_main_np() -> c_int;
    }

    const RTLD_LAZY: c_int = 1;
    const RTLD_LOCAL: c_int = 4;
    const UTF8: u32 = 0x0800_0100;

    struct Tis {
        copy_current: unsafe extern "C" fn() -> Ref,
        property: unsafe extern "C" fn(Ref, Ref) -> Ref,
        create_list: unsafe extern "C" fn(Ref, u8) -> Ref,
        select: unsafe extern "C" fn(Ref) -> i32,
        /// `kTISPropertyInputSourceID`.
        id_key: Ref,
        string: unsafe extern "C" fn(Ref, *const c_char, u32) -> Ref,
        get_string: unsafe extern "C" fn(Ref, *mut c_char, c_long, u32) -> u8,
        dict: unsafe extern "C" fn(Ref, *const Ref, *const Ref, c_long, Ref, Ref) -> Ref,
        key_callbacks: Ref,
        value_callbacks: Ref,
        count: unsafe extern "C" fn(Ref) -> c_long,
        at: unsafe extern "C" fn(Ref, c_long) -> Ref,
        release: unsafe extern "C" fn(Ref),
        /// `CFRunLoopRunInMode`: see `current`.
        run_loop: unsafe extern "C" fn(Ref, f64, u8) -> i32,
        /// `kCFRunLoopDefaultMode`.
        default_mode: Ref,
    }

    // Functions and constants of system frameworks, never unloaded.
    unsafe impl Send for Tis {}
    unsafe impl Sync for Tis {}

    /// The framework, loaded the first time; None if it cannot be. Only on
    /// the main thread: since macOS 14 these functions abort the process
    /// when called from another one.
    fn tis() -> Option<&'static Tis> {
        static TIS: OnceLock<Option<Tis>> = OnceLock::new();
        if unsafe { pthread_main_np() } == 0 {
            return None;
        }
        TIS.get_or_init(|| unsafe { load() }).as_ref()
    }

    unsafe fn load() -> Option<Tis> {
        let open = |path: &CStr| {
            let h = dlopen(path.as_ptr(), RTLD_LAZY | RTLD_LOCAL);
            (!h.is_null()).then_some(h)
        };
        let hi = open(c"/System/Library/Frameworks/Carbon.framework/Frameworks/HIToolbox.framework/HIToolbox")?;
        let cf = open(c"/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")?;
        let sym = |h: *mut c_void, name: &CStr| {
            let p = dlsym(h, name.as_ptr());
            (!p.is_null()).then_some(p)
        };
        macro_rules! func {
            ($h:expr, $name:literal, $t:ty) => {
                std::mem::transmute::<*mut c_void, $t>(sym($h, $name)?)
            };
        }
        Some(Tis {
            copy_current: func!(hi, c"TISCopyCurrentKeyboardInputSource", unsafe extern "C" fn() -> Ref),
            property: func!(hi, c"TISGetInputSourceProperty", unsafe extern "C" fn(Ref, Ref) -> Ref),
            create_list: func!(hi, c"TISCreateInputSourceList", unsafe extern "C" fn(Ref, u8) -> Ref),
            select: func!(hi, c"TISSelectInputSource", unsafe extern "C" fn(Ref) -> i32),
            id_key: *(sym(hi, c"kTISPropertyInputSourceID")? as *const Ref),
            string: func!(cf, c"CFStringCreateWithCString", unsafe extern "C" fn(Ref, *const c_char, u32) -> Ref),
            get_string: func!(cf, c"CFStringGetCString", unsafe extern "C" fn(Ref, *mut c_char, c_long, u32) -> u8),
            dict: func!(cf, c"CFDictionaryCreate", unsafe extern "C" fn(Ref, *const Ref, *const Ref, c_long, Ref, Ref) -> Ref),
            key_callbacks: sym(cf, c"kCFTypeDictionaryKeyCallBacks")? as Ref,
            value_callbacks: sym(cf, c"kCFTypeDictionaryValueCallBacks")? as Ref,
            count: func!(cf, c"CFArrayGetCount", unsafe extern "C" fn(Ref) -> c_long),
            at: func!(cf, c"CFArrayGetValueAtIndex", unsafe extern "C" fn(Ref, c_long) -> Ref),
            release: func!(cf, c"CFRelease", unsafe extern "C" fn(Ref)),
            run_loop: func!(cf, c"CFRunLoopRunInMode", unsafe extern "C" fn(Ref, f64, u8) -> i32),
            default_mode: *(sym(cf, c"kCFRunLoopDefaultMode")? as *const Ref),
        })
    }

    /// The framework and every symbol are found (on any thread).
    #[cfg(test)]
    pub fn loads() -> bool {
        unsafe { load() }.is_some()
    }

    /// The source in use now. The framework keeps what it last knew and
    /// hears of changes made elsewhere (the person switching in the menu
    /// bar, Kotoeri's keys) only through the run loop, which a terminal
    /// program never runs: without a turn of it here, kiri saw the source it
    /// had selected itself, thought it still in use, and did not switch
    /// again (found in Ghostty, 2026-11-24).
    pub fn current() -> Option<String> {
        let t = tis()?;
        unsafe {
            (t.run_loop)(t.default_mode, 0.0, 0);
            let src = (t.copy_current)();
            if src.is_null() {
                return None;
            }
            let s = (t.property)(src, t.id_key);
            let mut buf = [0 as c_char; 256];
            let ok = !s.is_null() && (t.get_string)(s, buf.as_mut_ptr(), buf.len() as c_long, UTF8) != 0;
            (t.release)(src);
            ok.then(|| CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned())
        }
    }

    /// Select the enabled source `id`; nothing if it is in use already or
    /// is not enabled.
    pub fn select(id: &str) {
        let Some(t) = tis() else { return };
        if current().as_deref() == Some(id) {
            return;
        }
        let Ok(cid) = CString::new(id) else { return };
        unsafe {
            let s = (t.string)(std::ptr::null(), cid.as_ptr(), UTF8);
            if s.is_null() {
                return;
            }
            let (keys, values) = ([t.id_key], [s]);
            let filter = (t.dict)(std::ptr::null(), keys.as_ptr(), values.as_ptr(), 1, t.key_callbacks, t.value_callbacks);
            (t.release)(s);
            if filter.is_null() {
                return;
            }
            let list = (t.create_list)(filter, 0);
            (t.release)(filter);
            if list.is_null() {
                return;
            }
            if (t.count)(list) > 0 {
                (t.select)((t.at)(list, 0));
            }
            (t.release)(list);
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod source {
    pub fn current() -> Option<String> {
        None
    }

    pub fn select(_id: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line() {
        assert_eq!(command("macism %s", "com.apple.keylayout.ABC"), "macism 'com.apple.keylayout.ABC'");
        assert_eq!(command("im-select com.apple.keylayout.US", "x"), "im-select com.apple.keylayout.US");
        assert_eq!(command("echo %s", "a'b"), r"echo 'a'\''b'");
    }

    /// Which changes of mode switch: 'imecmd' writes the id it was given
    /// to a file, so that the person's input source is never touched.
    #[test]
    fn switches() {
        let dir = std::env::temp_dir().join(format!("kiri-ime-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("out");
        let mut set = Settings { imecmd: format!("echo %s >> '{}'", out.display()), ..Default::default() };
        let mut ime = Ime::default();
        let lines = |n: usize| {
            for _ in 0..200 {
                let s = std::fs::read_to_string(&out).unwrap_or_default();
                if s.lines().count() >= n {
                    return s;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            std::fs::read_to_string(&out).unwrap_or_default()
        };
        // Off: nothing runs, and no thread is made.
        ime.mode_changed(&set, Mode::Insert, Mode::Normal);
        ime.refresh(&set, Mode::Normal);
        assert!(ime.cmd.is_none());
        set.imeauto = true;
        // Between Insert and Replace, and into the command line: nothing.
        ime.mode_changed(&set, Mode::Insert, Mode::Replace);
        ime.mode_changed(&set, Mode::Normal, Mode::Command);
        assert!(ime.cmd.is_none());
        ime.mode_changed(&set, Mode::Insert, Mode::Normal);
        assert_eq!(lines(1), "com.apple.keylayout.ABC\n");
        ime.mode_changed(&set, Mode::Command, Mode::Visual);
        assert_eq!(lines(2).lines().count(), 2);
        ime.refresh(&set, Mode::Insert);
        ime.refresh(&set, Mode::Normal);
        assert_eq!(lines(3).lines().count(), 3);
        // Into Insert mode (from Normal mode or the command line): the
        // alphanumeric source too, whatever was used there before.
        ime.mode_changed(&set, Mode::Normal, Mode::Insert);
        assert_eq!(lines(4).lines().last(), Some("com.apple.keylayout.ABC"));
        ime.mode_changed(&set, Mode::Command, Mode::Replace);
        assert_eq!(lines(5).lines().count(), 5);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The options, and full-width letters: not taken as keys, but they
    /// can be mapped.
    #[test]
    fn options_and_full_width() {
        let mut e = crate::editor::Editor::new();
        e.bufs[0] = crate::buffer::Buffer::from_text("a\nb");
        e.run_ex("set imeauto imeabc=com.apple.keylayout.US imecmd=macism\\ %s");
        assert!(e.set.imeauto);
        assert_eq!((e.set.imeabc.as_str(), e.set.imecmd.as_str()), ("com.apple.keylayout.US", "macism %s"));
        e.feed_str("ｊ");
        assert_eq!(e.buf().cursor.line, 0);
        e.run_ex("nnoremap ｊ j");
        e.feed_str("ｊ");
        assert_eq!(e.buf().cursor.line, 1);
    }

    /// Reading the source loads the framework (on the main thread only:
    /// the tests run on others, where nothing is read).
    #[test]
    fn read_current() {
        #[cfg(target_os = "macos")]
        assert!(source::loads());
        if let Some(id) = current() {
            assert!(!id.is_empty());
        }
    }
}
