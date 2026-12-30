import Foundation
import Darwin

public enum LoVcsError: Error, CustomStringConvertible {
  case spawn(String, Int32)
  case timeout(args: [String], seconds: Int)
  case command(args: [String], status: Int32, output: String)
  public var description: String {
    switch self {
    case .spawn(let path, let code): return "failed to spawn \(path) (\(code))"
    case .timeout(let args, let seconds): return "lo \(args.joined(separator: " ")) timed out after \(seconds)s"
    case .command(let args, let status, let output): return "lo \(args.joined(separator: " ")) failed (\(status)): \(output)"
    }
  }
}

/// Real VCS/sync client for iOS/tvOS/macOS: invokes the bundled Lo CLI with the
/// same JSON contract as the desktop and Android clients. iOS forbids changing
/// the working directory of a spawned process, so the repository is selected
/// with the CLI's own `--repo` option instead.
public final class LoVcs {
  public struct ObjectStoreOptions {
    public var provider: String
    public var region: String?
    public var endpoint: String?
    public var pathStyle: Bool?

    public init(provider: String = "compatible", region: String? = nil,
                endpoint: String? = nil, pathStyle: Bool? = nil) {
      self.provider = provider
      self.region = region
      self.endpoint = endpoint
      self.pathStyle = pathStyle
    }
  }

  public let cliPath: String
  public let lorePath: String
  public let homeDir: String
  public let identity: String
  public let timeoutSeconds: Int
  public let extraEnv: [String: String]

  public init(cliPath: String, lorePath: String, homeDir: String,
              identity: String = "ios-client@localhost", timeoutSeconds: Int = 180,
              extraEnv: [String: String] = [:]) {
    self.cliPath = cliPath
    self.lorePath = lorePath
    self.homeDir = homeDir
    self.identity = identity
    self.timeoutSeconds = timeoutSeconds
    self.extraEnv = extraEnv
  }

  /// Run `lo --json [--repo <repo>] <args>`, returning combined output. Throws on non-zero exit.
  @discardableResult
  public func run(_ args: [String], repo: String? = nil, timeout: Int? = nil) throws -> String {
    var fullArgs = [cliPath, "--json"]
    if let repo = repo { fullArgs += ["--repo", repo] }
    fullArgs += args
    var env = ProcessInfo.processInfo.environment.merging([
      "HOME": homeDir,
      "LO_LORE_BIN": lorePath,
      "TMPDIR": homeDir,
      "LO_IDENTITY": identity
    ]) { _, new in new }
    env.merge(extraEnv) { _, new in new }
    let result = try spawn(fullArgs, args: args, env: env, timeout: timeout ?? timeoutSeconds)
    guard result.status == 0 else {
      throw LoVcsError.command(args: args, status: result.status, output: result.output)
    }
    return result.output
  }

  /// Captures child output through a regular file: a pipe would deadlock if any
  /// descendant inherited the write end and outlived the CLI.
  private func spawn(_ argv: [String], args: [String], env: [String: String],
                     timeout: Int) throws -> (status: Int32, output: String) {
    let outPath = homeDir + "/.lo-vcs-\(UUID().uuidString).log"
    guard FileManager.default.createFile(atPath: outPath, contents: nil),
          let sink = FileHandle(forWritingAtPath: outPath) else {
      throw LoVcsError.spawn(cliPath, errno)
    }
    defer {
      try? sink.close()
      try? FileManager.default.removeItem(atPath: outPath)
    }

    var actions: posix_spawn_file_actions_t?
    posix_spawn_file_actions_init(&actions)
    defer { posix_spawn_file_actions_destroy(&actions) }
    if posix_spawn_file_actions_adddup2(&actions, sink.fileDescriptor, STDOUT_FILENO) != 0 ||
       posix_spawn_file_actions_adddup2(&actions, sink.fileDescriptor, STDERR_FILENO) != 0 {
      throw LoVcsError.spawn(cliPath, errno)
    }

    var cArgv = argv.map { strdup($0) } + [nil]
    var cEnv = env.map { strdup("\($0.key)=\($0.value)") } + [nil]
    defer {
      for p in cArgv { if let p = p { free(p) } }
      for p in cEnv { if let p = p { free(p) } }
    }
    var pid: pid_t = 0
    let spawnStatus: Int32 = cArgv.withUnsafeMutableBufferPointer { argvBuf in
      cEnv.withUnsafeMutableBufferPointer { envBuf in
        posix_spawn(&pid, cliPath, &actions, nil, argvBuf.baseAddress, envBuf.baseAddress)
      }
    }
    if spawnStatus != 0 { throw LoVcsError.spawn(cliPath, spawnStatus) }
    try? sink.close()

    var status: Int32 = 0
    var waitResult: pid_t = 0
    let deadline = Date().addingTimeInterval(Double(timeout))
    repeat {
      waitResult = waitpid(pid, &status, WNOHANG)
      if waitResult == 0 && Date() >= deadline {
        kill(pid, SIGKILL)
        _ = waitpid(pid, &status, 0)
        throw LoVcsError.timeout(args: args, seconds: timeout)
      }
      if waitResult == 0 { usleep(50_000) }
    } while waitResult == 0

    let data = (try? Data(contentsOf: URL(fileURLWithPath: outPath))) ?? Data()
    let code: Int32 = (status & 0x7f) == 0 ? ((status >> 8) & 0xff) : 128 + (status & 0x7f)
    return (code, String(decoding: data, as: UTF8.self))
  }

  // VCS/sync operations matching the shared CLI JSON contract.
  @discardableResult public func initRepo(url: String, path: String) throws -> String { try run(["init", url, path]) }
  @discardableResult public func clone(url: String, path: String) throws -> String { try run(["clone", url, path]) }
  @discardableResult public func open(repo: String) throws -> String { try run(["open"], repo: repo) }
  @discardableResult public func status(repo: String) throws -> String { try run(["status"], repo: repo) }
  @discardableResult public func stage(paths: [String], repo: String) throws -> String { try run(["stage"] + paths, repo: repo) }
  @discardableResult public func commit(message: String, repo: String) throws -> String { try run(["commit", message], repo: repo) }
  @discardableResult public func push(repo: String) throws -> String { try run(["push"], repo: repo) }
  @discardableResult public func sync(repo: String) throws -> String { try run(["sync"], repo: repo) }
  @discardableResult public func log(repo: String) throws -> String { try run(["log"], repo: repo) }
  @discardableResult public func verify(repo: String) throws -> String { try run(["verify"], repo: repo) }

  private func appendObjectStoreOptions(_ args: inout [String], _ options: ObjectStoreOptions) {
    args += ["--provider", options.provider]
    if let region = options.region { args += ["--region", region] }
    if let endpoint = options.endpoint { args += ["--endpoint", endpoint] }
    if let pathStyle = options.pathStyle { args.append(pathStyle ? "--path-style" : "--virtual-host") }
  }

  /// Object-storage peer operations use the same `lo objectstore` JSON contract as
  /// the desktop CLI. Credentials come from `extraEnv` (or the process environment):
  /// `LORE_MESH_AWS_ACCESS_KEY_ID` / `LORE_MESH_AWS_SECRET_ACCESS_KEY`.
  @discardableResult
  public func objectstorePush(repoId: String, replica: String, target: String, input: String,
                              name: String? = nil,
                              options: ObjectStoreOptions = ObjectStoreOptions()) throws -> String {
    var args = ["objectstore", "push", "--target", target, "--repo-id", repoId,
                "--replica", replica, "--input", input]
    if let name = name { args += ["--name", name] }
    appendObjectStoreOptions(&args, options)
    return try run(args)
  }

  @discardableResult
  public func objectstoreList(repoId: String, replica: String, target: String,
                              options: ObjectStoreOptions = ObjectStoreOptions()) throws -> String {
    var args = ["objectstore", "list", "--target", target, "--repo-id", repoId,
                "--replica", replica]
    appendObjectStoreOptions(&args, options)
    return try run(args)
  }

  @discardableResult
  public func objectstorePull(repoId: String, replica: String, target: String, output: String,
                              name: String? = nil,
                              options: ObjectStoreOptions = ObjectStoreOptions()) throws -> String {
    var args = ["objectstore", "pull", "--target", target, "--repo-id", repoId,
                "--replica", replica, "--output", output]
    if let name = name { args += ["--name", name] }
    appendObjectStoreOptions(&args, options)
    return try run(args)
  }

  @discardableResult
  public func objectstorePresign(repoId: String, replica: String, target: String, name: String,
                                 method: String = "get", expires: Int = 900, kind: String = "wasm",
                                 options: ObjectStoreOptions = ObjectStoreOptions()) throws -> String {
    var args = ["objectstore", "presign", "--target", target, "--repo-id", repoId,
                "--replica", replica, "--name", name, "--method", method,
                "--expires", String(expires), "--kind", kind]
    appendObjectStoreOptions(&args, options)
    return try run(args)
  }
}
