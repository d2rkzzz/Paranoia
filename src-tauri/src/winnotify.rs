//! Mirrors Windows toast notifications into the notch, when the user turns
//! it on and grants access. Uses UserNotificationListener, the same API
//! notification-center replacements use. Everything stays on this PC:
//! titles are read locally and never sent anywhere. Paranoia's own toasts
//! are filtered out by the frontend so they do not echo back.
use serde::Serialize;
use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::NotificationKinds;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WinNote {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub body: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WinNotes {
    pub status: String, // allowed | denied | unspecified | error
    pub items: Vec<WinNote>,
}

fn status_name(s: UserNotificationListenerAccessStatus) -> &'static str {
    match s {
        UserNotificationListenerAccessStatus::Allowed => "allowed",
        UserNotificationListenerAccessStatus::Denied => "denied",
        _ => "unspecified",
    }
}

/// Current access status; with `request`, asks Windows to prompt the user
/// (the prompt only appears when access was never decided).
#[tauri::command]
pub async fn win_notifications_status(window: tauri::WebviewWindow, request: bool) -> String {
    // Only Settings asks for access; the WinRT prompt can block, so it runs
    // off the main thread.
    if window.label() != "settings" {
        return "error".into();
    }
    tauri::async_runtime::spawn_blocking(move || status_blocking(request))
        .await
        .unwrap_or_else(|_| "error".into())
}

fn status_blocking(request: bool) -> String {
    let Ok(listener) = UserNotificationListener::Current() else { return "error".into() };
    if request {
        if let Ok(op) = listener.RequestAccessAsync() {
            if let Ok(s) = op.join() {
                return status_name(s).into();
            }
        }
        return "error".into();
    }
    // The listener has no GetAccessStatus in the WinRT contract; access is
    // only reported by RequestAccessAsync, so a plain status read cannot
    // know without asking. The UI only calls this with request=true.
    "unspecified".into()
}

/// Toasts currently in the Windows notification center, newest last as
/// Windows returns them. Empty unless access is allowed.
#[tauri::command]
pub async fn win_notifications_recent(window: tauri::WebviewWindow) -> WinNotes {
    // Only the notch mirrors notifications. Reading the notification center
    // joins WinRT async ops, so keep it off the main thread.
    if window.label() != "notch" {
        return WinNotes { status: "error".into(), items: vec![] };
    }
    tauri::async_runtime::spawn_blocking(recent_blocking)
        .await
        .unwrap_or_else(|_| WinNotes { status: "error".into(), items: vec![] })
}

fn recent_blocking() -> WinNotes {
    let empty = |status: &str| WinNotes { status: status.into(), items: vec![] };
    let Ok(listener) = UserNotificationListener::Current() else { return empty("error") };
    // Asking every poll is safe: once decided, Windows returns the stored
    // answer without prompting again. It is also the only way to read it.
    let status = listener
        .RequestAccessAsync()
        .and_then(|op| op.join())
        .map(status_name)
        .unwrap_or("error");
    if status != "allowed" {
        return empty(status);
    }
    let Ok(op) = listener.GetNotificationsAsync(NotificationKinds::Toast) else { return empty("error") };
    let Ok(list) = op.join() else { return empty("error") };
    let mut items = Vec::new();
    for i in 0..list.Size().unwrap_or(0) {
        let Ok(n) = list.GetAt(i) else { continue };
        let app = n
            .AppInfo()
            .and_then(|a| a.DisplayInfo())
            .and_then(|d| d.DisplayName())
            .map(|s| s.to_string())
            .unwrap_or_default();
        let mut texts: Vec<String> = Vec::new();
        if let Ok(bindings) = n.Notification().and_then(|v| v.Visual()).and_then(|v| v.Bindings()) {
            if let Ok(b) = bindings.GetAt(0) {
                if let Ok(els) = b.GetTextElements() {
                    for j in 0..els.Size().unwrap_or(0) {
                        if let Ok(t) = els.GetAt(j).and_then(|e| e.Text()) {
                            let t = t.to_string();
                            if !t.trim().is_empty() {
                                texts.push(t);
                            }
                        }
                    }
                }
            }
        }
        if texts.is_empty() && app.is_empty() {
            continue;
        }
        items.push(WinNote {
            id: n.Id().unwrap_or(0),
            app,
            title: texts.first().cloned().unwrap_or_default(),
            body: texts.iter().skip(1).cloned().collect::<Vec<_>>().join(" "),
        });
    }
    WinNotes { status: "allowed".into(), items }
}
