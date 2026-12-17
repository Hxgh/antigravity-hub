#[cfg(target_os = "macos")]
unsafe fn strip_titlebar_overlays(ns_window: &objc2_app_kit::NSWindow) {
    use objc2::rc::Retained;
    use objc2::ClassType;
    use objc2_app_kit::{NSControl, NSWindowButton};
    use objc2_foundation::NSObjectProtocol;

    if let Some(close_btn) = ns_window.standardWindowButton(NSWindowButton::CloseButton) {
        if let Some(titlebar_view) = close_btn.superview() {
            for sub in titlebar_view.subviews().iter() {
                if !sub.isKindOfClass(NSControl::class()) {
                    sub.setHidden(true);
                }
            }
            if let Some(container) = titlebar_view.superview() {
                for sub in container.subviews().iter() {
                    if !std::ptr::eq(Retained::as_ptr(&sub), Retained::as_ptr(&titlebar_view)) {
                        sub.setHidden(true);
                    }
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub fn configure_window(window: &tauri::WebviewWindow) {
    configure_window_with_compact(window, false);
}

#[cfg(target_os = "macos")]
pub fn configure_window_with_compact(window: &tauri::WebviewWindow, compact: bool) {
    use objc2::MainThreadOnly;
    use objc2_app_kit::{
        NSTitlebarSeparatorStyle, NSToolbar, NSWindow, NSWindowTitleVisibility,
        NSWindowToolbarStyle,
    };
    use objc2_foundation::{MainThreadMarker, NSString};

    let Ok(ptr) = window.ns_window() else {
        return;
    };
    if ptr.is_null() {
        return;
    }

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };

    unsafe {
        let ns_window = &*(ptr as *const NSWindow);
        let empty = NSString::from_str("");
        ns_window.setTitle(&empty);
        ns_window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        ns_window.setTitlebarAppearsTransparent(true);
        ns_window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
        ns_window.setMovable(true);

        if ns_window.toolbar().is_none() {
            let toolbar_id = NSString::from_str("antigravity-hub.unified-toolbar");
            let toolbar = NSToolbar::initWithIdentifier(NSToolbar::alloc(mtm), &toolbar_id);
            #[allow(deprecated)]
            toolbar.setShowsBaselineSeparator(false);
            ns_window.setToolbar(Some(&toolbar));
        }
        ns_window.setToolbarStyle(if compact {
            NSWindowToolbarStyle::UnifiedCompact
        } else {
            NSWindowToolbarStyle::Unified
        });

        strip_titlebar_overlays(ns_window);
    }
}

#[cfg(target_os = "macos")]
pub fn set_compact_header(window: &tauri::WebviewWindow, compact: bool) {
    configure_window_with_compact(window, compact);
}

#[cfg(target_os = "macos")]
pub fn refresh_window_chrome(window: &tauri::WebviewWindow) {
    use objc2_app_kit::NSWindow;
    use objc2_foundation::MainThreadMarker;

    let Ok(ptr) = window.ns_window() else {
        return;
    };
    if ptr.is_null() || MainThreadMarker::new().is_none() {
        return;
    }

    unsafe {
        let ns_window = &*(ptr as *const NSWindow);
        strip_titlebar_overlays(ns_window);
    }
}
