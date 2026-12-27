use crate::workspace::Workspace;

/// Clears `site` from the profile's web views in Chromium and in both of WebKit's stores, then answers `null`.
#[cfg(target_os = "macos")]
pub(super) fn run_clear_site(profile: crate::web::Profile, site: crate::web::engine::site::Site, answer: std::sync::mpsc::Sender<Result<String, String>>) {
    // Chromium and both stores answer; the third is when it is all gone.
    let left = std::cell::Cell::new(3);
    let one_gone = std::rc::Rc::new(move || {
        left.set(left.get() - 1);
        if left.get() == 0 {
            let _ = answer.send(Ok("null".into()));
        }
    });
    let chromium = one_gone.clone();
    crate::web::chromium::page::clear_site(&profile, &site, move || chromium());
    crate::web::mac::clear_site(&profile, &site, move || one_gone());
}

/// Does `job` on the window's thread and sends its answer to `answer`: JSON, as the call answers.
#[cfg(target_os = "macos")]
pub(super) fn run_web(job: crate::web::Job, answer: std::sync::mpsc::Sender<Result<String, String>>, window: &mut gpui::Window, cx: &mut gpui::Context<Workspace>) {
    use crate::web::{Job, mac};
    match job {
        Job::Supported => {
            let _ = answer.send(Ok(mac::extensions_supported().to_string()));
        }
        Job::Pick => {
            let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: true,
                directories: true,
                multiple: false,
                prompt: Some("Add".into()),
            });
            cx.background_executor()
                .spawn(async move {
                    let path = match picked.await {
                        Ok(Ok(paths)) => paths.and_then(|paths| paths.into_iter().next()),
                        _ => None,
                    };
                    let _ = answer.send(serde_json::to_string(&path).map_err(|error| error.to_string()));
                })
                .detach();
        }
        Job::PickFolder => {
            let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some("Allow".into()),
            });
            cx.background_executor()
                .spawn(async move {
                    let path = match picked.await {
                        Ok(Ok(paths)) => paths.and_then(|paths| paths.into_iter().next()),
                        _ => None,
                    };
                    let _ = answer.send(serde_json::to_string(&path).map_err(|error| error.to_string()));
                })
                .detach();
        }
        Job::Sites(profile) => {
            mac::refresh_buttons(&profile);
            crate::web::chromium::page::tell_all(&profile);
            let _ = answer.send(Ok("null".into()));
        }
        Job::Clear(profiles) => {
            // Chromium's data of a profile goes too, whichever engine it uses now. Chromium and both of WebKit's stores
            // answer for each; the last is when it is all gone.
            let left = std::cell::Cell::new(3 * profiles.len());
            let one_gone = std::rc::Rc::new(move || {
                left.set(left.get() - 1);
                if left.get() == 0 {
                    let _ = answer.send(Ok("null".into()));
                }
            });
            for profile in &profiles {
                let (chromium, webkit) = (one_gone.clone(), one_gone.clone());
                crate::web::chromium::page::clear_data(profile, move || chromium());
                mac::clear_data(profile, move || webkit());
            }
        }
        // Under Chromium it answers with whether Chromium loaded it; WebKit loads it too, for a switch back.
        Job::Load { profile, extension } if crate::web::engine::choice(&profile) == crate::web::engine::Kind::Chromium => {
            crate::web::mac::load_everywhere(&profile, &extension, |_| {});
            crate::web::chromium::extensions::load(&profile, &extension, move |loaded| {
                let _ = answer.send(loaded.map(|()| "null".into()));
            });
        }
        Job::Load { profile, extension } => run_web_load(profile, extension, answer),
        Job::Add { ask } => {
            let (question, detail) = ask.words();
            let opt_in = ask.opt_in();
            let buttons: Vec<&str> = std::iter::once("Add").chain(opt_in.map(|(_, button)| button)).chain(["Cancel"]).collect();
            let allowed = window.prompt(gpui::PromptLevel::Warning, &question, Some(&detail), &buttons, cx);
            cx.spawn(async move |_, _| {
                // Only the dialog's Add allows it, and only its own button what it may ask for later (`web::Ask::opt_in`);
                // the call then seals its record and loads it (`calls::web`).
                let answer_is = match (allowed.await, opt_in) {
                    (Ok(0), _) => Ok(serde_json::json!({ "allowed": true }).to_string()),
                    (Ok(1), Some((name, _))) => Ok(serde_json::json!({ "allowed": true, "also": [name] }).to_string()),
                    _ => Err(crate::web::NOT_ALLOWED.into()),
                };
                let _ = answer.send(answer_is);
            })
            .detach();
        }
        Job::Remove { profile, id } => {
            let again = profile.clone();
            // Uninstalled from Chromium, which deletes what it stored there, then WebKit's goes.
            crate::web::chromium::extensions::unload(&profile, &id.clone(), move || {
                mac::remove_extension(&again.clone(), &id, move || {
                    mac::refresh_buttons(&again);
                    let _ = answer.send(Ok("null".into()));
                });
            });
        }
        Job::Unload { profile, id } => {
            mac::unload(&profile, &id);
            mac::refresh_buttons(&profile);
            // Chromium can only uninstall one loaded this way, which deletes what it stored: turning it on again starts it
            // afresh there.
            crate::web::chromium::extensions::unload(&profile, &id, move || {
                let _ = answer.send(Ok("null".into()));
            });
        }
        Job::Cookies { profile, keep_data, keep_signins, cookies } if crate::web::engine::choice(&profile) == crate::web::engine::Kind::Chromium => {
            crate::web::chromium::cookies::import(&profile, keep_data, keep_signins, &cookies, move |count| {
                let _ = answer.send(count.map(|count| count.to_string()));
            });
        }
        Job::Cookies { profile, keep_data, keep_signins, cookies } => {
            let same_site = |cookie: &wings_browser_cookies::Cookie| match cookie.same_site {
                Some(wings_browser_cookies::SameSite::Lax) => Some("lax"),
                Some(wings_browser_cookies::SameSite::Strict) => Some("strict"),
                _ => None,
            };
            let made: Vec<mac::Cookie> = cookies
                .iter()
                .map(|cookie| mac::Cookie {
                    domain: &cookie.domain,
                    name: &cookie.name,
                    value: &cookie.value,
                    path: &cookie.path,
                    // With no expiry it is a session cookie, which goes as Wings quits, even from a kept store.
                    expires: cookie.expires.filter(|_| keep_signins),
                    secure: cookie.secure,
                    http_only: cookie.http_only,
                    same_site: same_site(cookie),
                })
                .collect();
            if let Err(why) = crate::web::note_imported(&profile.dir, cookies.iter().map(|cookie| cookie.domain.clone())) {
                let _ = answer.send(Err(why));
                return;
            }
            mac::set_cookies(&profile, keep_data, &made, move |count| {
                let _ = answer.send(Ok(count.to_string()));
            });
        }
        Job::Engine(profile, kind) => {
            let result = crate::web::engine::set_choice(&profile, kind).map(|()| "null".into());
            // The web views are placed again with the new engine, driven by `engine::generation`.
            window.refresh();
            let _ = answer.send(result);
        }
        Job::Confirm(confirm) => {
            let chosen = window.prompt(gpui::PromptLevel::Warning, confirm.question, Some(confirm.detail), &[confirm.action, "Cancel"], cx);
            cx.spawn(async move |_, _| {
                let _ = answer.send(Ok((chosen.await == Ok(0)).to_string()));
            })
            .detach();
        }
    }
}

/// Loads an extension into every web view of `profile`, granting what the person allowed as they added it (`Job::Add`).
#[cfg(target_os = "macos")]
fn run_web_load(profile: crate::web::Profile, extension: crate::web::extensions::Verified, answer: std::sync::mpsc::Sender<Result<String, String>>) {
    let left = std::rc::Rc::new(std::cell::Cell::new(2));
    let answer = std::rc::Rc::new(answer);
    let again = profile.clone();
    crate::web::mac::load_everywhere(&profile, &extension, move |loaded| {
        // Its button shows on the pages open now.
        crate::web::mac::refresh_buttons(&again);
        left.set(left.get() - 1);
        if left.get() == 0 || loaded.is_err() {
            let _ = answer.send(loaded.map(|()| "null".into()));
        }
    });
}

#[cfg(not(target_os = "macos"))]
pub(super) fn run_web(_: crate::web::Job, answer: std::sync::mpsc::Sender<Result<String, String>>, _: &mut gpui::Window, _: &mut gpui::Context<Workspace>) {
    let _ = answer.send(Err("Web pages need macOS".into()));
}

#[cfg(not(target_os = "macos"))]
pub(super) fn run_clear_site(_: crate::web::Profile, _: crate::web::engine::site::Site, answer: std::sync::mpsc::Sender<Result<String, String>>) {
    let _ = answer.send(Err("Web pages need macOS".into()));
}
