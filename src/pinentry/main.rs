//! `passgui-pinentry`: a pinentry for gpg-agent that unlocks GnuPG keys with Touch ID on macOS.
//!
//! Point gpg-agent at it (`pinentry-program …/passGUI.app/Contents/MacOS/passgui-pinentry` in
//! `~/.gnupg/gpg-agent.conf`). The first time a key's passphrase is needed it asks through
//! pinentry-mac and saves what was typed in the login Keychain; after that, whoever needs the
//! key (passGUI, `pass show` in a terminal, an AI agent running `pass`) gets a Touch ID prompt
//! instead of a passphrase dialog. A bad passphrase, a declined prompt, or passGUI's "Require
//! passphrase" (which forbids gpg-agent's external cache) all fall back to typing it.

mod proxy;

fn main() {
    #[cfg(target_os = "macos")]
    std::process::exit(macos::run());
    #[cfg(not(target_os = "macos"))]
    {
        println!("ERR 83886179 passgui-pinentry needs macOS (Touch ID)");
        std::process::exit(1);
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::proxy::{self, Backend, Store};
    use passgui::keychain;
    use std::io::{self, BufRead, BufReader, Write};
    use std::path::PathBuf;
    use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
    use zeroize::Zeroizing;

    /// pinentry-mac locations, after `PASSGUI_PINENTRY_FALLBACK`.
    const FALLBACKS: &[&str] = &[
        "/opt/homebrew/bin/pinentry-mac",
        "/usr/local/bin/pinentry-mac",
        "/opt/local/bin/pinentry-mac",
        "/usr/local/MacGPG2/libexec/pinentry-mac.app/Contents/MacOS/pinentry-mac",
    ];

    fn fallback_pinentry() -> Option<PathBuf> {
        std::env::var_os("PASSGUI_PINENTRY_FALLBACK")
            .map(PathBuf::from)
            .into_iter()
            .chain(FALLBACKS.iter().map(PathBuf::from))
            .find(|p| p.is_file())
    }

    struct Pinentry {
        child: Child,
        stdin: ChildStdin,
        stdout: BufReader<ChildStdout>,
    }

    impl Pinentry {
        fn spawn(program: &PathBuf) -> io::Result<Self> {
            let mut child = Command::new(program)
                .args(std::env::args_os().skip(1))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?;
            let stdin = child.stdin.take().expect("piped stdin");
            let mut stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
            let mut greeting = String::new();
            stdout.read_line(&mut greeting)?;
            if !greeting.starts_with("OK") {
                return Err(io::Error::other(format!(
                    "pinentry-mac greeted with {greeting:?}"
                )));
            }
            Ok(Self {
                child,
                stdin,
                stdout,
            })
        }
    }

    impl Backend for Pinentry {
        fn call(&mut self, line: &str) -> io::Result<Vec<String>> {
            writeln!(self.stdin, "{line}")?;
            self.stdin.flush()?;
            let mut replies = Vec::new();
            loop {
                let mut reply = String::new();
                if self.stdout.read_line(&mut reply)? == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                let reply = reply.trim_end_matches(['\r', '\n']).to_owned();
                let done = reply == "OK" || reply.starts_with("OK ") || reply.starts_with("ERR");
                replies.push(reply);
                if done {
                    return Ok(replies);
                }
            }
        }
    }

    impl Drop for Pinentry {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// The Keychain behind Touch ID. Off (`trusted: false`) unless gpg-agent started this
    /// pinentry: any other program could run `passgui-pinentry` itself and send `GETPIN`.
    struct TouchIdKeychain {
        trusted: bool,
    }

    impl Store for TouchIdKeychain {
        fn has(&self, keygrip: &str) -> bool {
            self.trusted && keychain::contains(keygrip)
        }

        fn unlock(&self, keygrip: &str, reason: &str) -> Option<Zeroizing<String>> {
            if !self.trusted {
                return None;
            }
            touch_id::confirm(reason)
                .then(|| keychain::get(keygrip))
                .flatten()
        }

        fn save(&self, keygrip: &str, passphrase: &str) {
            if !self.trusted {
                return;
            }
            if let Err(e) = keychain::set(keygrip, passphrase) {
                eprintln!("passgui-pinentry: could not save to the Keychain: {e}");
            }
        }

        fn forget(&self, keygrip: &str) {
            if self.trusted {
                let _ = keychain::delete(keygrip);
            }
        }
    }

    /// Whether the parent process is gpg-agent (by its executable's name).
    fn started_by_gpg_agent() -> bool {
        let ppid = std::os::unix::process::parent_id();
        Command::new("/bin/ps")
            .args(["-o", "comm=", "-p", &ppid.to_string()])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .is_some_and(|comm| {
                std::path::Path::new(comm.trim())
                    .file_name()
                    .is_some_and(|n| n == "gpg-agent")
            })
    }

    pub fn run() -> i32 {
        let stdin = io::stdin();
        let mut stdout = io::stdout();
        let Some(program) = fallback_pinentry() else {
            println!(
                "ERR 83886179 passgui-pinentry: pinentry-mac not found (brew install pinentry-mac)"
            );
            return 1;
        };
        let mut backend = match Pinentry::spawn(&program) {
            Ok(b) => b,
            Err(e) => {
                println!("ERR 83886179 passgui-pinentry: {e}");
                return 1;
            }
        };
        let store = TouchIdKeychain {
            trusted: started_by_gpg_agent(),
        };
        match proxy::serve(
            &mut stdin.lock(),
            &mut stdout,
            &mut backend,
            &store,
        ) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("passgui-pinentry: {e}");
                1
            }
        }
    }

    /// The LocalAuthentication prompt.
    mod touch_id {
        use block2::RcBlock;
        use objc2::runtime::Bool;
        use objc2_foundation::{NSError, NSString};
        use objc2_local_authentication::{LAContext, LAPolicy};
        use std::sync::mpsc;
        use std::time::Duration;

        /// Shows the system sheet: Touch ID where the Mac has it, the login password otherwise
        /// (`LAPolicyDeviceOwnerAuthentication`). True once the user is confirmed.
        pub fn confirm(reason: &str) -> bool {
            // SAFETY: plain LocalAuthentication calls; the reply block owns its sender and
            // runs once on LocalAuthentication's queue.
            unsafe {
                let ctx = LAContext::new();
                let policy = LAPolicy::DeviceOwnerAuthentication;
                if ctx.canEvaluatePolicy_error(policy).is_err() {
                    return false;
                }
                let (tx, rx) = mpsc::channel::<bool>();
                let reply = RcBlock::new(move |ok: Bool, _err: *mut NSError| {
                    let _ = tx.send(ok.as_bool());
                });
                ctx.evaluatePolicy_localizedReason_reply(
                    policy,
                    &NSString::from_str(reason),
                    &reply,
                );
                rx.recv_timeout(Duration::from_secs(120)).unwrap_or(false)
            }
        }
    }
}
