import Foundation

func check(_ cond: Bool, _ name: String) {
  guard cond else { print("IOS_VCS_SMOKE FAIL: \(name)"); exit(1) }
  print("PASS \(name)")
}

let env = ProcessInfo.processInfo.environment
guard let cli = env["LO_VCS_CLI"], let lore = env["LO_VCS_LORE"], let url = env["LO_VCS_URL"],
      let home = env["LO_VCS_HOME"], let work = env["LO_VCS_WORK"] else {
  print("IOS_VCS_SMOKE FAIL: missing LO_VCS_* environment"); exit(2)
}
let fm = FileManager.default
try? fm.createDirectory(atPath: home, withIntermediateDirectories: true)
try? fm.createDirectory(atPath: work, withIntermediateDirectories: true)
let vcs = LoVcs(cliPath: cli, lorePath: lore, homeDir: home)
let repo = work + "/repo"
let clone = work + "/clone"

let initOut = try vcs.initRepo(url: url, path: repo)
check(initOut.contains("\"ok\":true"), "iOS Swift LoVcs init creates repository")
try "ios-client-seed\n".write(toFile: repo + "/ios.txt", atomically: true, encoding: .utf8)
let stageOut = try vcs.stage(paths: ["ios.txt"], repo: repo)
check(stageOut.contains("\"ok\":true"), "iOS Swift LoVcs stage")
let commitOut = try vcs.commit(message: "ios vcs seed", repo: repo)
check(commitOut.contains("\"ok\":true"), "iOS Swift LoVcs commit")
let pushOut = try vcs.push(repo: repo)
check(pushOut.contains("\"ok\":true"), "iOS Swift LoVcs push")
let cloneOut = try vcs.clone(url: url, path: clone)
check(cloneOut.contains("\"ok\":true") && fm.fileExists(atPath: clone + "/ios.txt"), "iOS Swift LoVcs clone")
check((try? String(contentsOfFile: clone + "/ios.txt", encoding: .utf8)) == "ios-client-seed\n", "iOS clone content matches")
try "from-cloned-ios\n".write(toFile: clone + "/clone.txt", atomically: true, encoding: .utf8)
let stage2 = try vcs.stage(paths: ["clone.txt"], repo: clone)
check(stage2.contains("\"ok\":true"), "iOS Swift LoVcs stage cloned repo")
let commit2 = try vcs.commit(message: "ios cloned change", repo: clone)
check(commit2.contains("\"ok\":true"), "iOS Swift LoVcs commit cloned repo")
let push2 = try vcs.push(repo: clone)
check(push2.contains("\"ok\":true"), "iOS Swift LoVcs push cloned repo")
let syncOut = try vcs.sync(repo: repo)
check(syncOut.contains("\"ok\":true") && fm.fileExists(atPath: repo + "/clone.txt"), "iOS Swift LoVcs sync pulls cloned change")
let logOut = try vcs.log(repo: repo)
check(logOut.contains("ios cloned change"), "iOS Swift LoVcs log shows synced commit")
print("IOS_VCS_SMOKE PASS VCS/sync client")
