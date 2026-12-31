import UIKit
import BackgroundTasks

final class MainViewController: UIViewController, UITextFieldDelegate {
    private let repoField = UITextField()
    private let autoSyncSwitch = UISwitch()
    private let saveButton = UIButton(type: .system)
    private let syncButton = UIButton(type: .system)
    private let statusLabel = UILabel()
    private let detailLabel = UILabel()
    private let scheduleLabel = UILabel()
    private var pendingRefreshCount = 0

    override func viewDidLoad() {
        super.viewDidLoad()
        title = "Lore Mesh mobile sync"
        view.backgroundColor = .systemBackground
        navigationController?.navigationBar.prefersLargeTitles = false

        let scroll = UIScrollView()
        scroll.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(scroll)
        let stack = UIStackView()
        stack.axis = .vertical
        stack.spacing = 12
        stack.translatesAutoresizingMaskIntoConstraints = false
        scroll.addSubview(stack)

        NSLayoutConstraint.activate([
            scroll.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            scroll.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            scroll.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            stack.leadingAnchor.constraint(equalTo: scroll.leadingAnchor, constant: 20),
            stack.trailingAnchor.constraint(equalTo: scroll.trailingAnchor, constant: -20),
            stack.topAnchor.constraint(equalTo: scroll.topAnchor, constant: 20),
            stack.bottomAnchor.constraint(equalTo: scroll.bottomAnchor, constant: -20),
            stack.widthAnchor.constraint(equalTo: scroll.widthAnchor, constant: -40)
        ])

        let repoTitle = UILabel()
        repoTitle.text = "Repository path"
        stack.addArrangedSubview(repoTitle)

        repoField.borderStyle = .roundedRect
        repoField.placeholder = "/path/to/repository"
        repoField.autocapitalizationType = .none
        repoField.autocorrectionType = .no
        repoField.delegate = self
        repoField.accessibilityIdentifier = "repo_path_input"
        stack.addArrangedSubview(repoField)

        let switchRow = UIStackView()
        switchRow.axis = .horizontal
        switchRow.alignment = .center
        switchRow.distribution = .equalSpacing
        let switchLabel = UILabel()
        switchLabel.text = "Enable automatic sync"
        autoSyncSwitch.accessibilityIdentifier = "enable_auto_sync"
        autoSyncSwitch.accessibilityLabel = "Enable automatic sync"
        switchRow.addArrangedSubview(switchLabel)
        switchRow.addArrangedSubview(autoSyncSwitch)
        stack.addArrangedSubview(switchRow)

        saveButton.setTitle("Save and schedule", for: .normal)
        saveButton.accessibilityIdentifier = "save_schedule_button"
        saveButton.addTarget(self, action: #selector(saveAndSchedule), for: .touchUpInside)
        stack.addArrangedSubview(saveButton)

        syncButton.setTitle("Sync now", for: .normal)
        syncButton.accessibilityIdentifier = "sync_now_button"
        syncButton.addTarget(self, action: #selector(syncNow), for: .touchUpInside)
        stack.addArrangedSubview(syncButton)

        let stateTitle = UILabel()
        stateTitle.text = "Sync state"
        stateTitle.font = .preferredFont(forTextStyle: .headline)
        stack.addArrangedSubview(stateTitle)

        statusLabel.font = .preferredFont(forTextStyle: .title3)
        statusLabel.accessibilityIdentifier = "sync_status"
        stack.addArrangedSubview(statusLabel)

        detailLabel.numberOfLines = 0
        detailLabel.accessibilityIdentifier = "sync_detail"
        stack.addArrangedSubview(detailLabel)

        scheduleLabel.numberOfLines = 0
        scheduleLabel.accessibilityIdentifier = "sync_schedule"
        stack.addArrangedSubview(scheduleLabel)

        NotificationCenter.default.addObserver(
            self,
            selector: #selector(render),
            name: .loAutoSyncChanged,
            object: nil
        )
        render()
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        render()
        refreshPending()
    }

    @objc private func saveAndSchedule() {
        view.endEditing(true)
        let enabled = autoSyncSwitch.isOn
        AutoSyncStore.shared.configure(repoPath: repoField.text ?? "", autoSync: enabled)
        if enabled {
            BackgroundSyncManager.shared.schedule { [weak self] error in
                if let error = error {
                    AutoSyncStore.shared.writeStatus("FAILED", message: "BGTaskScheduler rejected scheduling: \(error)")
                } else {
                    AutoSyncStore.shared.writeStatus("IDLE", message: "Automatic sync scheduled")
                }
                self?.refreshPending()
                self?.render()
            }
        } else {
            BackgroundSyncManager.shared.cancel()
            AutoSyncStore.shared.writeStatus("IDLE", message: "Automatic sync disabled")
        }
        refreshPending()
        render()
    }

    @objc private func syncNow() {
        view.endEditing(true)
        let repo = (repoField.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        AutoSyncStore.shared.configure(repoPath: repo, autoSync: autoSyncSwitch.isOn)
        syncButton.isEnabled = false
        AutoSyncRunner.shared.sync(repoPath: repo) { [weak self] outcome in
            if !outcome.busy {
                AutoSyncStore.shared.writeStatus(
                    outcome.successful ? "SUCCEEDED" : (outcome.retryable ? "RETRYING" : "FAILED"),
                    message: outcome.message
                )
            }
            DispatchQueue.main.async {
                self?.syncButton.isEnabled = true
                self?.render()
            }
        }
    }

    private func refreshPending() {
        BackgroundSyncManager.shared.pendingCount { [weak self] count in
            self?.pendingRefreshCount = count
            self?.render()
        }
    }

    @objc private func render() {
        let snapshot = AutoSyncStore.shared.read()
        if !repoField.isFirstResponder {
            repoField.text = snapshot.repoPath
        }
        autoSyncSwitch.isOn = snapshot.autoSync
        statusLabel.text = snapshot.status
        statusLabel.textColor = snapshot.status == "FAILED"
            ? .systemRed
            : (snapshot.status == "SUCCEEDED" ? .systemGreen : .label)
        let stamp: String
        if snapshot.updatedAt > 0 {
            let formatter = DateFormatter()
            formatter.dateStyle = .medium
            formatter.timeStyle = .medium
            stamp = formatter.string(from: Date(timeIntervalSince1970: snapshot.updatedAt))
        } else {
            stamp = "never"
        }
        detailLabel.text = "\(snapshot.message) · updated \(stamp)"
        if snapshot.autoSync, pendingRefreshCount > 0 {
            scheduleLabel.text = "Background schedule: SCHEDULED (BGAppRefreshTask, pending \(pendingRefreshCount))"
        } else {
            scheduleLabel.text = "Background schedule: NOT SCHEDULED"
        }
    }
}
