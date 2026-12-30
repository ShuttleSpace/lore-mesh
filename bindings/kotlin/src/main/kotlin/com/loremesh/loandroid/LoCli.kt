package com.loremesh.loandroid

import java.io.File

data class LoCliResult(val exitCode: Int, val output: String)

/**
 * Thin Kotlin wrapper over the bundled Lo CLI JSON contract.
 *
 * Object-store operations use the same `lo objectstore` commands as the native
 * CLI; credentials are supplied through [baseEnv] or [env] (for example
 * `LORE_MESH_AWS_ACCESS_KEY_ID` / `LORE_MESH_AWS_SECRET_ACCESS_KEY`).
 */
class LoCli(
    private val loPath: String,
    private val baseEnv: Map<String, String> = emptyMap(),
) {
    fun run(args: List<String>, cwd: File? = null, env: Map<String, String> = emptyMap()): LoCliResult {
        val pb = ProcessBuilder(listOf(loPath, "--json") + args).redirectErrorStream(true)
        if (cwd != null) pb.directory(cwd)
        pb.environment().putAll(baseEnv + env)
        val proc = pb.start()
        val output = proc.inputStream.bufferedReader().readText()
        val exitCode = proc.waitFor()
        return LoCliResult(exitCode, output)
    }

    private fun withStoreOptions(
        args: MutableList<String>,
        provider: String,
        region: String?,
        endpoint: String?,
        pathStyle: Boolean?,
    ) {
        args += listOf("--provider", provider)
        if (region != null) args += listOf("--region", region)
        if (endpoint != null) args += listOf("--endpoint", endpoint)
        if (pathStyle != null) args += if (pathStyle) "--path-style" else "--virtual-host"
    }

    fun objectstorePush(
        target: String,
        repoId: String,
        replica: String,
        input: String,
        name: String? = null,
        provider: String = "compatible",
        region: String? = null,
        endpoint: String? = null,
        pathStyle: Boolean? = true,
    ): LoCliResult {
        val args = mutableListOf("objectstore", "push", "--target", target, "--repo-id", repoId,
            "--replica", replica, "--input", input)
        if (name != null) args += listOf("--name", name)
        withStoreOptions(args, provider, region, endpoint, pathStyle)
        return run(args)
    }

    fun objectstoreList(
        target: String,
        repoId: String,
        replica: String,
        provider: String = "compatible",
        region: String? = null,
        endpoint: String? = null,
        pathStyle: Boolean? = true,
    ): LoCliResult {
        val args = mutableListOf("objectstore", "list", "--target", target, "--repo-id", repoId,
            "--replica", replica)
        withStoreOptions(args, provider, region, endpoint, pathStyle)
        return run(args)
    }

    fun objectstorePull(
        target: String,
        repoId: String,
        replica: String,
        output: String,
        name: String? = null,
        provider: String = "compatible",
        region: String? = null,
        endpoint: String? = null,
        pathStyle: Boolean? = true,
    ): LoCliResult {
        val args = mutableListOf("objectstore", "pull", "--target", target, "--repo-id", repoId,
            "--replica", replica, "--output", output)
        if (name != null) args += listOf("--name", name)
        withStoreOptions(args, provider, region, endpoint, pathStyle)
        return run(args)
    }

    fun objectstorePresign(
        target: String,
        repoId: String,
        replica: String,
        name: String,
        method: String = "get",
        expires: Int = 900,
        kind: String = "wasm",
        provider: String = "compatible",
        region: String? = null,
        endpoint: String? = null,
        pathStyle: Boolean? = true,
    ): LoCliResult {
        val args = mutableListOf("objectstore", "presign", "--target", target, "--repo-id", repoId,
            "--replica", replica, "--name", name, "--method", method, "--expires", expires.toString(),
            "--kind", kind)
        withStoreOptions(args, provider, region, endpoint, pathStyle)
        return run(args)
    }
}
