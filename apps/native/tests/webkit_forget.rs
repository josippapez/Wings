//! Forgetting a replaced plugin's web data in a run where no WebKit page has opened, as when the Browser runs on
//! Chromium: WebKit answers its list of kept stores through its main run loop, which crashed Wings when nothing of
//! WebKit's had been made yet. Runs on the main thread (`harness = false`), where `forget_profile` works.

fn main() {
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::{NSDate, NSRunLoop};

        let root = std::env::temp_dir().join(format!("wings-webkit-forget-{}", std::process::id()));
        let profile = wings_native::web::Profile::of("p", "scope", &root);
        wings_native::web::mac::forget_profile(&profile);
        // WebKit lists its stores on a queue of its own and hands the list back here.
        NSRunLoop::mainRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(2.0));
        println!("forgot a plugin's web data with no WebKit page open");
    }
}
