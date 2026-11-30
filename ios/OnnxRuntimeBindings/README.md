# ONNX Runtime bindings for iOS

The files in `objectivec/` are unmodified inference bindings from Microsoft's
Swift package version `1.24.2`, pinned to commit
`b7fb7f7dea8a2469e6335d95a61b8f36d0dc83b2`. They retain the upstream MIT license
in `LICENSE.txt`.

Run `python3 ios/scripts/prepare-onnxruntime.py` from the repository root before
opening or building the Xcode project. It extracts the iOS XCFramework from
Microsoft's [NuGet release](https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime/1.24.2)
and verifies the SHA-256 digests of both archives. The downloaded binary stays
out of Git. The package provides the `OnnxRuntimeBindings` module used by the
reader's Chinese correction feature.
