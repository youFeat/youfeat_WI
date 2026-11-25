# 脚本编辑器（Tauri 2 · 桌面 + 安卓）

把 `脚本编辑器.html` 这个单文件前端页面装进了一个最小的 Tauri 2 外壳（官方 `create-tauri-app` 的 vanilla 模板，纯 HTML/CSS/JS，没有打包器）。仓库里不带 `node_modules`，依赖在打包机 / GitHub Actions 里现装。

```
script-editor-tauri/
├─ .github/workflows/android.yml   # 安卓 APK 云打包（GitHub Actions）
├─ src/index.html                  # 你的前端页面（含桌面/安卓的文件读写适配）
├─ src-tauri/
│  ├─ Cargo.toml                   # tauri 2 + plugin-dialog + plugin-fs
│  ├─ tauri.conf.json              # 应用名、包名、版本、窗口、打包元信息、Android minSdk
│  ├─ capabilities/default.json    # dialog / fs 权限
│  └─ src/lib.rs                   # read_text_file / write_text_file 两个命令
├─ package.json                    # npm run dev / build / android:*
└─ package-lock.json               # CI 里 npm ci 用
```

## 页面做了哪些适配

页面内容、样式、Markdown 解析渲染逻辑**原样保留**，只加了一层很薄的桥接，浏览器里双击打开这份 `index.html` 时行为完全不变：

- **桌面端**（Windows/macOS/Linux）：打开文件走系统「打开」对话框 → Rust 读文本；Ctrl+S 记住完整路径直接覆盖原文件，没打开过文件时弹「另存为」。
- **安卓端**：系统文件选择器（SAF）返回的是 `content://` URI，`std::fs` 打不开，所以改走 `tauri-plugin-fs`（官方插件，专门处理这种 URI）；保存同样走「另存为」写回。
- 窗口配置里 `dragDropEnabled: false`，拖 `.md` 进窗口时仍由网页自己接住。

## 安卓：一条命令的云打包

`.github/workflows/android.yml` 已经写好，推到 GitHub 后在 Actions 里点 **Run workflow**（或者打一个 `v*` 的 tag）即可，全程云端，本地什么都不用装：

- JDK 17 + Android SDK（platform 35/36、build-tools 35/36）+ NDK 27 + Rust（四个安卓 target）
- `npm ci` → `npx tauri android init --ci` → `npx tauri android build --apk --ci`
- 签名：仓库里配了 `ANDROID_KEY_BASE64` / `ANDROID_KEY_ALIAS` / `ANDROID_KEY_PASSWORD` 三个 secret 就用正式 keystore；没配就现场生成一个一次性 keystore，保证打出来的 APK **能直接安装**
- 产物在 workflow 的 Artifacts 里，`ScriptEditor-apk`，解压即得 `.apk`

如果 Tauri 工程不在仓库根目录（比如你把整个桌面文件夹都推上去了），给 workflow 里每个 `run` 步骤补一行 `working-directory: script-editor-tauri`。

### 想用正式签名（上架 / 长期分发）

```bash
keytool -genkeypair -v -keystore release.jks -storetype JKS -alias upload \
  -keyalg RSA -keysize 2048 -validity 10000
base64 -i release.jks   # macOS/Linux；Windows: certutil -encode release.jks out.txt
```

把输出存成 `ANDROID_KEY_BASE64` secret，再配上 alias 和密码即可。keystore 文件本身**不要**提交到仓库。

### 安卓构建的注意点

- `src-tauri/gen/android` 是 `tauri android init` 现生成的，不在仓库里。想永久改 `AndroidManifest.xml`（加权限、改图标、改包名）就要么在 workflow 里 init 之后打补丁，要么本地跑一次 init 然后把 `gen/android` 提交进仓库。
- 包名 `com.youfeat.scripteditor`，最低 SDK 24（`tauri.conf.json` 的 `bundle.android.minSdkVersion`），版本号取自 `version`，versionCode 由 CLI 按版本自动换算。
- 图标还是 Tauri 默认的。换成自己的：准备 1024×1024 png，跑 `npm run tauri icon 图标.png`（桌面和安卓图标会一起生成）。

## 桌面端

在本地构建桌面版才需要 Rust（本机 WebView2 和 VS 2022 的 MSVC 已就绪，只差 toolchain）：

```bash
npm install
npm run dev      # 开发
npm run build    # 产物：src-tauri/target/release/ScriptEditor.exe + bundle 下的 msi/nsis
```

## 想改的地方

- 应用名 / 窗口标题：`tauri.conf.json` → `productName`（ASCII，避免中文 exe 名）、`windows[0].title`
- 打包元信息：`bundle.publisher` / `copyright` / `category` / `shortDescription` / `longDescription`
- 需要「新建 / 最近打开 / 自动保存」时，在 `lib.rs` 里加命令，页面里用 `window.__TAURI__.core.invoke` 调用
