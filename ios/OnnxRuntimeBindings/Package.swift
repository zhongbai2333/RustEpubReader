// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "onnxruntime",
    platforms: [.iOS(.v15)],
    products: [.library(name: "onnxruntime", type: .static, targets: ["OnnxRuntimeBindings"])],
    targets: [
        .binaryTarget(name: "onnxruntime", path: "onnxruntime.xcframework.zip"),
        .target(
            name: "OnnxRuntimeBindings",
            dependencies: ["onnxruntime"],
            path: "objectivec",
            cxxSettings: [.define("SPM_BUILD")]
        ),
    ],
    cxxLanguageStandard: .cxx17
)
