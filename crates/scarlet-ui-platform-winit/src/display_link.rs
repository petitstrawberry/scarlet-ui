//! The refreshes of the display that a window is on, from AppKit.
use crate::frame_pacing::FramePacing;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::AnyObject;
use objc2::{ClassType, DeclaredClass, declare_class, msg_send_id, mutability, sel};
use objc2_app_kit::NSView;
use objc2_foundation::{
    MainThreadMarker, NSObject, NSObjectProtocol, NSRunLoop, NSRunLoopCommonModes,
};
use objc2_quartz_core::CADisplayLink;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::rc::Rc;
use std::time::Instant;
use winit::window::Window;

declare_class!(
    struct Observer;

    // SAFETY: NSObject has no requirements for its subclasses, and the class
    // does not implement Drop.
    unsafe impl ClassType for Observer {
        type Super = NSObject;
        type Mutability = mutability::MainThreadOnly;
        const NAME: &'static str = "ScarletUIRefreshObserver";
    }

    impl DeclaredClass for Observer {
        type Ivars = Rc<FramePacing>;
    }

    unsafe impl Observer {
        #[method(displayRefreshed:)]
        fn display_refreshed(&self, link: &CADisplayLink) {
            // The run loop is awake now, so the event loop goes round and
            // finds the permission to draw.
            if !self.ivars().refreshed() {
                unsafe { link.setPaused(true) };
            }
        }
    }

    unsafe impl NSObjectProtocol for Observer {}
);

/// Tells a [`FramePacing`] about each refresh while frames are asked for.
pub(crate) struct DisplayLink {
    link: Retained<CADisplayLink>,
    pacing: Rc<FramePacing>,
}

impl DisplayLink {
    /// # Returns
    ///
    /// `None` before macOS 14, which has no such thing for a view.
    pub(crate) fn new(window: &Window, pacing: Rc<FramePacing>) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: Winit owns this view for as long as the window, and this is
        // the main thread.
        let view = unsafe { &*handle.ns_view.as_ptr().cast::<NSView>() };
        if !view.respondsToSelector(sel!(displayLinkWithTarget:selector:)) {
            return None;
        }
        let observer: Allocated<Observer> = mtm.alloc();
        let observer = observer.set_ivars(pacing.clone());
        // SAFETY: The signatures are those of NSObject and of NSView since
        // macOS 14. The link keeps the observer until it is invalidated.
        let link: Retained<CADisplayLink> = unsafe {
            let observer: Retained<Observer> = msg_send_id![super(observer), init];
            let observer: &AnyObject = &observer;
            msg_send_id![view, displayLinkWithTarget: observer, selector: sel!(displayRefreshed:)]
        };
        // Common modes, so that frames go on while a menu is open or the
        // window is resized.
        unsafe { link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes) };
        Some(Self { link, pacing })
    }

    /// Ask to draw one frame.
    pub(crate) fn request_frame(&self) {
        self.pacing.ask(Instant::now());
        unsafe { self.link.setPaused(false) };
    }

    pub(crate) fn pacing(&self) -> &FramePacing {
        &self.pacing
    }
}

impl Drop for DisplayLink {
    fn drop(&mut self) {
        // Also takes it off the run loop, which keeps it until then.
        unsafe { self.link.invalidate() };
    }
}
