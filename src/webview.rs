//! The pane that shows the site's page. On macOS it is a `WKWebView` that Rune's layout places
//! and sizes; elsewhere there is no web view to embed and the pane offers the browser instead.

use rune::NativeView;

/// Told what was pressed in the page: the text of the paragraph, and the part of it before the
/// pointer.
pub type OnPress = Box<dyn Fn(String, String)>;

/// Runs in every page. A press on text (not on a link or a control, and not the end of
/// selecting some) reports the paragraph it was in and how far into it.
#[cfg(target_os = "macos")]
const PRESS_SCRIPT: &str = r#"(function () {
  if (window.__akapit) return;
  window.__akapit = true;
  document.addEventListener('click', function (event) {
    if (event.target.closest('a,button,input,textarea,select,summary,label,[role=button]')) return;
    if (String(window.getSelection()).length > 0) return;
    var block = event.target.closest('p,li,h1,h2,h3,h4,h5,h6,blockquote,pre,td,th,dd,dt,figcaption');
    if (!block) return;
    var before = '';
    var at = document.caretRangeFromPoint ? document.caretRangeFromPoint(event.clientX, event.clientY) : null;
    if (at && block.contains(at.startContainer)) {
      var lead = document.createRange();
      lead.setStart(block, 0);
      lead.setEnd(at.startContainer, at.startOffset);
      before = lead.toString();
    }
    window.webkit.messageHandlers.akapit.postMessage(JSON.stringify({ text: block.textContent.slice(0, 600), before: before.slice(0, 600) }));
  }, true);
})();"#;

pub struct WebPane {
    /// The box in the layout that the web view fills.
    pub slot: NativeView,
    /// The address the web view was last sent to.
    loaded: Option<String>,
    #[cfg(target_os = "macos")]
    on_press: Option<OnPress>,
    #[cfg(target_os = "macos")]
    view: Option<objc2::rc::Retained<objc2_web_kit::WKWebView>>,
}

impl WebPane {
    pub const EMBEDS: bool = cfg!(target_os = "macos");

    pub fn new(on_press: Option<OnPress>) -> WebPane {
        #[cfg(not(target_os = "macos"))]
        drop(on_press);
        WebPane {
            slot: NativeView::new(),
            loaded: None,
            #[cfg(target_os = "macos")]
            on_press,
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
                self.view = mac::attach(&self.slot, self.on_press.take());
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
    use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_app_kit::NSView;
    use objc2_foundation::{NSString, NSURL, NSURLRequest};
    use objc2_web_kit::{WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKUserScript, WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration};
    use rune::NativeView;
    use rune::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::{OnPress, PRESS_SCRIPT};

    struct Ivars {
        on_press: OnPress,
    }

    define_class!(
        // SAFETY: `NSObject` asks nothing of its subclasses, and this one has no `Drop`.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "AkapitPressHandler"]
        #[ivars = Ivars]
        struct PressHandler;

        unsafe impl NSObjectProtocol for PressHandler {}

        unsafe impl WKScriptMessageHandler for PressHandler {
            /// Receives what `PRESS_SCRIPT` posts.
            #[unsafe(method(userContentController:didReceiveScriptMessage:))]
            fn received(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
                let body = unsafe { message.body() };
                let Some(json) = body.downcast_ref::<NSString>() else { return };
                let Ok(pressed) = serde_json::from_str::<serde_json::Value>(&json.to_string()) else { return };
                let field = |name: &str| pressed[name].as_str().unwrap_or_default().to_string();
                (self.ivars().on_press)(field("text"), field("before"));
            }
        }
    );

    impl PressHandler {
        fn new(mtm: MainThreadMarker, on_press: OnPress) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(Ivars { on_press });
            // SAFETY: `NSObject`'s `init` takes no arguments and returns the object it was sent to.
            unsafe { msg_send![super(this), init] }
        }
    }

    /// Creates the web view inside the slot's container, which sizes its subviews to itself.
    pub fn attach(slot: &NativeView, on_press: Option<OnPress>) -> Option<Retained<WKWebView>> {
        let mtm = MainThreadMarker::new()?;
        let handle = slot.window_handle().ok()?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else { return None };
        // SAFETY: the handle is the slot's live container `NSView`, and this runs on the main
        // thread, where AppKit views may be used.
        let container: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
        let configuration = unsafe { WKWebViewConfiguration::new(mtm) };
        if let Some(on_press) = on_press {
            let handler = PressHandler::new(mtm, on_press);
            // SAFETY: main thread, and the controller keeps the handler and the script alive.
            unsafe {
                let controller = configuration.userContentController();
                controller.addScriptMessageHandler_name(ProtocolObject::from_ref(&*handler), &NSString::from_str("akapit"));
                let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(WKUserScript::alloc(mtm), &NSString::from_str(PRESS_SCRIPT), WKUserScriptInjectionTime::AtDocumentEnd, true);
                controller.addUserScript(&script);
            }
        }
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
