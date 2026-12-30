import Foundation

func check(_ condition: Bool, _ name: String) {
  if !condition {
    print("FAIL \(name)")
    exit(1)
  }
  print("PASS \(name)")
}

func field(_ key: String, in value: Any) -> Any? {
  if let dictionary = value as? [String: Any] {
    if let direct = dictionary[key] { return direct }
    for child in dictionary.values {
      if let found = field(key, in: child) { return found }
    }
  } else if let array = value as? [Any] {
    for child in array {
      if let found = field(key, in: child) { return found }
    }
  }
  return nil
}

func jsonString(_ output: String, key: String) -> String? {
  guard let data = output.data(using: .utf8),
        let object = try? JSONSerialization.jsonObject(with: data) else { return nil }
  return field(key, in: object) as? String
}

func httpRequest(url: URL, method: String, body: Data? = nil) -> (status: Int, body: Data, error: String?) {
  var request = URLRequest(url: url)
  request.httpMethod = method
  request.httpBody = body
  if method == "PUT" {
    request.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
  }
  let semaphore = DispatchSemaphore(value: 0)
  var result = (status: 0, body: Data(), error: Optional<String>.none)
  URLSession.shared.dataTask(with: request) { data, response, error in
    result.status = (response as? HTTPURLResponse)?.statusCode ?? 0
    result.body = data ?? Data()
    result.error = error?.localizedDescription
    semaphore.signal()
  }.resume()
  _ = semaphore.wait(timeout: .now() + 60)
  if result.status == 0 && result.error == nil {
    result.error = "URLSession request timed out"
  }
  return result
}

do {
  let env = ProcessInfo.processInfo.environment
  guard let cli = env["LO_VCS_CLI"], let home = env["LO_VCS_HOME"],
        let work = env["LO_VCS_WORK"], let target = env["LO_VCS_TARGET"],
        let endpoint = env["LO_VCS_ENDPOINT"], let repo = env["LO_VCS_REPO"],
        let accessKey = env["LORE_MESH_AWS_ACCESS_KEY_ID"],
        let secretKey = env["LORE_MESH_AWS_SECRET_ACCESS_KEY"] else {
    print("FAIL missing LO_VCS_* or object-store credential environment")
    exit(2)
  }
  let fm = FileManager.default
  try fm.createDirectory(atPath: home, withIntermediateDirectories: true)
  try fm.createDirectory(atPath: work, withIntermediateDirectories: true)

  let vcs = LoVcs(
    cliPath: cli,
    lorePath: env["LO_VCS_LORE"] ?? cli,
    homeDir: home,
    identity: "ios-objectstore@localhost",
    extraEnv: [
      "LORE_MESH_AWS_ACCESS_KEY_ID": accessKey,
      "LORE_MESH_AWS_SECRET_ACCESS_KEY": secretKey
    ])

  let seed = work + "/seed.txt"
  try "ios objectstore seed\n".write(toFile: seed, atomically: true, encoding: .utf8)
  let bundle = work + "/ios-ostore.lbundle"
  let exportOut = try vcs.run([
    "bundle", "export",
    "--output", bundle,
    "--bundle-id", "ios-ostore",
    "--object", "obj/seed=\(seed)"
  ])
  check(exportOut.contains("\"ok\":true") && fm.fileExists(atPath: bundle),
        "iOS Swift LoVcs bundle export for object store")
  let bundleBytes = try Data(contentsOf: URL(fileURLWithPath: bundle))

  let options = LoVcs.ObjectStoreOptions(
    provider: "compatible", region: "us-east-1", endpoint: endpoint, pathStyle: true)
  let pushOut = try vcs.objectstorePush(
    repoId: repo, replica: "replica-ios", target: target, input: bundle,
    name: "ios.lbundle", options: options)
  check(pushOut.contains("\"published\":true") && pushOut.contains("\"content_sha256\""),
        "iOS Swift LoVcs objectstore push to RustFS")

  let listOut = try vcs.objectstoreList(
    repoId: repo, replica: "replica-ios", target: target, options: options)
  check(listOut.contains("\"count\":1") && listOut.contains(repo),
        "iOS Swift LoVcs objectstore list sees pushed bundle")

  let otherOut = try vcs.objectstoreList(
    repoId: repo + "-other", replica: "replica-ios", target: target, options: options)
  check(otherOut.contains("\"count\":0"), "objectstore repository namespace isolation")

  let pullDir = work + "/pulled"
  let pullOut = try vcs.objectstorePull(
    repoId: repo, replica: "replica-ios", target: target, output: pullDir, options: options)
  let pulled = pullDir + "/ios.lbundle"
  let pulledBytes = (try? Data(contentsOf: URL(fileURLWithPath: pulled))) ?? Data()
  check(pullOut.contains("\"bundle_verified\":true") && pulledBytes == bundleBytes,
        "iOS Swift LoVcs objectstore pull verifies bundle bytes")

  let putPresign = try vcs.objectstorePresign(
    repoId: repo, replica: "replica-ios", target: target, name: "presigned.lbundle",
    method: "put", expires: 900, kind: "bundle", options: options)
  let putURLString = jsonString(putPresign, key: "url") ?? ""
  check(putURLString.contains("X-Amz-Signature="),
        "iOS Swift LoVcs objectstore presign PUT URL")
  guard let putURL = URL(string: putURLString) else {
    check(false, "iOS Swift LoVcs presign PUT URL parses")
    exit(1)
  }
  let putResponse = httpRequest(url: putURL, method: "PUT", body: bundleBytes)
  check(putResponse.status == 200,
        "simulator URLSession HTTP PUT via presigned URL (HTTP \(putResponse.status), \(putResponse.error ?? "ok"))")

  let getPresign = try vcs.objectstorePresign(
    repoId: repo, replica: "replica-ios", target: target, name: "presigned.lbundle",
    method: "get", expires: 900, kind: "bundle", options: options)
  let getURLString = jsonString(getPresign, key: "url") ?? ""
  check(getURLString.contains("X-Amz-Signature="),
        "iOS Swift LoVcs objectstore presign GET URL")
  guard let getURL = URL(string: getURLString) else {
    check(false, "iOS Swift LoVcs presign GET URL parses")
    exit(1)
  }
  let getResponse = httpRequest(url: getURL, method: "GET")
  check(getResponse.status == 200 && getResponse.body == bundleBytes,
        "simulator URLSession HTTP GET via presigned URL matches bundle (HTTP \(getResponse.status), \(getResponse.error ?? "ok"))")

  print("IOS_OBJECTSTORE_SMOKE PASS")
} catch {
  print("FAIL uncaught \(error)")
  exit(1)
}
