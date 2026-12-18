//! Windows an extension opens itself (`windows.create`, `tabs.create`, its options page), as Chromium opens them
//! (`chromium::extensions::opened_window_may_go`): a page of that extension shows in a window of its own, as Bitwarden's
//! passkey window and its popped-out vault do, and a web page isn't opened. The window's page goes only to that
//! extension's pages, its frames where a page's frames may go, and it opens no window of its own.

use std::cell::RefCell;

use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::{Retained, Weak},
    runtime::{NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_app_kit::{NSBackingStoreType, NSWindow, NSWindowDelegate, NSWindowStyleMask};
use objc2_foundation::{NSNotification, NSPoint, NSRect, NSSize, NSString, NSURL, NSURLRequest};
use objc2_web_kit::{
    WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKUIDelegate, WKWebExtensionContext, WKWebExtensionController,
    WKWebExtensionWindowType, WKWebView,
};

use super::{Delegate, Tab, TabIvars, Tabs, TabsIvars};

/// The size of a window whose extension names none (`tabs.create`, an options page).
const WIDTH: f64 = 800.0;
const HEIGHT: f64 = 640.0;

pub(super) struct KeeperIvars {
    /// The extension's own address, `webkit-extension://<id>/`, which the page may go to.
    base: String,
    pub(super) window: Retained<NSWindow>,
    view: Retained<WKWebView>,
    pub(super) kind: WKWebExtensionWindowType,
    tabs: Weak<Tabs>,
    delegate: Weak<Delegate>,
    controller: Weak<WKWebExtensionController>,
}

define_class!(
    // SAFETY: NSObject has no rules for subclasses, and this has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = KeeperIvars]
    pub(super) struct Keeper;

    unsafe impl NSObjectProtocol for Keeper {}

    unsafe impl WKNavigationDelegate for Keeper {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide(&self, _view: &WKWebView, action: &WKNavigationAction, decide: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>) {
            // SAFETY: the action's request and frame, on the main thread.
            let (url, main_frame) = unsafe {
                let url = action.request().URL().and_then(|url| url.absoluteString()).map(|url| url.to_string()).unwrap_or_default();
                (url, action.targetFrame().is_none_or(|frame| frame.isMainFrame()))
            };
            let go = may_go(&self.ivars().base, &url, main_frame);
            decide.call((if go { WKNavigationActionPolicy::Allow } else { WKNavigationActionPolicy::Cancel },));
        }
    }

    unsafe impl WKUIDelegate for Keeper {
        /// The page closed its window (`window.close()`).
        #[unsafe(method(webViewDidClose:))]
        fn page_closed(&self, _view: &WKWebView) {
            self.ivars().window.close();
        }
    }

    unsafe impl NSWindowDelegate for Keeper {
        #[unsafe(method(windowWillClose:))]
        fn closing(&self, _notification: &NSNotification) {
            self.closed();
        }
    }
);

impl Keeper {
    /// Its window closed, by you, its page or the extension (`windows.remove`): the extensions hear of it, and Wings lets
    /// go of it once AppKit is done closing it.
    fn closed(&self) {
        let ivars = self.ivars();
        ivars.window.setDelegate(None);
        // SAFETY: the view's own delegates, on the main thread.
        unsafe {
            ivars.view.setNavigationDelegate(None);
            ivars.view.setUIDelegate(None);
        }
        let Some(tabs) = ivars.tabs.load() else { return };
        if let Some(controller) = ivars.controller.load() {
            // SAFETY: WebKit's call for a closed window, which closes its tab too, on the main thread.
            unsafe { controller.didCloseWindow(ProtocolObject::from_ref(&*tabs)) };
        }
        let Some(delegate) = ivars.delegate.load() else { return };
        let gone = {
            let mut opened = delegate.ivars().opened.borrow_mut();
            opened.iter().position(|opened| std::ptr::eq(&**opened, &*tabs)).map(|at| opened.remove(at))
        };
        // It holds this keeper, which AppKit is still calling: it goes once this event is over.
        if let Some(gone) = gone {
            let _ = Retained::autorelease_ptr(gone);
        }
    }
}

/// Opens in a window of its own the page of `urls` the extension of `context` asked to open, where `moved` is how many
/// of Wings' pages it asked to move there, at `frame` (AppKit's, NaN where it named none), focused or behind. Its window
/// to the extensions, which they heard of.
#[allow(clippy::too_many_arguments)]
pub(super) fn open(
    delegate: &Delegate,
    controller: &WKWebExtensionController,
    context: &WKWebExtensionContext,
    urls: &[String],
    moved: usize,
    frame: NSRect,
    kind: WKWebExtensionWindowType,
    focused: bool,
) -> Result<Retained<Tabs>, &'static str> {
    let mtm = MainThreadMarker::from(delegate);
    // SAFETY: the context's address, its pages' configuration and its name, on the main thread.
    let (base, configuration, name) = unsafe {
        let base = context.baseURL().absoluteString().map(|base| base.to_string()).unwrap_or_default();
        let name = context.webExtension().displayName().map(|name| name.to_string()).unwrap_or_default();
        (base, context.webViewConfiguration(), name)
    };
    let url = page_to_open(&base, urls, moved)?;
    let url = NSURL::URLWithString(&NSString::from_str(url)).ok_or("That isn't an address")?;
    let configuration = configuration.ok_or("The extension isn't loaded")?;
    let size = NSSize::new(finite_or(frame.size.width, WIDTH), finite_or(frame.size.height, HEIGHT));
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable | NSWindowStyleMask::Resizable;
    // SAFETY: AppKit's and WebKit's constructors, on the main thread. Wings holds the window, so AppKit doesn't let go of
    // it as it closes.
    let (window, view) = unsafe {
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), size),
            style,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        let view = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), NSRect::new(NSPoint::new(0.0, 0.0), size), &configuration);
        (window, view)
    };
    window.setContentView(Some(&view));
    window.setTitle(&NSString::from_str(&name));
    // The size the extension names is the whole window's, as in Chrome, title bar and all.
    let placed = frame.origin.x.is_finite() && frame.origin.y.is_finite();
    window.setFrame_display(NSRect::new(if placed { frame.origin } else { NSPoint::new(0.0, 0.0) }, size), false);
    if !placed {
        window.center();
    }
    let tabs = Tabs::alloc(mtm).set_ivars(TabsIvars { tabs: RefCell::default(), active: RefCell::new(None), own: RefCell::new(None) });
    // SAFETY: NSObject's `init`.
    let tabs: Retained<Tabs> = unsafe { msg_send![super(tabs), init] };
    let tab = Tab::alloc(mtm).set_ivars(TabIvars {
        view: Weak::new(&view),
        observer: Weak::default(),
        window: Weak::from_retained(&tabs),
        controller: Weak::new(controller),
        plugin: String::new(),
    });
    // SAFETY: NSObject's `init`.
    let tab: Retained<Tab> = unsafe { msg_send![super(tab), init] };
    tabs.ivars().tabs.borrow_mut().push(tab.clone());
    tabs.ivars().active.replace(Some(tab));
    let keeper = Keeper::alloc(mtm).set_ivars(KeeperIvars {
        base,
        window: window.clone(),
        view: view.clone(),
        kind,
        tabs: Weak::from_retained(&tabs),
        delegate: Weak::new(delegate),
        controller: Weak::new(controller),
    });
    // SAFETY: NSObject's `init`.
    let keeper: Retained<Keeper> = unsafe { msg_send![super(keeper), init] };
    // SAFETY: the keeper outlives its view's and window's use of it: it lets go of them as the window closes (`closed`).
    unsafe {
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*keeper)));
        view.setUIDelegate(Some(ProtocolObject::from_ref(&*keeper)));
    }
    window.setDelegate(Some(ProtocolObject::from_ref(&*keeper)));
    tabs.ivars().own.replace(Some(keeper));
    delegate.ivars().opened.borrow_mut().push(tabs.clone());
    // SAFETY: a request for the extension's own page, then WebKit's call for a new window, which opens its tab, on the
    // main thread.
    unsafe {
        view.loadRequest(&NSURLRequest::requestWithURL(&url));
        controller.didOpenWindow(ProtocolObject::from_ref(&*tabs));
    }
    // In front of Wings' window, without taking the keyboard from another app.
    if focused {
        window.makeKeyAndOrderFront(None);
    } else {
        window.orderFront(None);
    }
    Ok(tabs)
}

fn finite_or(value: f64, or: f64) -> f64 {
    if value.is_finite() && value > 0.0 { value } else { or }
}

/// Which of `urls` an extension asked to open, with `moved` of Wings' pages it asked to move there, opens in a window of
/// its own: one page of the extension at `base`, and nothing else.
fn page_to_open<'a>(base: &str, urls: &'a [String], moved: usize) -> Result<&'a str, &'static str> {
    if moved > 0 {
        return Err("Wings doesn't move its pages to another window");
    }
    match urls {
        [url] if may_go(base, url, true) => Ok(url),
        [_] => Err("Wings opens only the extension's own pages in a window of its own"),
        [] => Err("Wings has no start page to open"),
        _ => Err("Wings opens one page in a window"),
    }
}

/// Whether the page of the extension at `base` (`webkit-extension://<id>/`) in a window of its own may go to `url`: only
/// to that extension's pages, and a frame in it where a page's frame may go (`web::may_navigate`).
fn may_go(base: &str, url: &str, main_frame: bool) -> bool {
    if !main_frame {
        return crate::web::may_navigate(url, false);
    }
    let base = base.trim_end_matches('/');
    let named = base.strip_prefix("webkit-extension://").is_some_and(|id| !id.is_empty() && !id.contains(['/', '@', ':']));
    named && url.strip_prefix(base).is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::{may_go, page_to_open};

    const BASE: &str = "webkit-extension://bitwarden/";

    /// Bitwarden's passkey window shows its own page; a web page, another extension's page, this Mac's files and a blank
    /// page don't open, and a frame goes where a page's frame may.
    #[test]
    fn a_window_an_extension_opens_shows_only_that_extensions_page() {
        let passkey = "webkit-extension://bitwarden/popup/index.html?uilocation=popout#/fido2?sessionId=1";
        assert!(may_go(BASE, passkey, true));
        for elsewhere in [
            "https://evil.example/",
            "webkit-extension://other/page.html",
            "webkit-extension://bitwardenx/page.html",
            "webkit-extension://bitwarden@evil.example/",
            "webkit-extension://bitwarden",
            "file:///etc/passwd",
            "about:blank",
            "",
        ] {
            assert!(!may_go(BASE, elsewhere, true), "{elsewhere}");
        }
        assert!(!may_go("", passkey, true), "no address of its own");
        assert!(!may_go("file:///Users/", "file:///Users/me/secret", true), "only an extension's address");
        assert!(may_go(BASE, "https://vault.bitwarden.com/connector.html", false), "a frame of a site");
        assert!(!may_go(BASE, "file:///etc/passwd", false));
    }

    #[test]
    fn one_page_of_the_extension_opens_and_nothing_else_does() {
        let own = |urls: &[&str]| urls.iter().map(ToString::to_string).collect::<Vec<_>>();
        let popout = "webkit-extension://bitwarden/popup/index.html?uilocation=popout#/tabs/vault";
        assert_eq!(page_to_open(BASE, &own(&[popout]), 0), Ok(popout));
        assert!(page_to_open(BASE, &own(&["https://bitwarden.com/"]), 0).is_err(), "a web page");
        assert!(page_to_open(BASE, &own(&[]), 0).is_err(), "a start page");
        assert!(page_to_open(BASE, &own(&[popout, popout]), 0).is_err(), "several pages");
        assert!(page_to_open(BASE, &own(&[popout]), 1).is_err(), "one of Wings' pages moved");
    }
}
