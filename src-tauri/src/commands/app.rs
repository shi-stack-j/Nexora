use serde::Serialize;

#[derive(Serialize)]
pub struct AppStatus {
    pub application: String,
    pub version: String,
    pub status: String,
}

#[tauri::command]
pub fn get_app_status() -> AppStatus {
    AppStatus {
        application: "VeilCopilot".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        status: "ready".to_string(),
    }
}
