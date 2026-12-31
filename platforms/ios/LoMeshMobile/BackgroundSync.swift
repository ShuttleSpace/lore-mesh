import Foundation
import BackgroundTasks
import UIKit

final class BackgroundSyncManager {
    static let shared = BackgroundSyncManager()
    static let taskIdentifier = "com.loremesh.lomesh.sync.refresh"

    private var registered = false

    func register() {
        guard !registered else { return }
        registered = BGTaskScheduler.shared.register(
            forTaskWithIdentifier: Self.taskIdentifier,
            using: nil
        ) { task in
            guard let refreshTask = task as? BGAppRefreshTask else {
                task.setTaskCompleted(success: false)
                return
            }
            self.handle(refreshTask)
        }
    }

    func schedule(completion: ((Error?) -> Void)? = nil) {
        BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: Self.taskIdentifier)
        let request = BGAppRefreshTaskRequest(identifier: Self.taskIdentifier)
        let configuredDelay = ProcessInfo.processInfo.environment["LO_IOS_BG_DELAY"]
            .flatMap(Double.init) ?? 15 * 60
        request.earliestBeginDate = Date(timeIntervalSinceNow: max(1, configuredDelay))
        do {
            try BGTaskScheduler.shared.submit(request)
            completion?(nil)
        } catch {
            completion?(error)
        }
    }

    func cancel() {
        BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: Self.taskIdentifier)
    }

    func pendingCount(completion: @escaping (Int) -> Void) {
        BGTaskScheduler.shared.getPendingTaskRequests { requests in
            let count = requests.filter { $0.identifier == Self.taskIdentifier }.count
            DispatchQueue.main.async { completion(count) }
        }
    }

    private func handle(_ task: BGAppRefreshTask) {
        schedule()
        let lock = NSLock()
        var finished = false
        task.expirationHandler = {
            lock.lock()
            if !finished {
                finished = true
                AutoSyncStore.shared.writeStatus("RETRYING", message: "Background refresh expired")
            }
            lock.unlock()
            task.setTaskCompleted(success: false)
        }
        performSync { success in
            lock.lock()
            if finished {
                lock.unlock()
                return
            }
            finished = true
            lock.unlock()
            task.setTaskCompleted(success: success)
        }
    }

    /// Runs the same auto-sync handler body used by BGAppRefreshTask. The
    /// simulator can invoke this through the test-only launch environment
    /// because BGTaskScheduler itself is unavailable on Simulator.
    func performSync(completion: @escaping (Bool) -> Void) {
        let snapshot = AutoSyncStore.shared.read()
        guard snapshot.autoSync, !snapshot.repoPath.isEmpty else {
            AutoSyncStore.shared.writeStatus("IDLE", message: "Automatic sync is disabled")
            completion(true)
            return
        }
        AutoSyncRunner.shared.sync(repoPath: snapshot.repoPath) { outcome in
            if !outcome.busy {
                AutoSyncStore.shared.writeStatus(
                    outcome.successful ? "SUCCEEDED" : (outcome.retryable ? "RETRYING" : "FAILED"),
                    message: outcome.message
                )
            }
            completion(outcome.successful || outcome.busy)
        }
    }
}
