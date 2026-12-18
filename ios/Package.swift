// swift-tools-version: 5.9
import PackageDescription
let package = Package(name: "UberDisplayWire", platforms: [.iOS(.v16), .macOS(.v10_14)], products: [.library(name: "UberDisplayWire", targets: ["UberDisplayWire"])], targets: [.target(name: "UberDisplayWire"), .testTarget(name: "UberDisplayWireTests", dependencies: ["UberDisplayWire"])])
