package com.youfeat.scripteditor

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.result.ActivityResult
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

@InvokeArg
class UriArg {
    lateinit var uri: String
}

@InvokeArg
class SaveArg {
    lateinit var name: String
}

// 局域网互传用的安卓原生能力：
// - 自己开 ACTION_OPEN_DOCUMENT 选任意文件（系统自带的 GET_CONTENT 会漏掉 .log 这类文件）
// - 自己开 ACTION_CREATE_DOCUMENT 选保存位置（不受插件里空的 EXTRA_MIME_TYPES 限制）
// - 从 content:// 查真实文件名、大小，删除已保存的文件
@TauriPlugin
class LanNativePlugin(private val activity: Activity) : Plugin(activity) {

    private fun queryName(uri: Uri): String {
        try {
            activity.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) {
                    val i = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    if (i >= 0 && !c.isNull(i)) return c.getString(i) ?: ""
                }
            }
        } catch (e: Exception) {
        }
        return ""
    }

    private fun querySize(uri: Uri): Long {
        try {
            activity.contentResolver.query(uri, arrayOf(OpenableColumns.SIZE), null, null, null)?.use { c ->
                if (c.moveToFirst()) {
                    val i = c.getColumnIndex(OpenableColumns.SIZE)
                    if (i >= 0 && !c.isNull(i)) return c.getLong(i)
                }
            }
        } catch (e: Exception) {
        }
        return 0L
    }

    @Command
    fun displayName(invoke: Invoke) {
        val args = invoke.parseArgs(UriArg::class.java)
        val res = JSObject()
        res.put("name", queryName(Uri.parse(args.uri)))
        invoke.resolve(res)
    }

    @Command
    fun removeFile(invoke: Invoke) {
        val args = invoke.parseArgs(UriArg::class.java)
        var ok = false
        try {
            ok = activity.contentResolver.delete(Uri.parse(args.uri), null, null) > 0
        } catch (e: Exception) {
        }
        val res = JSObject()
        res.put("ok", ok)
        invoke.resolve(res)
    }

    @Command
    fun pickFile(invoke: Invoke) {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT)
        intent.addCategory(Intent.CATEGORY_OPENABLE)
        intent.type = "*/*"
        startActivityForResult(invoke, intent, "pickFileResult")
    }

    @ActivityCallback
    fun pickFileResult(invoke: Invoke, result: ActivityResult) {
        if (result.resultCode != Activity.RESULT_OK) {
            invoke.reject("已取消选择")
            return
        }
        val uri = result.data?.data
        if (uri == null) {
            invoke.reject("没选到文件")
            return
        }
        try {
            activity.contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
        } catch (e: Exception) {
        }
        val res = JSObject()
        res.put("uri", uri.toString())
        res.put("name", queryName(uri))
        res.put("size", querySize(uri))
        invoke.resolve(res)
    }

    @Command
    fun saveFile(invoke: Invoke) {
        val args = invoke.parseArgs(SaveArg::class.java)
        val intent = Intent(Intent.ACTION_CREATE_DOCUMENT)
        intent.addCategory(Intent.CATEGORY_OPENABLE)
        intent.type = "*/*"
        intent.putExtra(Intent.EXTRA_TITLE, args.name)
        startActivityForResult(invoke, intent, "saveFileResult")
    }

    @ActivityCallback
    fun saveFileResult(invoke: Invoke, result: ActivityResult) {
        if (result.resultCode != Activity.RESULT_OK) {
            invoke.reject("已取消保存")
            return
        }
        val uri = result.data?.data
        if (uri == null) {
            invoke.reject("没选到保存位置")
            return
        }
        val res = JSObject()
        res.put("uri", uri.toString())
        invoke.resolve(res)
    }
}
