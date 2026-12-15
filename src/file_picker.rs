//! Native, parented RDP file selection through the desktop portal.
use std::path::PathBuf;

use ashpd::{
    WindowIdentifier,
    desktop::{
        ResponseError,
        file_chooser::{FileFilter, OpenFileRequest},
    },
};
use gpui::{App, Task, Window};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

/// The foreground task retains the exported Wayland identifier until the picker
/// completes. X11 uses the launcher's native window ID. The display belongs to
/// the application and remains alive for the lifetime of this task.
pub fn pick(window: &Window, cx: &App) -> Task<Result<Option<PathBuf>, String>> {
    let handles = HasWindowHandle::window_handle(window)
        .and_then(|window_handle| {
            window
                .display_handle()
                .map(|display| (window_handle.as_raw(), display.as_raw()))
        })
        .map_err(|_| "Could not identify the launcher window for the file picker".to_string());
    cx.foreground_executor().spawn(async move {
        let (window, display) = handles?;
        let identifier = WindowIdentifier::from_raw_handle(&window, Some(&display)).await;
        let request = OpenFileRequest::default()
            .identifier(identifier)
            .title("Import RDP file")
            .accept_label("Import")
            .modal(true)
            .multiple(false)
            .directory(false)
            .filter(FileFilter::new("RDP files").glob("*.[rR][dD][pP]"))
            .send()
            .await
            .map_err(portal_error)?;
        let response = match request.response() {
            Ok(response) => response,
            Err(ashpd::Error::Response(ResponseError::Cancelled)) => return Ok(None),
            Err(error) => return Err(portal_error(error)),
        };
        let Some(uri) = response.uris().first() else {
            return Err("The file picker did not return a selected file".into());
        };
        let path = url::Url::parse(uri.as_str())
            .ok()
            .and_then(|url| url.to_file_path().ok())
            .ok_or("Choose an RDP file on this computer")?;
        Ok(Some(path))
    })
}

fn portal_error(error: ashpd::Error) -> String {
    match error {
        ashpd::Error::PortalNotFound(_) => "The desktop file picker is unavailable. Install or enable an xdg-desktop-portal file chooser backend.".into(),
        _ => "Could not open the desktop file picker. Check that your desktop portal is available and try again.".into(),
    }
}
