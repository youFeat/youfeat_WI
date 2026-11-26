// 脚本编辑器的外壳：桌面端用下面的命令直接读写文件，
// 安卓端走 dialog（系统文件选择器）+ fs 插件（content:// URI 由插件处理）。
// 前端页面在普通浏览器中打开时会自动退化为浏览器自身的文件 API。

use std::sync::Mutex;
use tauri::Manager;

mod lan;

/// 安卓端由「分享 / 用其他应用打开」启动时，MainActivity 会通过 JNI 把
/// 它复制到应用私有目录后的绝对路径塞进这里，前端启动后轮询取走。
static SHARED_FILE: Mutex<Option<String>> = Mutex::new(None);

/// 读取本地文本文件（容错处理非 UTF-8 与 BOM）
#[tauri::command]
fn read_text_file(path: String) -> Result<String, String> {
    let bytes = std::fs::read(&path).map_err(|e| format!("读取失败：{e}"))?;
    let text = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    };
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

/// 把文本写回本地文件（覆盖原文件）
#[tauri::command]
fn write_text_file(path: String, contents: String) -> Result<(), String> {
    std::fs::write(&path, contents).map_err(|e| format!("写入失败：{e}"))
}

/// 前端取走「分享进来的文件」路径（取一次就清空）
#[tauri::command]
fn take_shared_file() -> Option<String> {
    SHARED_FILE.lock().ok().and_then(|mut g| g.take())
}

/// 给安卓 MainActivity 的 native 方法提供实现
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_youfeat_scripteditor_MainActivity_notifySharedPath<'local>(
    mut env: jni::JNIEnv<'local>,
    _this: jni::objects::JObject<'local>,
    path: jni::objects::JString<'local>,
) {
    if let Ok(p) = env.get_string(&path) {
        let s: String = p.into();
        if let Ok(mut g) = SHARED_FILE.lock() {
            *g = Some(s);
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .setup(|app| {
            // 局域网互传：UDP 1298 发现 + TCP 1298 收发
            let lan = lan::Lan::new();
            lan::start(app.handle().clone(), &lan);
            app.manage(lan);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            read_text_file,
            write_text_file,
            take_shared_file,
            lan::lan_info,
            lan::lan_peers,
            lan::lan_send
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
