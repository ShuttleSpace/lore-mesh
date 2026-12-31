import Foundation
import UIKit

struct AutoSyncSnapshot {
    var repoPath: String
    var autoSync: Bool
    var status: String
    var message: String
    var updatedAt: TimeInterval
}

final class AutoSyncStore {
    static let shared = AutoSyncStore()
    private let defaults = UserDefaults.standard

    private enum Key {
        static let repoPath = "repo_path"
        static let autoSync = "auto_sync"
        static let status = "status"
        static let message = "message"
        static let updatedAt = "updated_at"
        static let lastOutput = "last_output"
    }

    var homeDirectory: String {
        let documents = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        let home = documents.appendingPathComponent("autosync-home", isDirectory: true)
        try? FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
        return home.path
    }

    func read() -> AutoSyncSnapshot {
        AutoSyncSnapshot(
            repoPath: defaults.string(forKey: Key.repoPath) ?? "",
            autoSync: defaults.bool(forKey: Key.autoSync),
            status: defaults.string(forKey: Key.status) ?? "IDLE",
            message: defaults.string(forKey: Key.message) ?? "No sync has run yet",
            updatedAt: defaults.double(forKey: Key.updatedAt)
        )
    }

    func configure(repoPath: String, autoSync: Bool) {
        defaults.set(repoPath.trimmingCharacters(in: .whitespacesAndNewlines), forKey: Key.repoPath)
        defaults.set(autoSync, forKey: Key.autoSync)
    }

    func writeStatus(_ status: String, message: String, output: String? = nil) {
        defaults.set(status, forKey: Key.status)
        defaults.set(message, forKey: Key.message)
        defaults.set(Date().timeIntervalSince1970, forKey: Key.updatedAt)
        if let output = output {
            defaults.set(String(output.suffix(8_192)), forKey: Key.lastOutput)
        }
        if Thread.isMainThread {
            NotificationCenter.default.post(name: .loAutoSyncChanged, object: nil)
        } else {
            DispatchQueue.main.async {
                NotificationCenter.default.post(name: .loAutoSyncChanged, object: nil)
            }
        }
    }
}

extension Notification.Name {
    static let loAutoSyncChanged = Notification.Name("LoAutoSyncChanged")
}

struct SyncOutcome {
    let successful: Bool
    let retryable: Bool
    let message: String
    let busy: Bool

    init(successful: Bool, retryable: Bool, message: String, busy: Bool = false) {
        self.successful = successful
        self.retryable = retryable
        self.message = message
        self.busy = busy
    }
}

final class AutoSyncRunner {
    static let shared = AutoSyncRunner()
    private let queue = DispatchQueue(label: "com.loremesh.lomesh.autosync", qos: .utility)
    private let lock = NSLock()
    private var running = false

    func sync(repoPath: String, completion: @escaping (SyncOutcome) -> Void) {
        lock.lock()
        if running {
            lock.unlock()
            completion(SyncOutcome(
                successful: false,
                retryable: true,
                message: "A sync is already running",
                busy: true
            ))
            return
        }
        running = true
        lock.unlock()
        queue.async {
            AutoSyncStore.shared.writeStatus("RUNNING", message: "Syncing \(repoPath)")
            let outcome = self.runSync(repoPath: repoPath)
            self.lock.lock()
            self.running = false
            self.lock.unlock()
            completion(outcome)
        }
    }

    private func runSync(repoPath: String) -> SyncOutcome {
        let trimmed = repoPath.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            return SyncOutcome(successful: false, retryable: false, message: "Repository path is empty")
        }
        var isDirectory: ObjCBool = false
        let dotLore = (trimmed as NSString).appendingPathComponent(".lore")
        guard FileManager.default.fileExists(atPath: dotLore, isDirectory: &isDirectory), isDirectory.boolValue else {
            return SyncOutcome(successful: false, retryable: false, message: "Repository path has no .lore directory")
        }
        let environment = ProcessInfo.processInfo.environment
        let bundlePath = Bundle.main.bundlePath as NSString
        let bundledCli = bundlePath.appendingPathComponent("lo")
        let bundledLore = bundlePath.appendingPathComponent("lore")
        let binDir = AutoSyncStore.shared.homeDirectory + "/bin"
        let cli = environment["LO_IOS_CLI"] ?? stageExecutable(source: bundledCli, destination: binDir + "/lo")
        let lore = environment["LO_IOS_LORE"] ?? stageExecutable(source: bundledLore, destination: binDir + "/lore")
        guard let cli = cli, FileManager.default.isExecutableFile(atPath: cli) else {
            return SyncOutcome(successful: false, retryable: false, message: "Lo CLI is missing at \(bundledCli)")
        }
        guard let lore = lore, FileManager.default.isExecutableFile(atPath: lore) else {
            return SyncOutcome(successful: false, retryable: false, message: "Lore CLI is missing at \(bundledLore)")
        }
        let vcs = LoVcs(
            cliPath: cli,
            lorePath: lore,
            homeDir: AutoSyncStore.shared.homeDirectory,
            identity: "ios-mobile@localhost"
        )
        do {
            let output = try vcs.sync(repo: trimmed)
            if output.contains("\"ok\":true") {
                return SyncOutcome(successful: true, retryable: false, message: "Repository synchronized")
            }
            return SyncOutcome(successful: false, retryable: false, message: "Sync returned an unexpected result")
        } catch {
            let text = "\(error)"
            let lower = text.lowercased()
            let retryable = ["timeout", "timed out", "connection", "network", "unavailable", "retry", "temporarily"]
                .contains { lower.contains($0) }
            AutoSyncStore.shared.writeStatus(
                retryable ? "RETRYING" : "FAILED",
                message: String(text.prefix(500)),
                output: text
            )
            return SyncOutcome(successful: false, retryable: retryable, message: String(text.prefix(500)))
        }
    }

    /// `simctl install` clears the executable bit on helper binaries in the
    /// app bundle. Stage them into the app's writable Documents directory with
    /// 0755 so both the UI and background handler can spawn them.
    private func stageExecutable(source: String, destination: String) -> String? {
        let manager = FileManager.default
        guard manager.fileExists(atPath: source) else { return nil }
        let sourceSize = (try? manager.attributesOfItem(atPath: source))?[.size] as? NSNumber
        let destinationSize = (try? manager.attributesOfItem(atPath: destination))?[.size] as? NSNumber
        if manager.isExecutableFile(atPath: destination),
           let sourceSize = sourceSize,
           sourceSize == destinationSize {
            return destination
        }
        let directory = (destination as NSString).deletingLastPathComponent
        do {
            try manager.createDirectory(atPath: directory, withIntermediateDirectories: true)
            if manager.fileExists(atPath: destination) {
                try manager.removeItem(atPath: destination)
            }
            try manager.copyItem(atPath: source, toPath: destination)
            try manager.setAttributes([.posixPermissions: 0o755], ofItemAtPath: destination)
            return destination
        } catch {
            return nil
        }
    }
}
