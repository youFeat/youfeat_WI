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

/* ───────── 双击文件打开（命令行参数 / 单实例转发） ───────── */

static LAUNCH_FILE: Mutex<Option<String>> = Mutex::new(None);

/// 从命令行里挑出第一个「存在且不是开关」的参数
fn pick_file_arg(args: &[String]) -> Option<String> {
    args.iter()
        .skip(1)
        .find(|a| !a.starts_with('-') && std::path::Path::new(a.as_str()).is_file())
        .cloned()
}

/// 前端启动后取一次「启动时带的文件」
#[tauri::command]
fn take_launch_file() -> Option<String> {
    LAUNCH_FILE.lock().ok().and_then(|mut g| g.take())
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

/* ───────── 安卓原生小插件（查文件名 / 删 SAF 文件） ───────── */

#[cfg(target_os = "android")]
mod native {
    use tauri::{
        plugin::{Builder, PluginHandle, TauriPlugin},
        Manager,
    };

    pub struct Native(pub Option<PluginHandle<tauri::Wry>>);

    pub fn init() -> TauriPlugin<tauri::Wry> {
        Builder::new("lan-native")
            .setup(|app, api| {
                // 注册不上也不让整个 app 起不来，只是这几个原生功能不可用
                match api.register_android_plugin("com.youfeat.scripteditor", "LanNativePlugin") {
                    Ok(handle) => {
                        app.manage(Native(Some(handle)));
                    }
                    Err(e) => {
                        eprintln!("lan-native 插件注册失败：{e}");
                        app.manage(Native(None));
                    }
                }
                Ok(())
            })
            .build()
    }
}

/// 安卓：自己开系统文件选择器，选任意文件（连 .log 这种也能看到），顺便拿到真实名字和大小
#[tauri::command]
fn lan_pick_file(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    #[cfg(target_os = "android")]
    {
        #[derive(serde::Deserialize)]
        struct Res {
            uri: String,
            #[serde(default)]
            name: String,
            #[serde(default)]
            size: u64,
        }
        let h = app.state::<native::Native>();
        let handle = h.0.as_ref().ok_or_else(|| "原生插件没起来，用不了这个功能".to_string())?;
        let r = handle
            .run_mobile_plugin::<Res>("pickFile", serde_json::json!({}))
            .map_err(|e| format!("打开文件选择器失败：{e}"))?;
        Ok(serde_json::json!({ "uri": r.uri, "name": r.name, "size": r.size }))
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Err("只在安卓上用".to_string())
    }
}

/// 安卓：自己开「另存为」对话框，位置随便挑
#[tauri::command]
fn lan_pick_save(app: tauri::AppHandle, name: String) -> Result<String, String> {
    #[cfg(target_os = "android")]
    {
        #[derive(serde::Deserialize)]
        struct Res {
            uri: String,
        }
        let h = app.state::<native::Native>();
        let handle = h.0.as_ref().ok_or_else(|| "原生插件没起来，用不了这个功能".to_string())?;
        let r = handle
            .run_mobile_plugin::<Res>("saveFile", serde_json::json!({ "name": name }))
            .map_err(|e| format!("打开保存对话框失败：{e}"))?;
        Ok(r.uri)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, name);
        Err("只在安卓上用".to_string())
    }
}

/// 安卓：从 content:// 查出真实文件名（拿不到就返回空串）
#[tauri::command]
fn lan_file_name(app: tauri::AppHandle, uri: String) -> Result<String, String> {
    #[cfg(target_os = "android")]
    {
        #[derive(serde::Deserialize)]
        struct Res {
            name: String,
        }
        let h = app.state::<native::Native>();
        let handle = h.0.as_ref().ok_or_else(|| "原生插件没起来，用不了这个功能".to_string())?;
        let r = handle
            .run_mobile_plugin::<Res>("displayName", serde_json::json!({ "uri": uri }))
            .map_err(|e| format!("查文件名失败：{e}"))?;
        return Ok(r.name);
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, uri);
        Err("只在安卓上用".to_string())
    }
}

/// 安卓：删除已经保存到 SAF 目标里的文件
#[tauri::command]
fn lan_remove_file(app: tauri::AppHandle, uri: String) -> Result<bool, String> {
    #[cfg(target_os = "android")]
    {
        #[derive(serde::Deserialize)]
        struct Res {
            ok: bool,
        }
        let h = app.state::<native::Native>();
        let handle = h.0.as_ref().ok_or_else(|| "原生插件没起来，用不了这个功能".to_string())?;
        let r = handle
            .run_mobile_plugin::<Res>("removeFile", serde_json::json!({ "uri": uri }))
            .map_err(|e| format!("删除失败：{e}"))?;
        return Ok(r.ok);
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, uri);
        Err("只在安卓上用".to_string())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default();

    #[cfg(target_os = "android")]
    {
        builder = builder.plugin(native::init());
    }

    // 已经开着软件时再双击文件：交给现有窗口处理（必须第一个注册）
    #[cfg(desktop)]
    {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            use tauri::Emitter;
            if let Some(p) = pick_file_arg(&argv) {
                let _ = app.emit("launch-file", p);
            }
        }));
    }

    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .setup(|app| {
            // 双击文件启动时，先把路径存起来等页面来取
            let args: Vec<String> = std::env::args().collect();
            if let Some(p) = pick_file_arg(&args) {
                if let Ok(mut g) = LAUNCH_FILE.lock() {
                    *g = Some(p);
                }
            }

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
            take_launch_file,
            lan_file_name,
            lan_pick_file,
            lan_pick_save,
            lan_remove_file,
            lan::lan_info,
            lan::lan_peers,
            lan::lan_send,
            lan::lan_send_path,
            lan::lan_send_uri,
            lan::lan_save_temp,
            lan::lan_save_uri,
            lan::lan_drop_temp
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            // 关闭软件时告诉同一网络里的其他设备「我下线了」
            if let tauri::RunEvent::Exit = event {
                if let Some(lan) = app.try_state::<lan::Lan>() {
                    lan.say_goodbye();
                }
            }
        });
}
