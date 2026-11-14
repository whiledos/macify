//! File shelf: files dropped on the island are listed, can be dragged back out,
//! and files dragged in from inside the webview are imported to a temp folder.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use base64::Engine;
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfItem {
    path: String,
    name: String,
    ext: String,
    is_dir: bool,
    thumb: Option<String>,
    thumb_is_icon: bool,
}

fn thumbnail(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg") {
        return None;
    }
    let img = image::open(path).ok()?.thumbnail(160, 160).to_rgba8();
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png)))
}

/// `shelf_info`: describe dropped paths for the tiles.
pub fn info(paths: Vec<String>) -> Vec<ShelfItem> {
    paths
        .into_iter()
        .filter_map(|p| {
            let path = PathBuf::from(&p);
            let meta = fs::metadata(&path).ok()?;
            let name = path.file_name()?.to_string_lossy().into_owned();
            let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            Some(ShelfItem {
                thumb: if meta.is_file() { thumbnail(&path) } else { None },
                thumb_is_icon: false,
                is_dir: meta.is_dir(),
                path: p,
                name,
                ext,
            })
        })
        .collect()
}

/// `shelf_import`: receive a file the webview dropped as 1 MiB chunks. The first call passes
/// `path = None` and gets back the temp path, later chunks append to it.
pub fn import(app: &AppHandle, name: &str, path: Option<String>, bytes: Vec<u8>) -> Result<String, String> {
    let target = match path {
        Some(p) => PathBuf::from(p),
        None => {
            let dir = app
                .path()
                .temp_dir()
                .map_err(|e| e.to_string())?
                .join("Islet")
                .join(format!("{:x}", crate::state::now_ms()));
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let safe: String = name.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).collect();
            let file = dir.join(safe);
            fs::File::create(&file).map_err(|e| e.to_string())?;
            file
        }
    };
    OpenOptions::new()
        .append(true)
        .open(&target)
        .and_then(|mut f| f.write_all(&bytes))
        .map_err(|e| e.to_string())?;
    Ok(target.to_string_lossy().into_owned())
}

/// `shelf_drag`: start a native drag-out of the given files. The result is reported with the
/// `shelf-dragged` event (`dropped` = the target accepted the files, so the UI removes the tile).
pub fn drag(app: &AppHandle, window: WebviewWindow, paths: Vec<String>, preview: Option<String>) {
    let png = preview
        .as_deref()
        .and_then(|p| p.strip_prefix("data:image/png;base64,"))
        .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok());
    let image = match png {
        Some(bytes) => drag::Image::Raw(bytes),
        None => drag::Image::Raw(Vec::new()),
    };
    let files: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    let handle = app.clone();
    let done_paths = paths.clone();
    // OLE drag-and-drop must run on the UI thread.
    let _ = app.run_on_main_thread(move || {
        let _ = drag::start_drag(
            &window,
            drag::DragItem::Files(files),
            image,
            move |result, _cursor| {
                let dropped = matches!(result, drag::DragResult::Dropped);
                let _ = handle.emit("shelf-dragged", json!({ "dropped": dropped, "paths": done_paths }));
            },
            drag::Options::default(),
        );
    });
}
