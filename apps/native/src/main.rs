// A release build is a window, not a console program: Windows would open a console beside it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use gpui::{
    App, TitlebarOptions, WindowBackgroundAppearance, WindowOptions, point, prelude::*, px,
};
use wings_native::{
    actions, data_dir,
    host::{Config, USAGE},
    icons::Assets,
    projects, saved,
    workspace::Workspace,
};

/// Whether the side-by-side app (`dev.wings.native`) is open. Both builds' executables are `wings-native`, so it's found
/// by its bundle id.
#[cfg(target_os = "macos")]
fn side_by_side_running() -> bool {
    use objc2_app_kit::NSRunningApplication;
    use objc2_foundation::NSString;
    NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(
        "dev.wings.native",
    ))
    .count()
        > 0
}

fn run() -> Result<(), String> {
    wings_native::updater::mark_running();
    // First: opened again after an update on Windows, it goes back to the folder the app was started in.
    let (args, restart_ack) = wings_native::updater::startup_args();
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let Some(mut config) = Config::parse(args, &cwd)? else {
        println!("{USAGE}");
        return Ok(());
    };
    // The replacement's first start brings over what the side-by-side app kept apart.
    if data_dir::REPLACEMENT
        && let (Some(from), Some(to)) = (data_dir::side_by_side_dir(), data_dir::desktop_dir())
    {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64);
        match data_dir::migrate::migrate(&from, &to, now) {
            Ok(report) if !report.already => {
                eprintln!("Brought over the side-by-side app's data: {report:?}")
            }
            Ok(_) => {}
            Err(error) => eprintln!("Couldn't bring over the side-by-side app's data: {error}"),
        }
        // Its terminals stay behind in its folder, where this app never looks, unless that app is still open.
        #[cfg(target_os = "macos")]
        if !side_by_side_running() {
            wings_native::terminal_server::end_all(&wings_native::terminal_server::dir(&from));
        }
    }
    // The compiled code of modules no installed plugin has any more, which each build of a plugin left behind. It reads
    // every module, so not on the window's thread.
    if let Some(paths) = config.plugins.clone() {
        let _ = std::thread::Builder::new().name("wasm-cache-prune".into()).spawn(move || {
            wings_native::page::runtime::wasm::prune_compiled(&wings_native::installed::modules(&paths));
        });
    }
    // The desktop app's socket: the `wings` command finds Wings there, whichever app serves it.
    // Taking it from a Wings that is still running would cut that app off from Claude Code and the `wings` command.
    config.socket = wings_connect::cli::socket()
        .ok()
        .filter(|socket| !wings_connect::server::served(socket));
    config.computers = wings_connect::computers::folder();
    // New panes run in the terminal server, where they outlive the app, unless Settings turned it off. Off, the panes a
    // server still runs are attached all the same.
    #[cfg(unix)]
    if let Some(state) = config.state.as_deref()
        && let Some(data) = state.parent()
    {
        use wings_native::{
            host::TerminalServers,
            terminal_server::{self, Servers, Start, dir},
        };
        let start = Start::for_this_app();
        let servers = if terminal_server::enabled(saved::load_settings(state).terminal_server) {
            Servers::connect(&dir(data), start.as_ref())
        } else {
            Servers::connect_off(&dir(data), start.as_ref())
        };
        // Older servers' idle shells no pane would miss end now, so those servers can drain and exit.
        servers.tidy_older(&saved::history_ids(state));
        config.terminal_server = Some(TerminalServers(std::sync::Arc::new(servers)));
    }
    // The first run starts the native project list as a copy of the desktop's.
    if let (Some(native), Some(desktop)) = (&config.projects, projects::desktop_path())
        && let Err(error) = projects::seed(native, &desktop)
    {
        eprintln!("Couldn't copy the desktop app's projects: {error}");
    }
    // And its global shortcut, so moving over keeps the one you chose.
    if let (Some(native), Some(desktop)) = (&config.state, projects::desktop_dir())
        && let Err(error) = saved::seed_global_hotkey(native, &desktop.join("workspace.json"))
    {
        eprintln!("Couldn't copy the desktop app's global shortcut: {error}");
    }
    // The window opens at the zoom it was left at (`ui::zoom`).
    if let Some(zoom) = config.state.as_deref().and_then(|state| saved::load_settings(state).zoom) {
        wings_native::ui::zoom::start_at(zoom);
    }
    #[cfg(any(target_os = "macos", windows))]
    let app = gpui::Application::with_platform(wings_native::ui::zoom::ZoomPlatform::wrap(
        gpui_platform::current_platform(false),
    ));
    #[cfg(not(any(target_os = "macos", windows)))]
    let app = gpui_platform::application();
    app.with_assets(Assets)
        .run(move |cx: &mut App| {
            // Windows shows notifications only from an app that has told it who it is, before its first window. The setup's
            // Start menu entry has the same identity.
            #[cfg(windows)]
            if data_dir::REPLACEMENT {
                cx.set_app_identity("dev.wings.app", "Wings");
            } else {
                cx.set_app_identity("dev.wings.native", "Wings Native");
            }
            wings_native::fonts::load(cx);
            actions::bind(cx);
            wings_native::ui::motion::follow_reduce_motion(cx);
            cx.set_menus(actions::menus());
            #[cfg(target_os = "macos")]
            match wings_native::hotkey::Hotkeys::system() {
                Ok(hotkeys) => cx.set_global(hotkeys),
                Err(error) => eprintln!("Couldn't set up the global shortcut: {error}"),
            }
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            wings_native::ui::launch::play_in_next_window(cx);
            let restored = wings_native::window_state::restore(config.state.as_deref(), cx);
            let opened = cx.open_window(
                WindowOptions {
                    window_bounds: Some(restored.bounds),
                    display_id: restored.display_id,
                    // The tabs sit in the title bar beside the traffic lights, as in the desktop app.
                    titlebar: Some(TitlebarOptions {
                        title: Some(data_dir::APP_NAME.into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(18.0), px(13.0))),
                    }),
                    app_owns_titlebar_drag: true,
                    // The desktop's glass: what's behind the window shows through the sidebar, blurred by the
                    // vibrancy under it (`under_window_vibrancy`). Elsewhere GPUI's own blur.
                    window_background: if cfg!(target_os = "macos") {
                        WindowBackgroundAppearance::Transparent
                    } else {
                        WindowBackgroundAppearance::Blurred
                    },
                    window_min_size: Some(wings_native::ui::zoom::laid_out_min()),
                    ..Default::default()
                },
                |window, cx| {
                    let workspace = cx.new(|cx| Workspace::new(config, window, cx));
                    #[cfg(target_os = "macos")]
                    {
                        under_window_vibrancy(window);
                        // A tab's animated background steps in a layer between the vibrancy and GPUI's view, never
                        // drawing the window.
                        wings_native::ui::draw_backdrops_under(window);
                        // The spinners turn in Core Animation over GPUI's drawing, never drawing the window.
                        wings_native::ui::turn_spinners_natively(window);
                        // The plugins' web pages are WebKit's views over GPUI's, or Chromium's windows over them.
                        wings_native::web::host_natively(window);
                    }
                    workspace
                },
            );
            // GPUI opens the window once the app's thread is free.
            cx.spawn(async move |cx| {
                #[cfg_attr(not(debug_assertions), allow(unused_variables))]
                let window = opened.await.expect("Could not open the Wings native window");
                cx.update(|cx| {
                    // A debug build checked by a script on a locked Mac, where the window is hidden and never draws, so no
                    // web page is ever placed: asked, it draws every half second without showing what it drew.
                    #[cfg(debug_assertions)]
                    if std::env::var_os("WINGS_DRAW_WHILE_HIDDEN").is_some() {
                        cx.spawn(async move |cx| {
                            loop {
                                cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
                                if cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).is_err() {
                                    break;
                                }
                            }
                        })
                        .detach();
                    }
                    if let Some(path) = &restart_ack
                        && let Err(error) = wings_native::updater::acknowledge_startup(path)
                    {
                        eprintln!("Could not confirm update startup: {error}");
                    }
                    // A script's check stays behind the person's other windows, whose typing it would take.
                    if !(cfg!(debug_assertions) && std::env::var_os("WINGS_DRAW_WHILE_HIDDEN").is_some()) {
                        cx.activate(true);
                    }
                });
            })
            .detach();
        });
    Ok(())
}

/// AppKit's vibrancy under the 58% glass, following the window's active state: the sidebar material, lighter than the
/// desktop's `underWindowBackground`, whose dark tint left the sidebar looking solid. GPUI's own blur strips the
/// material's tint, which let a light window behind show through grey unless the glass was nearly opaque.
#[cfg(target_os = "macos")]
fn under_window_vibrancy(window: &gpui::Window) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSAutoresizingMaskOptions, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
        NSVisualEffectState, NSVisualEffectView, NSWindowOrderingMode,
    };
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: GPUI's window view, alive while its window is.
    let view = unsafe { &*handle.ns_view.as_ptr().cast::<NSView>() };
    let Some(content) = view.window().and_then(|window| window.contentView()) else {
        return;
    };
    let effect = NSVisualEffectView::initWithFrame(mtm.alloc(), content.bounds());
    effect.setMaterial(NSVisualEffectMaterial::Sidebar);
    effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    effect.setState(NSVisualEffectState::FollowsWindowActiveState);
    effect.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    content.addSubview_positioned_relativeTo(&effect, NSWindowOrderingMode::Below, None);
}

/// macOS keeps freed blocks in its large-allocation cache, so the scrollback hidden panes give back
/// stayed in the app's memory: 970 MB for 36 full panes, 74 MB without the cache, at the same
/// parsing speed (measured). The allocator reads the setting at launch, so the app starts itself once
/// more with it, then takes it out of the environment its shells inherit.
#[cfg(target_os = "macos")]
fn without_large_malloc_cache() {
    use std::os::unix::process::CommandExt;
    const KEY: &str = "MallocLargeCache";
    if std::env::var_os(KEY).is_some() {
        // SAFETY: no other thread runs yet.
        unsafe { std::env::remove_var(KEY) };
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let error = std::process::Command::new(exe)
            .args(std::env::args_os().skip(1))
            .env(KEY, "0")
            .exec();
        eprintln!("Could not restart with {KEY}=0: {error}");
    }
}

/// Opened from the Finder, the app's stderr is /dev/null, so its errors and a panic's message were lost. Unless it runs
/// in a terminal, they go to `file`, which starts again past 1 MB, keeping the one before as `wings.log.1`.
#[cfg(unix)]
fn keep_stderr_in(file: &std::path::Path) {
    use std::os::fd::AsRawFd;
    // SAFETY: isatty and dup2 only read and set this process's file descriptors.
    if unsafe { libc::isatty(libc::STDERR_FILENO) } == 1 {
        return;
    }
    if let Some(log) = log_file(file) {
        // SAFETY: as above; the log stays open as stderr when `log` drops.
        unsafe { libc::dup2(log.as_raw_fd(), libc::STDERR_FILENO) };
    }
}

/// As on macOS, for a program that has no stderr at all unless whoever started it sent it somewhere.
#[cfg(windows)]
fn keep_stderr_in(file: &std::path::Path) {
    use std::os::windows::io::{AsRawHandle, IntoRawHandle};
    use windows::Win32::{Foundation::HANDLE, System::Console::{STD_ERROR_HANDLE, SetStdHandle}};
    if !std::io::stderr().as_raw_handle().is_null() {
        return;
    }
    if let Some(log) = log_file(file) {
        // SAFETY: the handle is the log's own, which nothing closes any more.
        let _ = unsafe { SetStdHandle(STD_ERROR_HANDLE, HANDLE(log.into_raw_handle())) };
    }
}

fn log_file(file: &std::path::Path) -> Option<std::fs::File> {
    if std::fs::metadata(file).is_ok_and(|meta| meta.len() > 1 << 20) {
        let _ = std::fs::rename(file, file.with_extension("log.1"));
    }
    std::fs::OpenOptions::new().create(true).append(true).open(file).ok()
}

fn main() {
    // Before any thread starts: loading the Chromium engine later then can't crash a thread that frees memory.
    #[cfg(target_os = "macos")]
    wings_chromium::early_zone::register();
    #[cfg(target_os = "macos")]
    wings_native::child_files::keep();
    // Before anything opens a file and takes them: fd 3 and 4 are the Chromium engine's DevTools pipe, if it starts.
    #[cfg(target_os = "macos")]
    wings_chromium::pipe::reserve();
    if let Some(result) = wings_native::updater::installer_entry() {
        if let Err(error) = result {
            eprintln!("{error}");
            std::process::exit(2);
        }
        return;
    }
    #[cfg(target_os = "macos")]
    without_large_malloc_cache();
    if let Some(dir) = data_dir::state_file().as_deref().and_then(std::path::Path::parent) {
        keep_stderr_in(&dir.join("wings.log"));
        wings_native::page::runtime::wasm::keep_compiled_in(dir.join("wasm-cache"));
        wings_native::page::log::keep_in(dir.join("plugins.log"));
    }
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(2);
    }
}
