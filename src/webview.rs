//! The pane that shows the site's page. On macOS it is a `WKWebView` that Rune's layout places
//! and sizes; elsewhere there is no web view to embed and the pane offers the browser instead.

use rune::NativeView;

pub struct WebPane {
    /// The box in the layout that the web view fills.
    pub slot: NativeView,
    /// The address the web view was last sent to.
    loaded: Option<String>,
    #[cfg(target_os = "macos")]
    view: Option<objc2::rc::Retained<objc2_web_kit::WKWebView>>,
}

impl WebPane {
    pub const EMBEDS: bool = cfg!(target_os = "macos");

    pub fn new() -> WebPane {
        WebPane {
            slot: NativeView::new(),
            loaded: None,
            #[cfg(target_os = "macos")]
            view: None,
        }
    }

    /// Points the pane at `url`. The web view can only be made once its box is in the window,
    /// so this returns true when the caller should try again shortly.
    pub fn show(&mut self, url: &str) -> bool {
        #[cfg(target_os = "macos")]
        {
            if self.view.is_none() {
                if !self.slot.in_window() {
                    return true;
                }
                self.view = mac::attach(&self.slot);
            }
            if let Some(view) = &self.view {
                if self.loaded.as_deref() != Some(url) {
                    mac::load(view, url);
                }
            }
        }
        self.loaded = Some(url.to_string());
        false
    }

    /// Whether the page is still loading. Scrolling it has to wait until it is not.
    pub fn loading(&self) -> bool {
        #[cfg(target_os = "macos")]
        if let Some(view) = &self.view {
            return mac::loading(view);
        }
        false
    }

    /// Scrolls the page to the heading that reads `heading`, or to the top without one. The
    /// site may set a heading differently than the Markdown has it (curly quotes, no markup),
    /// so only its letters and digits are compared.
    pub fn scroll_to_heading(&self, heading: Option<&str>) {
        let script = match heading {
            Some(heading) => format!(
                "(function(t){{var n=function(s){{return s.toLowerCase().replace(/[^\\p{{L}}\\p{{N}}]+/gu,'')}};for(var h of document.querySelectorAll('h1,h2,h3,h4,h5,h6')){{if(n(h.textContent)===n(t)){{h.scrollIntoView({{behavior:'smooth',block:'start'}});return}}}}}})({})",
                serde_json::Value::from(heading)
            ),
            None => "window.scrollTo({top:0,behavior:'smooth'})".to_string(),
        };
        #[cfg(target_os = "macos")]
        if let Some(view) = &self.view {
            mac::run(view, &script);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = script;
    }

    /// Loads the page again. A dev server reloads the page itself on save; this is for when it
    /// did not.
    pub fn reload(&mut self) {
        #[cfg(target_os = "macos")]
        if let Some(view) = &self.view {
            mac::reload(view);
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::NSView;
    use objc2_foundation::{NSString, NSURL, NSURLRequest};
    use objc2_web_kit::{WKWebView, WKWebViewConfiguration};
    use rune::NativeView;
    use rune::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// Creates the web view inside the slot's container, which sizes its subviews to itself.
    pub fn attach(slot: &NativeView) -> Option<Retained<WKWebView>> {
        let mtm = MainThreadMarker::new()?;
        let handle = slot.window_handle().ok()?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else { return None };
        // SAFETY: the handle is the slot's live container `NSView`, and this runs on the main
        // thread, where AppKit views may be used.
        let container: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
        let configuration = unsafe { WKWebViewConfiguration::new(mtm) };
        let web = unsafe { WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), container.bounds(), &configuration) };
        container.addSubview(&web);
        slot.set_occupied(true);
        Some(web)
    }

    pub fn load(web: &WKWebView, url: &str) {
        let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) else { return };
        let request = NSURLRequest::requestWithURL(&url);
        unsafe { web.loadRequest(&request) };
    }

    pub fn reload(web: &WKWebView) {
        unsafe { web.reload() };
    }

    pub fn loading(web: &WKWebView) -> bool {
        unsafe { web.isLoading() }
    }

    pub fn run(web: &WKWebView, script: &str) {
        unsafe { web.evaluateJavaScript_completionHandler(&NSString::from_str(script), None) };
    }
}
