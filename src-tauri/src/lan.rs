// 局域网互传：UDP 1298 广播发现同网段的其他「脚本编辑器」，TCP 1298 传文字 / 文件 / 文档同步。
// 桌面（Windows/macOS/Linux）和安卓走同一套代码，安卓只是保存目录不同。

use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, BufWriter, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream, UdpSocket},
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};

pub const PORT: u16 = 1298;
const APP_TAG: &str = "scripteditor";
const BEACON_EVERY: Duration = Duration::from_secs(2);
const PEER_TTL: Duration = Duration::from_secs(6);
const MAX_TEXT: usize = 16 * 1024 * 1024;
const MAX_FILE: u64 = 1024 * 1024 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Peer {
    pub id: String,
    pub name: String,
    pub ip: String,
}

#[derive(Serialize, Deserialize, Clone)]
struct Beacon {
    app: String,
    id: String,
    name: String,
    port: u16,
    /// true 表示「我要下线了」，收到就立刻移除
    #[serde(default)]
    bye: bool,
}

#[derive(Deserialize)]
struct Header {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    size: usize,
    #[serde(default)]
    from: String,
    #[serde(default)]
    from_name: String,
}

#[derive(Clone)]
pub struct Lan {
    pub id: String,
    pub name: String,
    peers: Arc<Mutex<HashMap<String, (Peer, Instant)>>>,
    /// 发现线程里绑定好的 UDP socket，退出时借它广播「下线」
    udp: Arc<Mutex<Option<Arc<UdpSocket>>>>,
}

impl Lan {
    pub fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let name = if cfg!(target_os = "android") {
            "安卓设备".to_string()
        } else {
            std::env::var("COMPUTERNAME")
                .or_else(|_| std::env::var("HOSTNAME"))
                .unwrap_or_else(|_| "电脑".to_string())
        };
        Self {
            id: format!("se-{nanos:x}"),
            name,
            peers: Arc::new(Mutex::new(HashMap::new())),
            udp: Arc::new(Mutex::new(None)),
        }
    }

    fn beacon(&self, bye: bool) -> Vec<u8> {
        serde_json::to_vec(&Beacon {
            app: APP_TAG.to_string(),
            id: self.id.clone(),
            name: self.name.clone(),
            port: PORT,
            bye,
        })
        .unwrap_or_default()
    }

    /// 关闭软件前调用：广播「下线」，让别的设备立刻把自己移出列表
    pub fn say_goodbye(&self) {
        let sock = self.udp.lock().ok().and_then(|g| g.clone());
        if let Some(sock) = sock {
            let b = self.beacon(true);
            for _ in 0..2 {
                let _ = sock.send_to(&b, ("255.255.255.255", PORT));
                for p in self.snapshot() {
                    let _ = sock.send_to(&b, (p.ip.as_str(), PORT));
                }
                thread::sleep(Duration::from_millis(60));
            }
        }
    }

    fn snapshot(&self) -> Vec<Peer> {
        let mut v: Vec<Peer> = self
            .peers
            .lock()
            .map(|g| g.values().map(|(p, _)| p.clone()).collect())
            .unwrap_or_default();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }

    fn upsert(&self, peer: Peer) {
        if let Ok(mut g) = self.peers.lock() {
            g.insert(peer.id.clone(), (peer, Instant::now()));
        }
    }

    fn remove(&self, id: &str) {
        if let Ok(mut g) = self.peers.lock() {
            g.remove(id);
        }
    }

    fn find(&self, id: &str) -> Option<Peer> {
        self.peers
            .lock()
            .ok()
            .and_then(|g| g.get(id).map(|(p, _)| p.clone()))
    }

    fn gc(&self) {
        if let Ok(mut g) = self.peers.lock() {
            g.retain(|_, (_, t)| t.elapsed() < PEER_TTL);
        }
    }
}

fn bind_udp() -> Option<UdpSocket> {
    for _ in 0..3 {
        if let Ok(s) = UdpSocket::bind(("0.0.0.0", PORT)) {
            return Some(s);
        }
        thread::sleep(Duration::from_millis(400));
    }
    None
}

fn bind_tcp() -> Option<TcpListener> {
    for _ in 0..6 {
        if let Ok(l) = TcpListener::bind(("0.0.0.0", PORT)) {
            return Some(l);
        }
        thread::sleep(Duration::from_millis(500));
    }
    None
}

/// 启动发现广播 + TCP 接收，两个线程都是后台常驻
pub fn start(app: AppHandle, lan: &Lan) {
    let (l1, l2) = (lan.clone(), lan.clone());

    thread::spawn(move || {
        let sock = match bind_udp() {
            Some(s) => s,
            None => return,
        };
        let _ = sock.set_broadcast(true);
        let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));

        // 把 socket 留给 say_goodbye 用
        if let Ok(clone) = sock.try_clone() {
            if let Ok(mut g) = l1.udp.lock() {
                *g = Some(Arc::new(clone));
            }
        }

        let mut last = Instant::now() - BEACON_EVERY;
        let mut buf = [0u8; 1024];
        loop {
            if last.elapsed() >= BEACON_EVERY {
                last = Instant::now();
                let b = l1.beacon(false);
                let _ = sock.send_to(&b, ("255.255.255.255", PORT));
                for p in l1.snapshot() {
                    let _ = sock.send_to(&b, (p.ip.as_str(), PORT));
                }
                l1.gc();
            }
            if let Ok((n, src)) = sock.recv_from(&mut buf) {
                if let Ok(b) = serde_json::from_slice::<Beacon>(&buf[..n]) {
                    if b.app == APP_TAG && b.id != l1.id {
                        if b.bye {
                            l1.remove(&b.id);
                        } else {
                            l1.upsert(Peer {
                                id: b.id,
                                name: b.name,
                                ip: src.ip().to_string(),
                            });
                        }
                    }
                }
            }
        }
    });

    thread::spawn(move || {
        let listener = match bind_tcp() {
            Some(l) => l,
            None => return,
        };
        for stream in listener.incoming().flatten() {
            let app = app.clone();
            let lan = l2.clone();
            thread::spawn(move || {
                let _ = handle_conn(app, &lan, stream);
            });
        }
    });
}

fn handle_conn(app: AppHandle, lan: &Lan, stream: TcpStream) -> std::io::Result<()> {
    // 大文件传得慢时别把连接提前掐掉
    let _ = stream.set_read_timeout(Some(Duration::from_secs(600)));
    let addr = stream.peer_addr().ok();

    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let h: Header = match serde_json::from_str(line.trim()) {
        Ok(h) => h,
        Err(_) => return Ok(()),
    };

    // 发件方也出现在对端列表里
    if !h.from.is_empty() {
        if let Some(a) = addr {
            lan.upsert(Peer {
                id: h.from.clone(),
                name: if h.from_name.is_empty() {
                    "对方".to_string()
                } else {
                    h.from_name.clone()
                },
                ip: a.ip().to_string(),
            });
        }
    }

    if h.kind == "file" {
        // 二进制文件：流式落盘到临时目录，等用户在聊天窗里决定保存 / 删除
        if h.size as u64 > MAX_FILE {
            let _ = app.emit(
                "lan-error",
                serde_json::json!({ "message": format!("「{}」超过 1GB，没有接收", h.name) }),
            );
            return Ok(());
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let dir = recv_dir(&app);
        std::fs::create_dir_all(&dir)?;
        let safe = safe_name(&h.name);
        let temp = dir.join(format!("{stamp}-{safe}"));

        let mut f = BufWriter::with_capacity(1024 * 1024, std::fs::File::create(&temp)?);
        let mut got: u64 = 0;
        let mut buf = vec![0u8; 1024 * 1024];
        while got < h.size as u64 {
            let want = std::cmp::min((h.size as u64 - got) as usize, buf.len());
            let n = reader.read(&mut buf[..want])?;
            if n == 0 {
                break;
            }
            f.write_all(&buf[..n])?;
            got += n as u64;
        }
        f.flush()?;
        drop(f);

        if got < h.size as u64 {
            // 没收全就别留半截文件，直接告诉用户
            let _ = std::fs::remove_file(&temp);
            let _ = app.emit(
                "lan-error",
                serde_json::json!({
                    "message": format!("「{}」传输中断了（收到 {} / {} 字节），让对方重发一次", h.name, got, h.size)
                }),
            );
            return Ok(());
        }

        let _ = app.emit(
            "lan-message",
            serde_json::json!({
                "from": h.from,
                "fromName": h.from_name,
                "kind": "file",
                "name": h.name,
                "size": h.size,
                "text": "",
                "path": temp.to_string_lossy(),
            }),
        );
        return Ok(());
    }

    if h.size > MAX_TEXT {
        return Ok(());
    }
    let mut body = vec![0u8; h.size];
    reader.read_exact(&mut body)?;
    let text = String::from_utf8_lossy(&body).into_owned();

    let _ = app.emit(
        "lan-message",
        serde_json::json!({
            "from": h.from,
            "fromName": h.from_name,
            "kind": h.kind,
            "name": h.name,
            "size": h.size,
            "text": text,
        }),
    );
    Ok(())
}

fn safe_name(name: &str) -> String {
    let safe = name.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
    if safe.is_empty() { "收到文件".to_string() } else { safe }
}

/// 收到的文件先放这里（应用缓存目录），用户点「保存」才挪到他选的位置
fn recv_dir(app: &AppHandle) -> PathBuf {
    app.path()
        .app_cache_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("lan-recv")
}


/* ───────── 给前端的命令 ───────── */

#[tauri::command]
pub fn lan_info(lan: tauri::State<'_, Lan>) -> serde_json::Value {
    serde_json::json!({ "id": lan.id, "name": lan.name, "port": PORT })
}

#[tauri::command]
pub fn lan_peers(lan: tauri::State<'_, Lan>) -> Vec<Peer> {
    lan.snapshot()
}

/// kind: text（聊天文字）/ doc（当前编辑中的文档）/ file（文件内容）
#[tauri::command]
pub fn lan_send(
    lan: tauri::State<'_, Lan>,
    to: String,
    kind: String,
    name: String,
    text: String,
) -> Result<(), String> {
    let peer = lan.find(&to).ok_or_else(|| "对方已离线，等它重新出现再试".to_string())?;
    let addr: SocketAddr = format!("{}:{}", peer.ip, PORT)
        .parse()
        .map_err(|_| "对方地址不合法".to_string())?;
    let mut stream =
        TcpStream::connect_timeout(&addr, Duration::from_secs(8)).map_err(|e| format!("连不上对方：{e}"))?;
    let _ = stream.set_write_timeout(Some(Duration::from_secs(120)));

    let body = text.as_bytes();
    let header = serde_json::json!({
        "type": kind,
        "name": name,
        "size": body.len(),
        "from": lan.id,
        "from_name": lan.name,
    })
    .to_string();

    stream
        .write_all(header.as_bytes())
        .and_then(|_| stream.write_all(b"\n"))
        .and_then(|_| stream.write_all(body))
        .and_then(|_| stream.flush())
        .map_err(|e| format!("发送失败：{e}"))?;
    Ok(())
}

fn connect_to(lan: &Lan, to: &str) -> Result<TcpStream, String> {
    let peer = lan
        .find(to)
        .ok_or_else(|| "对方已离线，等它重新出现再试".to_string())?;
    let addr: SocketAddr = format!("{}:{}", peer.ip, PORT)
        .parse()
        .map_err(|_| "对方地址不合法".to_string())?;
    let stream =
        TcpStream::connect_timeout(&addr, Duration::from_secs(8)).map_err(|e| format!("连不上对方：{e}"))?;
    let _ = stream.set_write_timeout(Some(Duration::from_secs(600)));
    Ok(stream)
}

/// 发任意文件（按磁盘路径 -> 分块流式发，不会把整个文件读进内存）
#[tauri::command]
pub fn lan_send_path(
    app: AppHandle,
    lan: tauri::State<'_, Lan>,
    to: String,
    path: String,
) -> Result<(), String> {
    let meta = std::fs::metadata(&path).map_err(|e| format!("读不了这个文件：{e}"))?;
    if meta.len() > MAX_FILE {
        return Err("文件太大了（上限 1GB）".to_string());
    }
    let name = std::path::Path::new(&path)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "文件".to_string());
    let mut file = std::fs::File::open(&path).map_err(|e| format!("读不了这个文件：{e}"))?;

    let mut stream = connect_to(&lan, &to)?;
    let total = meta.len();
    let header = serde_json::json!({
        "type": "file",
        "name": name,
        "size": total,
        "from": lan.id,
        "from_name": lan.name,
    })
    .to_string();
    stream
        .write_all(header.as_bytes())
        .and_then(|_| stream.write_all(b"\n"))
        .map_err(|e| format!("发送失败：{e}"))?;

    let mut buf = vec![0u8; 512 * 1024];
    let mut sent: u64 = 0;
    let mut mark: u64 = 0;
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("读文件出错：{e}"))?;
        if n == 0 {
            break;
        }
        stream
            .write_all(&buf[..n])
            .map_err(|e| format!("发送中断（已发 {sent} / {total} 字节）：{e}"))?;
        sent += n as u64;
        if sent - mark >= 8 * 1024 * 1024 || sent == total {
            mark = sent;
            let _ = app.emit(
                "lan-send-progress",
                serde_json::json!({
                    "to": to,
                    "name": name,
                    "sent": sent,
                    "total": total,
                }),
            );
        }
    }
    stream.flush().map_err(|e| format!("发送失败：{e}"))?;
    Ok(())
}

/// 安卓：按 SAF 的 content:// 直接流式发（用 fs 插件把 URI 解成真实文件描述符，不进 JS 内存）
#[tauri::command]
pub fn lan_send_uri(
    app: AppHandle,
    lan: tauri::State<'_, Lan>,
    to: String,
    uri: String,
    name: String,
    size: u64,
) -> Result<(), String> {
    let mut file = open_read(&app, &uri).map_err(|e| format!("打不开这个文件：{e}"))?;
    let total = if size > 0 {
        size
    } else {
        file.metadata().map(|m| m.len()).unwrap_or(0)
    };
    if total == 0 {
        return Err("读不到文件大小（可能是虚拟文件/云文件），先下载到本地再发".to_string());
    }
    if total > MAX_FILE {
        return Err("文件太大了（上限 1GB）".to_string());
    }

    let mut stream = connect_to(&lan, &to)?;
    let header = serde_json::json!({
        "type": "file",
        "name": name,
        "size": total,
        "from": lan.id,
        "from_name": lan.name,
    })
    .to_string();
    stream
        .write_all(header.as_bytes())
        .and_then(|_| stream.write_all(b"\n"))
        .map_err(|e| format!("发送失败：{e}"))?;

    let mut buf = vec![0u8; 512 * 1024];
    let mut sent: u64 = 0;
    let mut mark: u64 = 0;
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("读文件出错：{e}"))?;
        if n == 0 {
            break;
        }
        stream
            .write_all(&buf[..n])
            .map_err(|e| format!("发送中断（已发 {sent} / {total} 字节）：{e}"))?;
        sent += n as u64;
        if sent - mark >= 8 * 1024 * 1024 || sent == total {
            mark = sent;
            let _ = app.emit(
                "lan-send-progress",
                serde_json::json!({ "to": to, "name": name, "sent": sent, "total": total }),
            );
        }
    }
    stream.flush().map_err(|e| format!("发送失败：{e}"))?;
    if sent < total {
        return Err(format!("只发出 {sent} / {total} 字节，文件可能已被改动，重发一次"));
    }
    Ok(())
}

/// 按路径或 content:// URI 打开文件读（安卓的 URI 交给 fs 插件解成 fd）
fn open_read(app: &AppHandle, path: &str) -> std::io::Result<std::fs::File> {
    if path.starts_with("content://") || path.starts_with("file://") {
        #[cfg(target_os = "android")]
        {
            use tauri_plugin_fs::{FsExt, OpenOptions};
            let mut opts = OpenOptions::new();
            opts.read(true);
            return app.fs().open(fs_path(path)?, opts);
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = app;
            return Err(std::io::Error::other(
                "桌面端不能直接读 content://，请用路径发送",
            ));
        }
    }
    let _ = app;
    std::fs::File::open(path)
}

fn fs_path(path: &str) -> std::io::Result<tauri_plugin_fs::FilePath> {
    use std::str::FromStr;
    tauri_plugin_fs::FilePath::from_str(path).map_err(|e| std::io::Error::other(format!("地址不合法：{e:?}")))
}

/// 安卓：把收到的临时文件写进 SAF 选的 content:// 目标（流式拷贝，不进 JS 内存）
#[tauri::command]
pub fn lan_save_uri(app: AppHandle, temp: String, dest: String) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        use tauri_plugin_fs::{FsExt, OpenOptions};
        let mut src = std::fs::File::open(&temp).map_err(|e| format!("临时文件读不了：{e}"))?;
        let mut opts = OpenOptions::new();
        opts.read(false);
        opts.write(true);
        let dest_fp = fs_path(&dest).map_err(|e| format!("地址不合法：{e}"))?;
        let mut dst = app
            .fs()
            .open(dest_fp, opts)
            .map_err(|e| format!("打不开保存位置：{e}"))?;
        std::io::copy(&mut src, &mut dst).map_err(|e| format!("写入失败：{e}"))?;
        dst.flush().map_err(|e| format!("写入失败：{e}"))?;
        drop(dst);
        let _ = std::fs::remove_file(&temp);
        return Ok(());
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (&app, &temp, &dest);
        Err("这个命令只在安卓上用".to_string())
    }
}

/// 把收到的临时文件存到用户选的位置（保存完删掉临时文件）
#[tauri::command]
pub fn lan_save_temp(temp: String, dest: String) -> Result<(), String> {
    std::fs::copy(&temp, &dest).map_err(|e| format!("保存失败：{e}"))?;
    let _ = std::fs::remove_file(&temp);
    Ok(())
}

/// 删掉收到的临时文件
#[tauri::command]
pub fn lan_drop_temp(path: String) -> Result<(), String> {
    let _ = std::fs::remove_file(&path);
    Ok(())
}
