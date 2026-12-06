//! The keyboard between Wings and a Chromium page. The page is a window of its own over Wings', so clicking into it
//! makes that window key: Wings still looks and acts as the active window then (`count_children_as_key`), and its own
//! shortcuts pressed in the page go back to it (`keys`, `to_wings`). A click anywhere in Wings makes Wings' window key
//! again, which AppKit does by itself.

use objc2::{Message, msg_send, rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSApplication, NSEvent, NSEventMask, NSEventModifierFlags, NSEventType, NSWindow};
use objc2_foundation::NSPoint;
use wings_chromium::window as frameless;

use super::{keys::{Press, named_key}, page::Shared};

/// The page's window became or stopped being the key window: GPUI reads its own window's state again, which counts a
/// page over it having the keyboard as its own (`frameless::count_children_as_key`). On the next turn, once AppKit has
/// settled which window is key.
pub fn page_active(page: &Shared, _active: bool) {
    let Some(parent) = page.parent.borrow().clone() else { return };
    resync(&parent);
}

/// GPUI's window `parent` reads whether it is active again.
pub fn resync(parent: &NSWindow) {
    frameless::count_children_as_key(parent);
    let parent = parent.retain();
    super::next_turn(move || {
        let Some(delegate) = parent.delegate() else { return };
        let delegate: &AnyObject = (*delegate).as_ref();
        // GPUI's delegate reads the window's `isKeyWindow` whichever of the two it hears.
        let key: bool = parent.isKeyWindow();
        // SAFETY: GPUI's window delegate implements both, and ignores the notification.
        unsafe {
            if key {
                let _: () = msg_send![delegate, windowDidBecomeKey: std::ptr::null::<AnyObject>()];
            } else {
                let _: () = msg_send![delegate, windowDidResignKey: std::ptr::null::<AnyObject>()];
            }
        }
    });
}

/// The pointer went from Wings' window `parent` into a page's or a popup's window over it: GPUI's view hears it moved
/// out of the window, as it hears nothing while the pointer is over another window, so what it showed for where the
/// pointer was goes. A button's tooltip stayed over the popup the button opened for as long as the popup showed.
pub fn pointer_left(parent: &NSWindow) {
    let Some(gpui) = parent.contentView().as_deref().and_then(crate::web::mac::gpui_among) else { return };
    let outside = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        NSEventType::MouseMoved,
        NSPoint::new(-10_000.0, -10_000.0),
        NSEventModifierFlags::empty(),
        0.0,
        parent.windowNumber(),
        None,
        0,
        0,
        0.0,
    );
    if let Some(outside) = outside {
        gpui.mouseMoved(&outside);
    }
}

/// Which window a press of the mouse gives the keyboard to first, before AppKit hands it out, if any: the window
/// pressed (`pressed`, of the app's active windows) when it isn't the key window (`key`) and one of the two is a page's
/// or a popup's (`is_page`). AppKit takes a press in a window that isn't key as the one that makes it key, and the
/// press didn't act: after typing in a page, the first click on a Wings tab only hovered it, and the first on a popup's
/// button did nothing, as a page's window and Wings' are two windows where WebKit's view and Wings' are one.
pub(super) fn takes_keys_on_press<W: PartialEq>(pressed: &W, key: Option<&W>, is_page: impl Fn(&W) -> bool) -> bool {
    key != Some(pressed) && (is_page(pressed) || key.is_some_and(&is_page))
}

/// What becomes of a mouse event of a page under a dialog's backdrop.
#[derive(Debug, PartialEq)]
enum UnderDialog {
    /// Wings' window hears it, as it does the rest of the backdrop's.
    Wings,
    /// Nobody does: the page under it doesn't scroll or show what the pointer is on.
    Nobody,
}

fn under_dialog(kind: NSEventType) -> UnderDialog {
    match kind {
        NSEventType::MouseMoved
        | NSEventType::LeftMouseDown
        | NSEventType::LeftMouseUp
        | NSEventType::LeftMouseDragged
        | NSEventType::RightMouseDown
        | NSEventType::RightMouseUp
        | NSEventType::RightMouseDragged => UnderDialog::Wings,
        _ => UnderDialog::Nobody,
    }
}

/// `event`, the mouse over the page `window`, as a mouse event of `kind` where it is in Wings' window `parent`.
fn in_wings(event: &NSEvent, kind: NSEventType, window: &NSWindow, parent: &NSWindow) -> Option<Retained<NSEvent>> {
    let at = parent.convertPointFromScreen(window.convertPointToScreen(event.locationInWindow()));
    let moved = event.r#type() == NSEventType::MouseMoved;
    NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        at,
        event.modifierFlags(),
        event.timestamp(),
        parent.windowNumber(),
        None,
        0,
        // AppKit throws when asked for a move's clicks.
        if moved { 0 } else { event.clickCount() },
        if moved { 0.0 } else { event.pressure() },
    )
}

/// Hands `event`, the mouse over the page `window`, to Wings' window `parent` where it is there.
fn hand_over(event: &NSEvent, window: &NSWindow, parent: &NSWindow) {
    let kind = event.r#type();
    let Some(copy) = in_wings(event, kind, window, parent) else { return };
    // A move reaches a window's view through its tracking area, which is the page's here.
    match parent.contentView().as_deref().and_then(crate::web::mac::gpui_among) {
        Some(gpui) if kind == NSEventType::MouseMoved => gpui.mouseMoved(&copy),
        _ => parent.sendEvent(&copy),
    }
}

/// Whether Wings hears of a mouse event the page gets: a press beside what lies over the page.
fn beside_an_overlay(kind: NSEventType, covered: bool) -> bool {
    covered && matches!(kind, NSEventType::LeftMouseDown | NSEventType::RightMouseDown)
}

/// Tells GPUI of the press `event` in the page `window`, so a menu over the page closes, as it does for a press anywhere
/// else beside it: it stayed open over the page. As a left press whichever button it was, so nothing else opens, and
/// straight to GPUI's view, as Wings' window would take the keyboard from the page for it.
fn pressed_beside(event: &NSEvent, window: &NSWindow, parent: &NSWindow) {
    let Some(gpui) = parent.contentView().as_deref().and_then(crate::web::mac::gpui_among) else { return };
    if let Some(down) = in_wings(event, NSEventType::LeftMouseDown, window, parent) {
        gpui.mouseDown(&down);
    }
    if let Some(up) = in_wings(event, NSEventType::LeftMouseUp, window, parent) {
        gpui.mouseUp(&up);
    }
}

/// Follows the mouse over the pages' and popups' windows, from the mouse events the app hands out: a press gives the
/// keyboard to the window pressed first (`takes_keys_on_press`), and the pointer going from another window into one of
/// theirs tells GPUI it left (`pointer_left`), once each time. Over a page a dialog's backdrop lies over, Wings' window
/// hears them in the page's place (`under_dialog`). Installed once.
pub fn follow_mouse() {
    thread_local!(static ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    thread_local!(static IN_PAGE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if ON.replace(true) {
        return;
    }
    let block = block2::RcBlock::new(|event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        let Some(mtm) = objc2::MainThreadMarker::new() else { return event.as_ptr() };
        // SAFETY: AppKit hands the event it is about to send, alive for this call, on the main thread.
        let event_ref = unsafe { event.as_ref() };
        let Some(window) = event_ref.window(mtm) else { return event.as_ptr() };
        let in_page = frameless::is_marked(&window);
        if in_page && super::page::is_dimmed(&window) {
            if let (UnderDialog::Wings, Some(parent)) = (under_dialog(event_ref.r#type()), window.parentWindow()) {
                hand_over(event_ref, &window, &parent);
            }
            return std::ptr::null_mut();
        }
        if in_page && beside_an_overlay(event_ref.r#type(), super::page::is_covered(&window))
            && let Some(parent) = window.parentWindow()
        {
            pressed_beside(event_ref, &window, &parent);
        }
        if matches!(event_ref.r#type(), NSEventType::LeftMouseDown | NSEventType::RightMouseDown) {
            if in_page {
                super::page::pressed(&window);
            }
            let app = NSApplication::sharedApplication(mtm);
            let key = app.keyWindow();
            if app.isActive() && takes_keys_on_press(&*window, key.as_deref(), |window| frameless::is_marked(window)) {
                window.makeKeyWindow();
            }
            return event.as_ptr();
        }
        if !matches!(event_ref.r#type(), NSEventType::MouseMoved | NSEventType::MouseEntered | NSEventType::LeftMouseDragged) {
            return event.as_ptr();
        }
        if in_page && !IN_PAGE.replace(true)
            && let Some(parent) = window.parentWindow()
        {
            pointer_left(&parent);
        }
        if !in_page {
            IN_PAGE.set(false);
        }
        event.as_ptr()
    });
    let mask = NSEventMask::MouseMoved
        | NSEventMask::MouseEntered
        | NSEventMask::CursorUpdate
        | NSEventMask::ScrollWheel
        | NSEventMask::Magnify
        | NSEventMask::LeftMouseDown
        | NSEventMask::LeftMouseUp
        | NSEventMask::LeftMouseDragged
        | NSEventMask::RightMouseDown
        | NSEventMask::RightMouseUp
        | NSEventMask::RightMouseDragged
        | NSEventMask::OtherMouseDown;
    // SAFETY: the block returns the event it was given. The monitor lasts as long as the app, so it is never removed.
    std::mem::forget(unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &block) });
}

/// A key press as `keys` reads it. A modifier pressed alone is none: CEF hands it as a key down too, and AppKit throws
/// when asked for its characters.
pub fn press_of(event: &NSEvent) -> Option<Press> {
    if !matches!(event.r#type(), NSEventType::KeyDown | NSEventType::KeyUp) {
        return None;
    }
    let flags = event.modifierFlags();
    let key = match named_key(event.keyCode()) {
        Some(named) => named.to_owned(),
        None => event.charactersIgnoringModifiers()?.to_string().to_lowercase(),
    };
    (!key.is_empty()).then(|| Press {
        key,
        cmd: flags.contains(NSEventModifierFlags::Command),
        ctrl: flags.contains(NSEventModifierFlags::Control),
        alt: flags.contains(NSEventModifierFlags::Option),
        shift: flags.contains(NSEventModifierFlags::Shift),
    })
}

/// Hands the press `event` to Wings' window `parent`, which takes the keyboard (`take`): Cmd-T opens a Wings tab, Cmd-K
/// the palette, as anywhere else in Wings. A key the page acts on without a field of Wings' (zoom, reload) leaves the
/// keyboard in the web page: the window hears the press all the same.
pub fn to_wings(event: &NSEvent, parent: &NSWindow, take: bool) {
    if take {
        parent.makeKeyWindow();
    }
    let (Some(characters), Some(ignoring)) = (event.characters(), event.charactersIgnoringModifiers()) else { return };
    let copy = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        event.r#type(),
        event.locationInWindow(),
        event.modifierFlags(),
        event.timestamp(),
        parent.windowNumber(),
        None,
        &characters,
        &ignoring,
        event.isARepeat(),
        event.keyCode(),
    );
    // Straight to Wings' window, on the next turn, out of the page's handling of the press: AppKit hands a posted key
    // press only to the key window.
    if let Some(copy) = copy {
        let parent = parent.retain();
        super::next_turn(move || parent.sendEvent(&copy));
    }
}

#[cfg(test)]
mod tests {
    use super::{UnderDialog, beside_an_overlay, press_of, takes_keys_on_press, under_dialog};

    /// A menu's items over a page took no click: a window that was ever told, false included, keeps the presses on its
    /// clear parts (tried on macOS 27 with two windows and `+[NSWindow windowNumberAtPoint:belowWindowWithWindowNumber:]`),
    /// and pages were told at every overlay, to follow a dialog's backdrop. Chrome's own call is left out by
    /// `frameless::leave_clear_parts`.
    #[test]
    fn a_pages_window_is_never_told_to_ignore_the_mouse_so_its_clear_parts_let_presses_through() {
        assert!(!include_str!("page.rs").contains("setIgnoresMouseEvents("));
    }

    /// A menu over a page stayed open when the page beside it was pressed: only the page heard the press.
    #[test]
    fn wings_hears_of_a_press_in_a_page_something_lies_over_and_of_nothing_else_there() {
        use objc2_app_kit::NSEventType as Kind;
        for kind in [Kind::LeftMouseDown, Kind::RightMouseDown] {
            assert!(beside_an_overlay(kind, true) && !beside_an_overlay(kind, false));
        }
        for kind in [Kind::MouseMoved, Kind::LeftMouseUp, Kind::ScrollWheel, Kind::LeftMouseDragged] {
            assert!(!beside_an_overlay(kind, true), "{kind:?}");
        }
    }

    #[test]
    fn under_a_dialogs_backdrop_wings_hears_presses_and_moves_and_the_page_hears_nothing() {
        use objc2_app_kit::NSEventType as Kind;
        for kind in [Kind::MouseMoved, Kind::LeftMouseDown, Kind::LeftMouseUp, Kind::LeftMouseDragged, Kind::RightMouseDown, Kind::RightMouseUp] {
            assert_eq!(under_dialog(kind), UnderDialog::Wings, "{kind:?}");
        }
        for kind in [Kind::ScrollWheel, Kind::Magnify, Kind::MouseEntered, Kind::CursorUpdate, Kind::OtherMouseDown] {
            assert_eq!(under_dialog(kind), UnderDialog::Nobody, "{kind:?}");
        }
    }

    /// Shift or Cmd pressed alone in a page reads as no press: CEF hands it as a key down, and asking AppKit for the
    /// characters of a modifier's event threw, which ended Wings.
    #[test]
    fn a_modifier_pressed_alone_is_no_press() {
        use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
        use objc2_foundation::{NSPoint, NSString};
        let event = |kind, flags, characters: &str, key_code| {
            let characters = NSString::from_str(characters);
            NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(kind, NSPoint::new(0.0, 0.0), flags, 0.0, 0, None, &characters, &characters, false, key_code).unwrap()
        };
        let shift = event(NSEventType::FlagsChanged, NSEventModifierFlags::Shift, "", 56);
        assert!(press_of(&shift).is_none());
        let cmd_t = event(NSEventType::KeyDown, NSEventModifierFlags::Command, "t", 17);
        assert!(press_of(&cmd_t).is_some_and(|press| press.key == "t" && press.cmd));
    }

    /// A press gives the keyboard first only when it moves between Wings' window and a page's or a popup's: a press in
    /// the window that has it, or between two windows that are neither, is AppKit's as ever.
    #[test]
    fn a_press_moving_the_keyboard_between_wings_and_a_page_gives_it_first() {
        let page = |window: &&str| *window == "page" || *window == "popup";
        assert!(takes_keys_on_press(&"wings", Some(&"page"), page), "a Wings tab after typing in the page");
        assert!(takes_keys_on_press(&"popup", Some(&"wings"), page), "a popup's button while Wings has the keyboard");
        assert!(takes_keys_on_press(&"page", Some(&"popup"), page));
        assert!(takes_keys_on_press(&"page", None, page));
        for (pressed, key) in [("wings", Some("wings")), ("page", Some("page")), ("wings", Some("settings")), ("wings", None)] {
            assert!(!takes_keys_on_press(&pressed, key.as_ref(), page), "{pressed} with {key:?} key");
        }
    }
}
