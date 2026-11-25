package com.youfeat.scripteditor

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.enableEdgeToEdge
import java.io.File

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    handleShareIntent(intent)
  }

  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    setIntent(intent)
    handleShareIntent(intent)
  }

  /**
   * 从「分享到 / 用其他应用打开」进来的文件，先复制到应用私有目录，
   * 再把绝对路径通过 JNI 交给 Rust（Rust 侧存起来等前端取）。
   */
  @Suppress("DEPRECATION")
  private fun handleShareIntent(intent: Intent?) {
    if (intent == null) return
    val action = intent.action ?: return
    if (action != Intent.ACTION_SEND && action != Intent.ACTION_VIEW) return
    val uri: Uri? = intent.data ?: (intent.getParcelableExtra(Intent.EXTRA_STREAM) as? Uri)
    if (uri == null) return
    try {
      val dir = File(filesDir, "shared")
      if (!dir.exists()) dir.mkdirs()
      val out = File(dir, "shared-" + System.currentTimeMillis() + ".md")
      contentResolver.openInputStream(uri)?.use { input ->
        out.outputStream().use { output -> input.copyTo(output) }
      }
      notifySharedPath(out.absolutePath)
    } catch (e: Exception) {
      // 读不到就算了，正常启动照旧
    }
  }

  private external fun notifySharedPath(path: String)
}
