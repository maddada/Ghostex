// swift-tools-version: 6.0
// Ghostex's Freefall driver, built by gxserver's Freefall install (server/src/freefall/install.rs)
// in <app data>/freefall/driver/ against the reviewed Freefall checkout in ../src.
// Freefall: https://github.com/walidboulanouar/freefall, MIT license, by Walid Boulanouar and
// contributors.
import PackageDescription

let package = Package(
    name: "GhostexFreefallDriver",
    platforms: [.macOS(.v14)],
    dependencies: [
        .package(name: "Freefall", path: "../src/app"),
    ],
    targets: [
        .executableTarget(
            name: "ghostex-freefall",
            dependencies: [
                .product(name: "FreefallCore", package: "Freefall"),
                .product(name: "FreefallClient", package: "Freefall"),
            ],
            swiftSettings: [.swiftLanguageMode(.v5)]
        ),
    ]
)
