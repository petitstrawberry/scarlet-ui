//! Notifications of the browser.
use scarlet_ui_core::notification::{
    Notification, NotificationError, NotificationHandle, NotificationResult,
};
use web_sys::NotificationPermission;

pub(crate) fn show(notification: Notification, receipt: NotificationHandle) {
    // Missing in some embedded browsers.
    if !js_sys::Reflect::has(&js_sys::global(), &"Notification".into()).unwrap_or(false) {
        return receipt.complete(Err(NotificationError::Unsupported(
            "this browser has no notifications".into(),
        )));
    }
    match web_sys::Notification::permission() {
        NotificationPermission::Granted => receipt.complete(create(&notification)),
        NotificationPermission::Denied => receipt.complete(Err(NotificationError::Denied)),
        _ => match web_sys::Notification::request_permission() {
            Ok(answer) => wasm_bindgen_futures::spawn_local(async move {
                let answer = wasm_bindgen_futures::JsFuture::from(answer).await;
                let granted = answer.is_ok_and(|answer| answer == "granted");
                receipt.complete(if granted {
                    create(&notification)
                } else {
                    Err(NotificationError::Denied)
                });
            }),
            Err(error) => {
                receipt.complete(Err(NotificationError::Platform(crate::describe(&error))));
            }
        },
    }
}

fn create(notification: &Notification) -> NotificationResult {
    let options = web_sys::NotificationOptions::new();
    options.set_body(&notification.body);
    // Browsers on phones refuse this, although they have the interface.
    web_sys::Notification::new_with_options(&notification.title, &options)
        .map(|_| ())
        .map_err(|error| NotificationError::Unsupported(crate::describe(&error)))
}
