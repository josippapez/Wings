//! VoiceOver's way into the pages GPUI composites beside its own view (`gpui::NativeView`). GPUI's accessibility (AccessKit)
//! takes over the window's content view and answers only its own tree for the view's children, so a page was missing
//! from the window and VoiceOver never reached it. Over AccessKit's answers, the content view lists the pages that show
//! after Wings' own tree, finds the page under a point where a press there would go to it, and follows the keyboard into a
//! page that has it.

use std::{ffi::CString, ptr, sync::Mutex};

use objc2::{
    msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, ClassBuilder, Sel},
    sel,
};
use objc2_app_kit::NSView;
use objc2_foundation::{NSArray, NSObjectProtocol, NSPoint};

/// Each class made of a content view's class, after the class it was made of.
static MADE: Mutex<Vec<(&'static AnyClass, &'static AnyClass)>> = Mutex::new(Vec::new());

// AppKit's, which objc2-app-kit has behind a feature the app doesn't build.
unsafe extern "C-unwind" {
    fn NSAccessibilityUnignoredChildren(children: &NSArray<NSView>) -> *mut NSArray<AnyObject>;
}

/// Has the window's `content` view list, find and focus the pages GPUI composites in it, from now on.
pub(crate) fn reach_pages(content: &NSView) {
    let object: &AnyObject = content;
    let class = object.class();
    let mut made = MADE.lock().unwrap();
    if made.iter().any(|(_, reaching)| ptr::eq(*reaching, class)) {
        return;
    }
    let reaching = match made.iter().find(|(of, _)| ptr::eq(*of, class)) {
        Some((_, reaching)) => *reaching,
        None => {
            let name = CString::new(format!("WingsPagesOf{}", class.name().to_string_lossy())).expect("a class name");
            let mut builder = ClassBuilder::new(&name, class).expect("a new class");
            // SAFETY: each function takes and answers what its selector does.
            unsafe {
                builder.add_method(sel!(accessibilityChildren), children as unsafe extern "C-unwind" fn(_, _) -> _);
                builder.add_method(sel!(accessibilityHitTest:), hit_test as unsafe extern "C-unwind" fn(_, _, _) -> _);
                builder.add_method(sel!(accessibilityFocusedUIElement), focused as unsafe extern "C-unwind" fn(_, _) -> _);
            }
            let reaching = builder.register();
            made.push((class, reaching));
            reaching
        }
    };
    drop(made);
    // SAFETY: the view's own class with three methods added and no state of its own.
    unsafe { objc2::ffi::object_setClass(ptr::from_ref(object).cast_mut(), reaching) };
}

/// The class the class of `view` that `reach_pages` gave it was made of, whose answers it adds to.
fn made_of(view: &NSView) -> &'static AnyClass {
    let object: &AnyObject = view;
    let made = MADE.lock().unwrap();
    let mut class = Some(object.class());
    while let Some(current) = class {
        if let Some((of, _)) = made.iter().find(|(_, reaching)| ptr::eq(*reaching, current)) {
            return of;
        }
        class = current.superclass();
    }
    unreachable!("only a view `reach_pages` gave a class answers these")
}

/// The pages GPUI composites in `content` that show, each in the view GPUI holds it in.
fn pages(content: &NSView) -> Vec<Retained<NSView>> {
    let Some(holder) = AnyClass::get(c"GPUINativeViewContainer") else { return Vec::new() };
    content
        .subviews()
        .iter()
        .filter(|view| view.isKindOfClass(holder) && !view.isHidden())
        .flat_map(|view| view.subviews().to_vec())
        .collect()
}

/// The page under `point` on the screen, where a press there would go to it, and not to what Wings draws over it.
fn page_at(content: &NSView, point: NSPoint) -> Option<Retained<NSView>> {
    let window = content.window()?;
    let at = window.convertPointFromScreen(point);
    // SAFETY: AppKit's views, on the main thread.
    let at = match unsafe { content.superview() } {
        Some(frame) => frame.convertPoint_fromView(at, None),
        None => at,
    };
    let hit = content.hitTest(at)?;
    pages(content).into_iter().find(|page| hit.isDescendantOf(page))
}

/// Wings' own tree, then the pages that show.
unsafe extern "C-unwind" fn children(this: &NSView, _: Sel) -> *mut NSArray<AnyObject> {
    // SAFETY: NSView's own method, on the main thread.
    let own: Option<Retained<NSArray<AnyObject>>> = unsafe { msg_send![super(this, made_of(this)), accessibilityChildren] };
    let pages = pages(this);
    if pages.is_empty() {
        return own.map_or(ptr::null_mut(), Retained::autorelease_return);
    }
    // A page's own view may not be an element itself, so what of it is takes its place.
    // SAFETY: AppKit's function, given views; it answers an array it doesn't keep.
    let pages = unsafe { Retained::retain_autoreleased(NSAccessibilityUnignoredChildren(&NSArray::from_retained_slice(&pages))) };
    let all: Vec<_> = own.iter().chain(&pages).flat_map(|array| array.to_vec()).collect();
    Retained::autorelease_return(NSArray::from_retained_slice(&all))
}

unsafe extern "C-unwind" fn hit_test(this: &NSView, _: Sel, point: NSPoint) -> *mut AnyObject {
    let found: Option<Retained<AnyObject>> = match page_at(this, point) {
        // SAFETY: NSView's own method, on the main thread.
        Some(page) => unsafe { msg_send![&*page, accessibilityHitTest: point] },
        // SAFETY: as above.
        None => unsafe { msg_send![super(this, made_of(this)), accessibilityHitTest: point] },
    };
    found.map_or(ptr::null_mut(), Retained::autorelease_return)
}

unsafe extern "C-unwind" fn focused(this: &NSView, _: Sel) -> *mut AnyObject {
    let keys = this.window().and_then(|window| window.firstResponder()).and_then(|responder| responder.downcast::<NSView>().ok());
    let page = keys.and_then(|keys| pages(this).into_iter().find(|page| keys.isDescendantOf(page)));
    let found: Option<Retained<AnyObject>> = match page {
        // SAFETY: NSView's own method, on the main thread.
        Some(page) => unsafe { msg_send![&*page, accessibilityFocusedUIElement] },
        // SAFETY: as above.
        None => unsafe { msg_send![super(this, made_of(this)), accessibilityFocusedUIElement] },
    };
    found.map_or(ptr::null_mut(), Retained::autorelease_return)
}
