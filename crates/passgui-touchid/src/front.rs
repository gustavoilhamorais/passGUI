//! Keeping passGUI's window in front of the browser while a site waits on it.
//!
//! Since macOS 14, an app can't take the focus from the app in use: a passkey request from the
//! browser asked passGUI to come forward, and the prompt stayed behind the browser. Instead of
//! taking the focus, the window floats above other apps' windows while the request waits, and
//! the Dock icon bounces once to say so.

#[cfg(target_os = "macos")]
mod macos {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSApplication, NSFloatingWindowLevel, NSNormalWindowLevel, NSRequestUserAttentionType,
    };

    pub fn float(on: bool) -> bool {
        // AppKit only on the main thread: elsewhere, nothing happens.
        let Some(mtm) = MainThreadMarker::new() else {
            return false;
        };
        let app = NSApplication::sharedApplication(mtm);
        let level = if on {
            NSFloatingWindowLevel
        } else {
            NSNormalWindowLevel
        };
        let mut any = false;
        for window in app.windows().iter() {
            // Back to normal: every window, so a hidden one doesn't come back floating.
            if on && !window.isVisible() {
                continue;
            }
            window.setLevel(level);
            if on {
                window.orderFrontRegardless();
            }
            any = true;
        }
        if on && any {
            app.requestUserAttention(NSRequestUserAttentionType::InformationalRequest);
        }
        any
    }
}

/// Floats passGUI's visible windows above other apps' (`on`), or puts them back among them.
/// Floating also brings them to the front and bounces the Dock icon once. Call it on the main
/// thread; returns whether a window was there to change.
pub fn float_windows(on: bool) -> bool {
    #[cfg(target_os = "macos")]
    return macos::float(on);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = on;
        false
    }
}
