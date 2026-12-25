//! Who is at the other end of a broker connection, on macOS.
//!
//! Every connection is asked three things: is this running process the pinned
//! code, is its place on disk out of a user's reach, and do its files still match
//! their seal. The first two are cheap and always asked afresh. The third reads
//! every byte of the app or the daemon, so `SealedFiles` answers it while none of
//! those files has changed.
pub use crate::sealed_files::SealedFiles;
use std::{
    ffi::{c_char, c_void, CStr, CString, OsStr},
    os::{
        fd::AsRawFd,
        unix::{ffi::OsStrExt, net::UnixStream},
    },
    path::PathBuf,
    ptr::NonNull,
};

extern "C" {
    fn apex_provenance_peer_copy(fd: i32, uid: *mut u32) -> *mut c_void;
    fn apex_provenance_peer_release(code: *mut c_void);
    fn apex_provenance_peer_running(code: *mut c_void, requirement: *const c_char) -> i32;
    fn apex_provenance_peer_sealed(code: *mut c_void, requirement: *const c_char) -> i32;
    fn apex_provenance_peer_protected(code: *mut c_void) -> i32;
    fn apex_provenance_peer_path(code: *mut c_void, path: *mut c_char, size: usize) -> i32;
}

/// The process that holds the other end of one connection.
pub struct Peer(NonNull<c_void>);

impl Drop for Peer {
    fn drop(&mut self) {
        unsafe { apex_provenance_peer_release(self.0.as_ptr()) }
    }
}

impl Peer {
    /// The peer's user, or `u32::MAX` when the kernel names none, and the peer
    /// itself when its code can be looked up.
    pub fn capture(stream: &UnixStream) -> (u32, Option<Self>) {
        let mut uid = u32::MAX;
        let code = unsafe { apex_provenance_peer_copy(stream.as_raw_fd(), &mut uid) };
        (uid, NonNull::new(code).map(Self))
    }

    /// Whether this peer is the code `requirement` names, installed where only
    /// root can change it, with every file as it was signed.
    pub fn trusted(&self, requirement: &str, installed: &mut SealedFiles) -> bool {
        self.running(requirement)
            && unsafe { apex_provenance_peer_protected(self.0.as_ptr()) } == 1
            && self.sealed(requirement, installed)
    }

    fn running(&self, requirement: &str) -> bool {
        CString::new(requirement).is_ok_and(|rule| unsafe {
            apex_provenance_peer_running(self.0.as_ptr(), rule.as_ptr()) == 1
        })
    }

    fn sealed(&self, requirement: &str, installed: &mut SealedFiles) -> bool {
        let (Ok(rule), Some(path)) = (CString::new(requirement), self.path()) else {
            return false;
        };
        installed
            .check(requirement, &path, || {
                match unsafe { apex_provenance_peer_sealed(self.0.as_ptr(), rule.as_ptr()) } {
                    1 => Ok(()),
                    _ => Err("The installed files do not match their signature".into()),
                }
            })
            .is_ok()
    }

    fn path(&self) -> Option<PathBuf> {
        let mut path = [0 as c_char; libc::PATH_MAX as usize];
        let found = unsafe {
            apex_provenance_peer_path(self.0.as_ptr(), path.as_mut_ptr(), path.len()) == 1
        };
        let path = found.then(|| unsafe { CStr::from_ptr(path.as_ptr()) })?;
        Some(PathBuf::from(OsStr::from_bytes(path.to_bytes())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        os::unix::net::UnixListener,
        path::Path,
        process::{Child, Command, Stdio},
        time::Duration,
    };

    const SOCKET: &str = "APEX_TEST_PEER_SOCKET";

    /// Not a test of its own: this program, run again from a signed bundle, is
    /// the peer that the tests below look at. It connects again each time its
    /// last connection is closed.
    #[test]
    fn act_as_the_peer() {
        let Some(socket) = std::env::var_os(SOCKET) else {
            return;
        };
        while let Ok(mut stream) = UnixStream::connect(&socket) {
            let _ = stream.write_all(b"x");
            let _ = stream.read(&mut [0]);
        }
    }

    /// A signed app bundle holding a copy of this program, and its running copy.
    struct App {
        root: PathBuf,
        rule: String,
        child: std::cell::RefCell<Child>,
        listener: UnixListener,
    }
    impl App {
        fn start(name: &str, sign: &[&str]) -> Self {
            let root = std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("apex-peer-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let contents = root.join("Deck.app/Contents");
            std::fs::create_dir_all(contents.join("MacOS")).unwrap();
            std::fs::create_dir_all(contents.join("Resources")).unwrap();
            std::fs::copy(
                std::env::current_exe().unwrap(),
                contents.join("MacOS/Deck"),
            )
            .unwrap();
            std::fs::write(contents.join("Resources/page.js"), b"the page").unwrap();
            std::fs::write(
                contents.join("Info.plist"),
                r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>dev.apexdeck.peer-test</string><key>CFBundleExecutable</key><string>Deck</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>"#,
            )
            .unwrap();
            let bundle = root.join("Deck.app");
            let signed = Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-"])
                .args(sign)
                .arg(&bundle)
                .output()
                .unwrap();
            assert!(
                signed.status.success(),
                "{}",
                String::from_utf8_lossy(&signed.stderr)
            );
            let shown = Command::new("/usr/bin/codesign")
                .args(["-d", "--verbose=4"])
                .arg(&bundle)
                .output()
                .unwrap();
            let shown = String::from_utf8_lossy(&shown.stderr).into_owned();
            let hash = shown
                .lines()
                .find_map(|line| line.strip_prefix("CDHash="))
                .unwrap();
            let socket = root.join("s");
            let listener = UnixListener::bind(&socket).unwrap();
            listener.set_nonblocking(true).unwrap();
            let child = Command::new(contents.join("MacOS/Deck"))
                .args(["--exact", "macos_peer::tests::act_as_the_peer"])
                .env(SOCKET, &socket)
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            let rule = format!("identifier \"dev.apexdeck.peer-test\" and cdhash H\"{hash}\"");
            Self {
                root,
                rule,
                child: child.into(),
                listener,
            }
        }
        fn file(&self, name: &str) -> PathBuf {
            self.root.join("Deck.app/Contents").join(name)
        }
        /// The peer of a new connection. Fails, rather than waits, without one.
        fn peer(&self) -> Peer {
            let start = std::time::Instant::now();
            let mut stream = loop {
                match self.listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock),
                }
                let ended = self.child.borrow_mut().try_wait().unwrap();
                assert!(ended.is_none(), "the peer ended early: {ended:?}");
                assert!(start.elapsed() < Duration::from_secs(30), "no connection");
                std::thread::sleep(Duration::from_millis(5));
            };
            // On macOS it takes this over from the listener.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(30)))
                .unwrap();
            stream.read_exact(&mut [0]).unwrap();
            let (uid, peer) = Peer::capture(&stream);
            assert_eq!(uid, unsafe { libc::geteuid() });
            peer.unwrap()
        }
        /// A fresh connection's answer, with only the root-owned place left out.
        fn accepted(&self, installed: &mut SealedFiles) -> bool {
            let peer = self.peer();
            peer.running(&self.rule) && peer.sealed(&self.rule, installed)
        }
        /// Past the time in which a file counts as just changed.
        fn settle(&self) {
            std::thread::sleep(Duration::from_millis(2100));
        }
    }
    impl Drop for App {
        fn drop(&mut self) {
            let child = self.child.get_mut();
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
    const RUNTIME: &[&str] = &["--options", "runtime"];

    /// The full check cannot be made to pass once a file is edited, so a pass
    /// after an edit and before `SealedFiles` looks would mean a stale answer.
    #[test]
    fn a_changed_swapped_or_added_file_is_refused_at_the_next_connection() {
        let same_time = |path: &Path, bytes: &[u8]| {
            let before = std::fs::metadata(path).unwrap().modified().unwrap();
            std::fs::write(path, bytes).unwrap();
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(before)
                .unwrap();
        };
        let app = App::start("files", RUNTIME);
        let mut installed = SealedFiles::default();
        app.settle();
        assert!(app.accepted(&mut installed));
        // Kept, so an unchanged app costs the next connection no full read.
        let path = app.peer().path().unwrap();
        assert_eq!(path, app.root.join("Deck.app"));
        installed
            .check(&app.rule, &path, || Err("read in full again".into()))
            .unwrap();
        assert!(app.accepted(&mut installed));

        let page = app.file("Resources/page.js");
        same_time(&page, b"THE PAGE");
        assert!(
            !app.accepted(&mut installed),
            "an edit that kept its size and date"
        );
        same_time(&page, b"the page");
        assert!(
            app.accepted(&mut installed),
            "the page is as it was signed again"
        );
        app.settle();
        assert!(app.accepted(&mut installed));

        let other = app.root.join("other.js");
        std::fs::write(&other, b"THE PAGE").unwrap();
        std::fs::rename(&other, &page).unwrap();
        assert!(!app.accepted(&mut installed), "a swapped file");
        std::fs::write(&page, b"the page").unwrap();
        app.settle();
        assert!(app.accepted(&mut installed));

        let extra = app.file("Resources/extra.js");
        std::fs::write(&extra, b"extra").unwrap();
        assert!(!app.accepted(&mut installed), "an added file");
        std::fs::remove_file(&extra).unwrap();
        app.settle();
        assert!(app.accepted(&mut installed));

        let program = app.file("MacOS/Deck");
        std::fs::remove_file(&program).unwrap();
        std::fs::copy("/bin/ls", &program).unwrap();
        assert!(!app.accepted(&mut installed), "a replaced program");
    }

    #[test]
    fn another_pin_a_loose_place_or_a_softer_signature_is_refused() {
        let app = App::start("pins", RUNTIME);
        let mut installed = SealedFiles::default();
        app.settle();
        assert!(app.accepted(&mut installed));
        let peer = app.peer();
        let other = format!("cdhash H\"{}\"", "ab".repeat(20));
        assert!(!peer.running(&other));
        assert!(
            !peer.sealed(&other, &mut installed),
            "one pin's check answered for another"
        );
        assert!(!peer.running("not a requirement"));
        // Not owned by root, so never trusted, however well it is signed.
        assert!(!peer.trusted(&app.rule, &mut installed));

        let soft = App::start("soft", &[]);
        assert!(!soft.peer().running(&soft.rule), "no hardened runtime");
    }
}
