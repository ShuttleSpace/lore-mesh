import Foundation

func check(_ cond: Bool, _ name: String) {
  guard cond else { print("IOS_DESKTOP_INTEROP FAIL: \(name)"); exit(1) }
  print("PASS \(name)")
}

let env = ProcessInfo.processInfo.environment
guard let cli = env["LO_VCS_CLI"], let lore = env["LO_VCS_LORE"], let url = env["LO_VCS_URL"],
      let home = env["LO_VCS_HOME"], let work = env["LO_VCS_WORK"],
      let desktopFile = env["LO_VCS_DESKTOP_FILE"], let desktopContent = env["LO_VCS_DESKTOP_CONTENT"],
      let iosFile = env["LO_VCS_IOS_FILE"], let iosContent = env["LO_VCS_IOS_CONTENT"] else {
  print("IOS_DESKTOP_INTEROP FAIL: missing LO_VCS_* environment"); exit(2)
}
let fm = FileManager.default
try? fm.createDirectory(atPath: home, withIntermediateDirectories: true)
try? fm.createDirectory(atPath: work, withIntermediateDirectories: true)
let vcs = LoVcs(cliPath: cli, lorePath: lore, homeDir: home, identity: "ios-interop@localhost")
let repo = work + "/mobile-repo"

let cloneOut = try vcs.clone(url: url, path: repo)
check(cloneOut.contains("\"ok\":true") && fm.fileExists(atPath: repo + "/" + desktopFile),
      "iOS interop clone receives desktop seed")
check((try? String(contentsOfFile: repo + "/" + desktopFile, encoding: .utf8)) == desktopContent + "\n",
      "iOS interop clone content matches desktop")

try (iosContent + "\n").write(toFile: repo + "/" + iosFile, atomically: true, encoding: .utf8)
check(try vcs.stage(paths: [iosFile], repo: repo).contains("\"ok\":true"), "iOS interop stage new file")
check(try vcs.commit(message: "ios interop commit", repo: repo).contains("\"ok\":true"),
      "iOS interop commit new file")
check(try vcs.push(repo: repo).contains("\"ok\":true"), "iOS interop push new file")

try (iosContent + "\n").write(toFile: repo + "/" + desktopFile, atomically: true, encoding: .utf8)
check(try vcs.stage(paths: [desktopFile], repo: repo).contains("\"ok\":true"), "iOS interop stage update")
check(try vcs.commit(message: "ios interop update", repo: repo).contains("\"ok\":true"),
      "iOS interop commit update")
check(try vcs.push(repo: repo).contains("\"ok\":true"), "iOS interop push update")
check(try vcs.sync(repo: repo).contains("\"ok\":true"), "iOS interop sync succeeds")
check(try vcs.log(repo: repo).contains("ios interop update"), "iOS interop log records commit")
print("IOS_DESKTOP_INTEROP PASS")
