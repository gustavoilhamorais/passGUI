//! The macOS LocalAuthentication sheet, for `passgui-pinentry` (GPG passphrases) and `passgui`
//! (passkey approvals). LocalAuthentication is an Objective-C API, so calling it needs `unsafe`;
//! keeping it here lets both of passGUI's own crates `forbid(unsafe_code)`.
//!
//! On other systems there is no sheet: `biometrics_available` is false and `confirm` refuses.
//!
//! [`front`] keeps passGUI's window over the browser while a site waits on it.

pub mod front;

#[cfg(target_os = "macos")]
mod macos {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSError, NSString};
    use objc2_local_authentication::{LAContext, LAPolicy};
    use std::sync::mpsc;
    use std::time::Duration;

    pub fn biometrics_available() -> bool {
        // SAFETY: a plain LocalAuthentication query on a context we own.
        unsafe {
            LAContext::new()
                .canEvaluatePolicy_error(LAPolicy::DeviceOwnerAuthenticationWithBiometrics)
                .is_ok()
        }
    }

    pub fn confirm(reason: &str, timeout: Duration) -> bool {
        // SAFETY: plain LocalAuthentication calls; the reply block owns its sender and runs
        // once on LocalAuthentication's queue.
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
            ctx.evaluatePolicy_localizedReason_reply(policy, &NSString::from_str(reason), &reply);
            match rx.recv_timeout(timeout) {
                Ok(ok) => ok,
                Err(_) => {
                    // Nobody answered: take the sheet down too, or it stays on screen after
                    // the request has already failed, and a later touch would confirm nothing.
                    ctx.invalidate();
                    false
                }
            }
        }
    }
}

/// The Mac has Touch ID (or another biometric) enrolled and usable now.
pub fn biometrics_available() -> bool {
    #[cfg(target_os = "macos")]
    return macos::biometrics_available();
    #[cfg(not(target_os = "macos"))]
    false
}

/// Shows the system sheet with `reason`: Touch ID where the Mac has it, the login password
/// otherwise (`LAPolicyDeviceOwnerAuthentication`). Blocks until the user answers, for up to
/// `timeout`, then takes the sheet down; true once the user is confirmed.
pub fn confirm(reason: &str, timeout: std::time::Duration) -> bool {
    #[cfg(target_os = "macos")]
    return macos::confirm(reason, timeout);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (reason, timeout);
        false
    }
}
