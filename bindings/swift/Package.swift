// swift-tools-version:5.9
// Build/run: swift run -Xlinker -L<dir with the library> Smoke <fixture.ifc>
import PackageDescription

let package = Package(
    name: "Ifcnext",
    products: [.library(name: "Ifcnext", targets: ["Ifcnext"])],
    targets: [
        .systemLibrary(name: "CIfcnext", path: "Sources/CIfcnext"),
        .target(name: "Ifcnext", dependencies: ["CIfcnext"]),
        .executableTarget(name: "Smoke", dependencies: ["Ifcnext"]),
        .executableTarget(name: "Example", dependencies: ["Ifcnext"]),
        .executableTarget(name: "ClashTest", dependencies: ["Ifcnext"]),
        .executableTarget(name: "ConvertTest", dependencies: ["Ifcnext"]),
        .executableTarget(name: "ValidateTest", dependencies: ["Ifcnext"]),
    ]
)
