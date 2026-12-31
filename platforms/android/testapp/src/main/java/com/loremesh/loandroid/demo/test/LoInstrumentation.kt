package com.loremesh.loandroid.demo.test

import android.app.Activity
import android.app.Instrumentation
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.util.Log
import android.view.accessibility.AccessibilityNodeInfo
import com.loremesh.loandroid.LoAndroid
import com.loremesh.loandroid.LoCli
import com.loremesh.loandroid.LoCliResult
import com.loremesh.loandroid.TaskState
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

class LoInstrumentation : Instrumentation() {
    private val tag = "LO_ANDROID"
    private var args: Bundle? = null
    override fun onCreate(arguments: Bundle?) { super.onCreate(arguments); args = arguments; Log.i(tag, "onCreate phase=" + arguments?.getString("phase")); start() }

    private fun nodeText(n: AccessibilityNodeInfo): String =
        ((n.text?.toString() ?: "") + " " + (n.contentDescription?.toString() ?: "") + " " + (n.viewIdResourceName ?: "")).trim()

    private fun findLabel(root: AccessibilityNodeInfo?, labels: List<String>): AccessibilityNodeInfo? {
        if (root == null) return null
        val texts = listOfNotNull(root.text?.toString()?.trim(), root.contentDescription?.toString()?.trim())
        if (labels.any { l -> texts.any { it.equals(l, ignoreCase = true) } }) return root
        for (i in 0 until root.childCount) {
            val found = findLabel(root.getChild(i), labels)
            if (found != null) return found
        }
        return null
    }

    private fun dumpTree(n: AccessibilityNodeInfo?, depth: Int, sb: StringBuilder) {
        if (n == null || depth > 8) return
        sb.append("  ".repeat(depth)).append(nodeText(n)).append("\n")
        for (i in 0 until n.childCount) dumpTree(n.getChild(i), depth + 1, sb)
    }

    private fun clickText(labels: List<String>, timeoutMs: Long = 12000): Boolean {
        val end = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < end) {
            val root = uiAutomation.rootInActiveWindow
            val node = findLabel(root, labels)
            if (node != null) {
                val rect = android.graphics.Rect(); node.getBoundsInScreen(rect)
                Log.i(tag, "clickText match='${nodeText(node)}' class=${node.className} bounds=$rect")
                val pfd = uiAutomation.executeShellCommand("input tap ${rect.centerX()} ${rect.centerY()}")
                ParcelFileDescriptor.AutoCloseInputStream(pfd).use { it.readBytes() }
                return true
            }
            Thread.sleep(250)
        }
        val sb = StringBuilder(); dumpTree(uiAutomation.rootInActiveWindow, 0, sb)
        Log.i(tag, "UI_TREE_DUMP after failed click $labels:\n$sb")
        return false
    }

    private fun findTextContaining(root: AccessibilityNodeInfo?, fragment: String): Boolean {
        if (root == null) return false
        val texts = listOfNotNull(root.text?.toString(), root.contentDescription?.toString())
        if (texts.any { it.contains(fragment, ignoreCase = true) }) return true
        for (i in 0 until root.childCount) {
            if (findTextContaining(root.getChild(i), fragment)) return true
        }
        return false
    }

    private fun waitForTextContaining(fragment: String, timeoutMs: Long = 15000): Boolean {
        val end = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < end) {
            if (findTextContaining(uiAutomation.rootInActiveWindow, fragment)) return true
            Thread.sleep(250)
        }
        val sb = StringBuilder()
        dumpTree(uiAutomation.rootInActiveWindow, 0, sb)
        Log.i(tag, "UI_TREE_DUMP waiting for '$fragment':\n$sb")
        return false
    }

    private fun waitForSyncSuccessAfter(previousUpdatedAt: Long, timeoutMs: Long = 90000): Boolean {
        val prefs = targetContext.getSharedPreferences("lo_auto_sync", 0)
        val end = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < end) {
            if (prefs.getString("status", "") == "SUCCEEDED" &&
                prefs.getLong("updated_at", 0) > previousUpdatedAt
            ) {
                return true
            }
            Thread.sleep(200)
        }
        return false
    }

    private fun launchMainActivity() {
        val pfd = uiAutomation.executeShellCommand(
            "am start -W -n com.loremesh.loandroid.demo/.MainActivity"
        )
        val output = ParcelFileDescriptor.AutoCloseInputStream(pfd).use { String(it.readBytes()) }
        Log.i(tag, "MainActivity start: $output")
        Thread.sleep(1200)
    }

    private fun safGrant(lines: MutableList<String>, failed: () -> Unit) {
        val target = targetContext
        target.getSharedPreferences("lo_saf", 0).edit().remove("uri").commit()
        val authority = "com.loremesh.loandroid.demo.documents"
        val initial = DocumentsContract.buildDocumentUri(authority, "workspace")
        Log.i(tag, "SAF launching picker initial=$initial")
        val cmd = "am start -n com.loremesh.loandroid.demo/.SafTestActivity --es initial_uri " + initial.toString()
        val pfd = uiAutomation.executeShellCommand(cmd)
        val out = ParcelFileDescriptor.AutoCloseInputStream(pfd).use { String(it.readBytes()) }
        Log.i(tag, "am start result: $out")
        Thread.sleep(2500)
        val useFolder = clickText(listOf("使用此文件夹", "Use this folder", "USE THIS FOLDER"))
        lines.add((if (useFolder) "PASS" else "FAIL") + " SAF picker Use this folder click")
        if (useFolder) {
            val allow = clickText(listOf("允许", "ALLOW", "Allow", "确定"), 5000)
            Log.i(tag, "SAF allow click=$allow")
        }
        var uriStr: String? = null
        val end = System.currentTimeMillis() + 8000
        while (System.currentTimeMillis() < end) {
            uriStr = target.getSharedPreferences("lo_saf", 0).getString("uri", null)
            if (uriStr != null) break
            Thread.sleep(250)
        }
        if (uriStr == null) { lines.add("FAIL SAF persisted URI missing"); failed(); return }
        val uri = Uri.parse(uriStr)
        val persisted = target.contentResolver.persistedUriPermissions.any { it.uri == uri && it.isReadPermission && it.isWritePermission }
        lines.add((if (persisted) "PASS" else "FAIL") + " SAF grant persisted read+write uri=$uri")
        if (!persisted) failed()
    }

    private fun safVerify(lines: MutableList<String>, failed: () -> Unit) {
        val target = targetContext
        val uriStr = target.getSharedPreferences("lo_saf", 0).getString("uri", null)
        if (uriStr == null) { lines.add("FAIL SAF verify no saved uri"); failed(); return }
        val uri = Uri.parse(uriStr)
        val persisted = target.contentResolver.persistedUriPermissions.any { it.uri == uri && it.isReadPermission && it.isWritePermission }
        lines.add((if (persisted) "PASS" else "FAIL") + " SAF grant survives app force-stop (persisted after restart)")
        if (!persisted) { failed(); return }
        target.contentResolver.releasePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
        val remaining = target.contentResolver.persistedUriPermissions.any { it.uri == uri }
        lines.add((if (!remaining) "PASS" else "FAIL") + " SAF revoke releases persisted grant")
        if (remaining) failed()
    }

    private fun runCmd(name: String, argv: List<String>, cwd: File, env: Map<String, String>): Pair<Int, String> {
        if (!cwd.exists()) cwd.mkdirs()
        val pb = ProcessBuilder(argv).directory(cwd).redirectErrorStream(true)
        pb.environment().putAll(env)
        val proc = pb.start()
        val out = proc.inputStream.bufferedReader().readText()
        val rc = proc.waitFor()
        Log.i(tag, "CMD $name rc=$rc\n$out")
        return Pair(rc, out)
    }

    private fun mobileTests(lines: MutableList<String>, check: (Boolean, String) -> Unit) {
        val ctx = targetContext
        val nativeDir = File(ctx.applicationInfo.nativeLibraryDir)
        val lo = File(nativeDir, "liblo_cli.so")
        val lore = File(nativeDir, "liblore_cli.so")
        check(lo.canExecute(), "bundled lo CLI executable present: ${lo.absolutePath}")
        check(lore.canExecute(), "bundled lore CLI executable present: ${lore.absolutePath}")
        if (!lo.canExecute() || !lore.canExecute()) return
        val base = File(ctx.filesDir, "mobile-e2e").apply { deleteRecursively(); mkdirs() }
        val home = File(base, "home").apply { mkdirs() }
        val env = mapOf(
            "HOME" to home.absolutePath,
            "LO_LORE_BIN" to lore.absolutePath,
            "LO_IDENTITY" to "android-e2e@localhost",
            "TMPDIR" to base.absolutePath
        )
        val okJson = { text: String -> text.lines().any { it.contains("\"ok\":true") } }

        // Bundle export / verify / import on-device.
        val bundleDir = File(base, "bundle").apply { mkdirs() }
        File(bundleDir, "obj.txt").writeText("bundle-from-app")
        val bundleFile = File(base, "e2e.lob")
        var r = runCmd("bundle-export", listOf(lo.absolutePath, "--json", "bundle", "export", "--output", bundleFile.absolutePath,
            "--bundle-id", "android-app-bundle", "--object", "obj/a=obj.txt", "--new-head", "rev-1"), bundleDir, env)
        check(r.first == 0 && bundleFile.exists() && okJson(r.second), "on-device bundle export via bundled lo CLI")
        r = runCmd("bundle-verify", listOf(lo.absolutePath, "--json", "bundle", "verify", "--input", bundleFile.absolutePath), bundleDir, env)
        check(r.first == 0 && okJson(r.second) && r.second.contains("\"valid\":true"), "on-device bundle verify checksum/format")
        val bundleRepo = File(base, "bundle-repo").apply { mkdirs() }
        r = runCmd("bundle-import", listOf(lo.absolutePath, "--json", "bundle", "import", "--input", bundleFile.absolutePath,
            "--repo", bundleRepo.absolutePath, "--branch", "refs/heads/main", "--new-head", "rev-1"), bundleDir, env)
        val refs = File(bundleRepo, "refs.toml")
        check(r.first == 0 && okJson(r.second) && refs.exists() && refs.readText().contains("rev-1"), "on-device bundle import updates refs")

        // Local VCS + remote sync + clone + pull through bundled lo CLI and bundled lore CLI.
        val remoteBase = args?.getString("remote") ?: ""
        check(remoteBase.startsWith("lore://"), "remote URL argument provided for sync test")
        if (remoteBase.startsWith("lore://")) {
            val repoUrl = remoteBase.trimEnd('/') + "/android-app-e2e-" + System.currentTimeMillis()
            val a = File(base, "sync-a").apply { mkdirs() }
            val b = File(base, "sync-b")
            r = runCmd("sync-init", listOf(lo.absolutePath, "--json", "init", repoUrl, a.absolutePath), a, env)
            check(r.first == 0 && okJson(r.second) && File(a, ".lore").exists(), "on-device lo init creates repo via remote template")
            File(a, "f.txt").writeText("android-app-first")
            r = runCmd("sync-stage-1", listOf(lo.absolutePath, "--json", "stage", "."), a, env)
            check(r.first == 0 && okJson(r.second), "on-device lo stage scans/stages file")
            r = runCmd("sync-commit-1", listOf(lo.absolutePath, "--json", "commit", "android-first"), a, env)
            check(r.first == 0 && okJson(r.second) && r.second.contains("android-first"), "on-device lo commit succeeds")
            r = runCmd("sync-push-1", listOf(lo.absolutePath, "--json", "push"), a, env)
            check(r.first == 0 && okJson(r.second), "on-device lo push publishes revision to remote")
            r = runCmd("sync-clone", listOf(lo.absolutePath, "--json", "clone", repoUrl, b.absolutePath), base, env)
            check(r.first == 0 && okJson(r.second) && File(b, "f.txt").readText() == "android-app-first", "on-device lo clone receives committed file")
            File(a, "f.txt").writeText("android-app-second")
            runCmd("sync-stage-2", listOf(lo.absolutePath, "--json", "stage", "."), a, env)
            r = runCmd("sync-commit-2", listOf(lo.absolutePath, "--json", "commit", "android-second"), a, env)
            check(r.first == 0 && okJson(r.second), "on-device lo second commit succeeds")
            r = runCmd("sync-push-2", listOf(lo.absolutePath, "--json", "push"), a, env)
            check(r.first == 0 && okJson(r.second), "on-device lo push second revision")
            r = runCmd("sync-pull", listOf(lo.absolutePath, "--json", "sync"), b, env)
            check(r.first == 0 && okJson(r.second) && File(b, "f.txt").readText() == "android-app-second", "on-device lo sync updates clone from remote")
        }
    }

    private fun interopTests(lines: MutableList<String>, check: (Boolean, String) -> Unit) {
        val ctx = targetContext
        val nativeDir = File(ctx.applicationInfo.nativeLibraryDir)
        val lo = File(nativeDir, "liblo_cli.so")
        val lore = File(nativeDir, "liblore_cli.so")
        check(lo.canExecute(), "bundled lo CLI executable present: ${lo.absolutePath}")
        check(lore.canExecute(), "bundled lore CLI executable present: ${lore.absolutePath}")
        if (!lo.canExecute() || !lore.canExecute()) return
        val repoUrl = args?.getString("interop_url") ?: ""
        val desktopFile = args?.getString("interop_desktop_file") ?: "desktop.txt"
        val desktopContent = args?.getString("interop_desktop_content") ?: "from desktop"
        val androidFile = args?.getString("interop_android_file") ?: "android.txt"
        val androidContent = args?.getString("interop_android_content") ?: "from android"
        check(repoUrl.startsWith("lore://"), "interop repository URL provided: $repoUrl")
        if (!repoUrl.startsWith("lore://")) return
        val base = File(ctx.filesDir, "interop-mobile").apply { deleteRecursively(); mkdirs() }
        val home = File(base, "home").apply { mkdirs() }
        val repo = File(base, "repo")
        val env = mapOf(
            "HOME" to home.absolutePath,
            "LO_LORE_BIN" to lore.absolutePath,
            "LO_IDENTITY" to "android-interop@localhost",
            "TMPDIR" to base.absolutePath
        )
        val okJson = { text: String -> text.lines().any { it.contains("\"ok\":true") } }
        var r = runCmd("interop-clone", listOf(lo.absolutePath, "--json", "clone", repoUrl, repo.absolutePath), base, env)
        check(r.first == 0 && okJson(r.second) && File(repo, desktopFile).exists() &&
            File(repo, desktopFile).readText() == desktopContent, "mobile clones desktop revision and verifies $desktopFile")
        if (r.first != 0 || !File(repo, desktopFile).exists()) return
        File(repo, androidFile).writeText(androidContent)
        File(repo, desktopFile).writeText(androidContent)
        r = runCmd("interop-stage", listOf(lo.absolutePath, "--json", "stage", androidFile, desktopFile), repo, env)
        check(r.first == 0 && okJson(r.second), "mobile stages desktop-synced interop changes")
        r = runCmd("interop-commit", listOf(lo.absolutePath, "--json", "commit", "android interop"), repo, env)
        check(r.first == 0 && okJson(r.second), "mobile commits interop changes")
        r = runCmd("interop-push", listOf(lo.absolutePath, "--json", "push"), repo, env)
        check(r.first == 0 && okJson(r.second), "mobile pushes interop changes to shared remote")
    }

    private fun serveTests(lines: MutableList<String>, check: (Boolean, String) -> Unit) {
        val ctx = targetContext
        val nativeDir = File(context.applicationInfo.nativeLibraryDir)
        val server = File(nativeDir, "libloreserver_cli.so")
        check(server.canExecute(), "bundled loreserver executable present: ${server.absolutePath}")
        if (!server.canExecute()) return
        val base = File(ctx.filesDir, "android-server").apply { deleteRecursively(); mkdirs() }
        val home = File(base, "home").apply { mkdirs() }
        val log = File(base, "loreserver.log")
        val pb = ProcessBuilder(listOf(server.absolutePath))
            .directory(base)
            .redirectErrorStream(true)
            .redirectOutput(ProcessBuilder.Redirect.appendTo(log))
        pb.environment().putAll(mapOf(
            "HOME" to home.absolutePath,
            "TMPDIR" to base.absolutePath,
            "RUST_LOG" to "warn",
            "LORE__SERVER__GRPC__PORT" to (args?.getString("server_grpc_port") ?: "51001"),
            "LORE__SERVER__QUIC__PORT" to (args?.getString("server_grpc_port") ?: "51001"),
            "LORE__SERVER__GRPC__HOST" to "0.0.0.0",
            "LORE__SERVER__QUIC__HOST" to "0.0.0.0",
            "LORE__SERVER__HTTP__PORT" to (args?.getString("server_http_port") ?: "51002"),
            "LORE__SERVER__HTTP__HOST" to "0.0.0.0",
            "LORE__SERVER__QUIC__ENABLED" to "false"
        ))
        val proc = pb.start()
        check(proc.isAlive, "Android loreserver process started")
        val waitMs = (args?.getString("server_wait_seconds") ?: "180").toLong() * 1000L
        val end = System.currentTimeMillis() + waitMs
        var healthy = false
        while (System.currentTimeMillis() < end && proc.isAlive) {
            if (log.exists() && log.readText().contains("Server version:")) { healthy = true }
            if (healthy && System.currentTimeMillis() + 1000 > end) break
            Thread.sleep(250)
        }
        check(healthy, "Android loreserver started and wrote server log")
        try { proc.destroy() } catch (_: Throwable) {}
    }

    private fun httpPut(url: String, bytes: ByteArray): Int {
        val conn = URL(url).openConnection() as HttpURLConnection
        conn.requestMethod = "PUT"
        conn.doOutput = true
        conn.setFixedLengthStreamingMode(bytes.size)
        conn.outputStream.use { it.write(bytes) }
        val code = conn.responseCode
        conn.disconnect()
        return code
    }

    private fun httpGet(url: String): Pair<Int, ByteArray> {
        val conn = URL(url).openConnection() as HttpURLConnection
        conn.requestMethod = "GET"
        val code = conn.responseCode
        val bytes = if (code in 200..299) conn.inputStream.use { it.readBytes() } else ByteArray(0)
        conn.disconnect()
        return Pair(code, bytes)
    }

    private fun presignedUrl(output: String): String =
        Regex("\"url\":\"([^\"]+)\"").find(output)?.groupValues?.get(1) ?: ""

    private fun objectstoreTests(lines: MutableList<String>, check: (Boolean, String) -> Unit) {
        val ctx = targetContext
        val lo = File(ctx.applicationInfo.nativeLibraryDir, "liblo_cli.so")
        check(lo.canExecute(), "bundled lo CLI executable present: ${lo.absolutePath}")
        if (!lo.canExecute()) return
        val endpoint = args?.getString("objectstore_endpoint") ?: "http://127.0.0.1:19000"
        val target = args?.getString("objectstore_target") ?: "s3://lore-mesh-test/p5-09-android"
        val repo = args?.getString("objectstore_repo") ?: "repo-android"
        val accessKey = args?.getString("aws_access_key_id") ?: ""
        val secretKey = args?.getString("aws_secret_access_key") ?: ""
        check(accessKey.isNotEmpty() && secretKey.isNotEmpty(), "object store test credentials provided")
        if (accessKey.isEmpty() || secretKey.isEmpty()) return
        val base = File(ctx.filesDir, "objectstore-e2e").apply { deleteRecursively(); mkdirs() }
        val home = File(base, "home").apply { mkdirs() }
        val env = mapOf(
            "HOME" to home.absolutePath,
            "TMPDIR" to base.absolutePath,
            "LORE_MESH_AWS_ACCESS_KEY_ID" to accessKey,
            "LORE_MESH_AWS_SECRET_ACCESS_KEY" to secretKey,
        )
        val cli = LoCli(lo.absolutePath, env)
        val ok = { r: LoCliResult -> r.exitCode == 0 && r.output.lines().any { it.contains("\"ok\":true") } }
        val seed = File(base, "seed.txt").apply { writeText("android objectstore seed\n") }
        val bundle = File(base, "android-ostore.lbundle")
        var r = cli.run(listOf("bundle", "export", "--output", bundle.absolutePath,
            "--bundle-id", "android-ostore", "--object", "obj/seed=${seed.absolutePath}"), base)
        check(ok(r) && bundle.exists(), "on-device bundle export for object store")
        r = cli.objectstorePush(target, repo, "replica-android", bundle.absolutePath, "android.lbundle", endpoint = endpoint)
        check(ok(r) && r.output.contains("\"published\":true") && r.output.contains("\"content_sha256\""),
            "on-device objectstore push to RustFS")
        r = cli.objectstoreList(target, repo, "replica-android", endpoint = endpoint)
        check(ok(r) && r.output.contains("\"count\":1") && r.output.contains(repo),
            "on-device objectstore list sees pushed bundle")
        r = cli.objectstoreList(target, "$repo-other", "replica-android", endpoint = endpoint)
        check(ok(r) && r.output.contains("\"count\":0"), "objectstore repository namespace isolation")
        val outDir = File(base, "pulled")
        r = cli.objectstorePull(target, repo, "replica-android", outDir.absolutePath, endpoint = endpoint)
        val pulled = File(outDir, "android.lbundle")
        check(ok(r) && r.output.contains("\"bundle_verified\":true") && pulled.exists() &&
            pulled.readBytes().contentEquals(bundle.readBytes()),
            "on-device objectstore pull verifies bundle bytes")
        val putPresign = cli.objectstorePresign(target, repo, "replica-android", "presigned.lbundle",
            method = "put", expires = 900, kind = "bundle", endpoint = endpoint)
        val putUrl = presignedUrl(putPresign.output)
        check(ok(putPresign) && putUrl.contains("X-Amz-Signature="), "on-device objectstore presign PUT URL")
        if (putUrl.isNotEmpty()) {
            val putCode = httpPut(putUrl, bundle.readBytes())
            check(putCode == 200, "device HTTP PUT via presigned URL (HTTP $putCode)")
            val getPresign = cli.objectstorePresign(target, repo, "replica-android", "presigned.lbundle",
                method = "get", expires = 900, kind = "bundle", endpoint = endpoint)
            val getUrl = presignedUrl(getPresign.output)
            check(ok(getPresign) && getUrl.contains("X-Amz-Signature="), "on-device objectstore presign GET URL")
            if (getUrl.isNotEmpty()) {
                val fetched = httpGet(getUrl)
                check(fetched.first == 200 && fetched.second.contentEquals(bundle.readBytes()),
                    "device HTTP GET via presigned URL matches bundle")
            }
        }
    }

    private fun autosyncRepo(): File = File(targetContext.filesDir, "autosync-ui/repo")

    private fun autosyncCliEnv(base: File): Map<String, String> {
        val nativeDir = File(targetContext.applicationInfo.nativeLibraryDir)
        val home = File(targetContext.filesDir, "autosync-home").apply { mkdirs() }
        return mapOf(
            "HOME" to home.absolutePath,
            "TMPDIR" to base.absolutePath,
            "LO_LORE_BIN" to File(nativeDir, "liblore_cli.so").absolutePath,
            "LO_IDENTITY" to "android-ui@localhost",
        )
    }

    private fun autosyncSetup(lines: MutableList<String>, check: (Boolean, String) -> Unit) {
        val ctx = targetContext
        val repoUrl = args?.getString("sync_repo_url") ?: ""
        val seedFile = args?.getString("sync_seed_file") ?: "mobile-ui-sync.txt"
        val seedContent = args?.getString("sync_seed_content") ?: ""
        check(repoUrl.startsWith("lore://"), "autosync remote URL provided")
        if (!repoUrl.startsWith("lore://")) return
        val base = File(ctx.filesDir, "autosync-ui")
        val repo = autosyncRepo()
        repo.deleteRecursively()
        base.mkdirs()
        val lo = File(ctx.applicationInfo.nativeLibraryDir, "liblo_cli.so")
        val env = autosyncCliEnv(base)
        val cloned = runCmd(
            "autosync-clone",
            listOf(lo.absolutePath, "--json", "clone", repoUrl, repo.absolutePath),
            base,
            env,
        )
        check(cloned.first == 0 && cloned.second.contains("\"ok\":true"), "autosync clone succeeds")
        val seed = File(repo, seedFile)
        check(seed.exists() && seed.readText() == seedContent, "autosync clone contains seed revision")
        ctx.getSharedPreferences("lo_auto_sync", 0).edit()
            .putString("repo_path", repo.absolutePath)
            .putBoolean("auto_sync", false)
            .putString("status", "IDLE")
            .putString("message", "Configured from mobile UI")
            .putLong("updated_at", 0)
            .commit()
        launchMainActivity()
        check(clickText(listOf("Enable automatic sync")), "autosync UI toggles automatic sync")
        check(clickText(listOf("Save and schedule")), "autosync UI saves settings")
        check(waitForTextContaining("Background schedule: SCHEDULED"),
            "autosync UI reports scheduled background work")
    }

    private fun autosyncUi(lines: MutableList<String>, check: (Boolean, String) -> Unit) {
        val markerFile = args?.getString("sync_marker_file") ?: "mobile-ui-sync.txt"
        val markerContent = args?.getString("sync_marker_content") ?: ""
        val repo = autosyncRepo()
        check(File(repo, ".lore").isDirectory, "autosync repository exists before UI sync")
        val nativeDir = File(targetContext.applicationInfo.nativeLibraryDir)
        val env = autosyncCliEnv(File(targetContext.filesDir, "autosync-ui"))
        val loreHelp = runCmd(
            "autosync-lore-sync-help",
            listOf(File(nativeDir, "liblore_cli.so").absolutePath, "sync", "--help"),
            File(targetContext.filesDir, "autosync-ui"),
            env,
        )
        check(loreHelp.first == 0, "bundled lore exposes sync help")
        launchMainActivity()
        val prefs = targetContext.getSharedPreferences("lo_auto_sync", 0)
        val previousUpdatedAt = prefs.getLong("updated_at", 0)
        check(clickText(listOf("Sync now")), "autosync UI starts foreground sync")
        check(waitForSyncSuccessAfter(previousUpdatedAt), "autosync foreground sync completes after UI action")
        check(waitForTextContaining("SUCCEEDED", 15_000), "autosync UI reports sync success")
        check(waitForTextContaining("Repository synchronized"), "autosync UI shows success detail")
        Log.i(tag, "last_output=" + prefs.getString("last_output", ""))
        val marker = File(repo, markerFile)
        check(marker.exists() && marker.readText() == markerContent,
            "autosync foreground UI refreshed repository content")
    }

    private fun autosyncVerify(lines: MutableList<String>, check: (Boolean, String) -> Unit) {
        val markerFile = args?.getString("sync_marker_file") ?: "mobile-ui-sync.txt"
        val markerContent = args?.getString("sync_marker_content") ?: ""
        val repo = autosyncRepo()
        launchMainActivity()
        check(waitForTextContaining("SUCCEEDED", 15_000), "autosync UI persisted background success")
        check(waitForTextContaining("Background schedule: SCHEDULED"),
            "autosync UI shows periodic schedule")
        val marker = File(repo, markerFile)
        check(marker.exists() && marker.readText() == markerContent,
            "autosync background JobService refreshed repository content")
    }

    override fun onStart() {
        super.onStart(); runTests()
    }

    private fun runTests() {
        val lines = mutableListOf<String>()
        var failed = false
        val check = { cond: Boolean, name: String -> lines.add((if (cond) "PASS" else "FAIL") + " " + name); if (!cond) failed = true }
        try {
            Log.i(tag, "start phase=" + (args?.getString("phase")))
            val phase = args?.getString("phase") ?: "all"
            if (phase == "mobile") {
                mobileTests(lines, check)
            } else if (phase == "objectstore") {
                objectstoreTests(lines, check)
            } else if (phase == "autosync_setup") {
                autosyncSetup(lines, check)
            } else if (phase == "autosync_ui") {
                autosyncUi(lines, check)
            } else if (phase == "autosync_verify") {
                autosyncVerify(lines, check)
            } else if (phase == "interop") {
                interopTests(lines, check)
            } else if (phase == "serve") {
                serveTests(lines, check)
            } else {
            check(LoAndroid.abiVersion() == 1, "JNI ABI version query = 1")
            check(LoAndroid.contractVersion() == "1.0.0", "JNI contract version query = 1.0.0")
            val ctx = LoAndroid.openContext()
            check(ctx.capabilitiesJson().isNotEmpty(), "JNI context create + capabilities JSON")
            val task = ctx.createTask()
            check(task.state() == TaskState.CREATED, "JNI task created state")
            task.begin()
            check(task.cancel() == 0, "JNI task cancel request status OK")
            check(task.state() == TaskState.CANCEL_REQUESTED, "JNI task CANCEL_REQUESTED from running")
            check(task.cancel() == 0 && task.state() == TaskState.CANCELLED, "JNI task CANCELLED after confirm")
            task.close()
            val bg = ctx.createTask()
            check(bg.runBackground(), "JNI background task callback on worker thread")
            check(bg.state() == TaskState.COMPLETED, "JNI background task completed")
            bg.close()
            var threw = false
            try { LoAndroid.nativeTaskState(0L) } catch (e: IllegalArgumentException) { threw = true }
            check(threw, "JNI exception mapping invalid task -> IllegalArgumentException")
            val latch = CountDownLatch(1); var threadOk = false
            val th = Thread { try { val c = LoAndroid.openContext(); threadOk = c.capabilitiesJson().isNotEmpty(); c.close() } catch (_: Throwable) {} finally { latch.countDown() } }
            th.start(); latch.await(5, TimeUnit.SECONDS)
            check(threadOk, "JNI lifecycle from Java worker thread")
            ctx.close()
            var closedRejected = false
            try { LoAndroid.openContext().let { val bad = it; it.close(); ctx.createTask() } } catch (_: Throwable) { closedRejected = true }
            check(closedRejected, "JNI released context rejects task creation")
            Log.i(tag, "JNI tests finished")
            when (phase) { "jni" -> {}; "grant" -> safGrant(lines) { failed = true }; "verify" -> safVerify(lines) { failed = true }; else -> { safGrant(lines) { failed = true }; safVerify(lines) { failed = true } } }
            }
        } catch (t: Throwable) {
            failed = true; lines.add("FAIL uncaught ${t.javaClass.name}: ${t.message}")
            Log.e(tag, "UNCAUGHT", t)
        }
        lines.forEach { Log.i(tag, it) }
        val result = Bundle()
        result.putString("summary", lines.joinToString("\n"))
        result.putBoolean("passed", !failed)
        Log.i(tag, "LO_ANDROID_RESULT " + (if (failed) "FAIL" else "PASS") + " phase=" + (args?.getString("phase") ?: "all"))
        finish(if (failed) Activity.RESULT_CANCELED else Activity.RESULT_OK, result)
    }
}
