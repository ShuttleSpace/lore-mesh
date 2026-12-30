// swift-tools-version: 5.9
import PackageDescription
let package = Package(
  name: "LoSwiftBinding",
  platforms: [.iOS(.v15), .macOS(.v13)],
  products: [.library(name: "Lo", targets: ["Lo"])],
  targets: [
    .target(name: "LoFFI", path: "Sources/Lo/include", publicHeadersPath: "."),
    .target(name: "Lo", dependencies: ["LoFFI"], path: "Sources/Lo", sources: ["LoClient.swift", "LoVcs.swift"])
  ]
)
