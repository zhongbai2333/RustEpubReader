#!/usr/bin/env python3
"""Prepare the pinned Microsoft ONNX Runtime XCFramework for Xcode."""

import hashlib
from pathlib import Path
import shutil
import tempfile
from urllib.request import urlopen
from zipfile import ZipFile


PACKAGE_URL = (
    "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.24.2/"
    "microsoft.ml.onnxruntime.1.24.2.nupkg"
)
PACKAGE_SHA256 = "782564d3d68e87269ea1812cc94710ad06fe014faf093f01a6f89d0bd58719d3"
FRAMEWORK_ENTRY = "runtimes/ios/native/onnxruntime.xcframework.zip"
FRAMEWORK_SHA256 = "a161fe8628ed3bf8d97915bd34063fe115f58a1b9b0f4f0baec78c62487ac3ee"


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def main():
    destination = Path(__file__).resolve().parents[1] / "OnnxRuntimeBindings" / Path(FRAMEWORK_ENTRY).name
    if not destination.is_file() or sha256(destination) != FRAMEWORK_SHA256:
        with tempfile.TemporaryDirectory(prefix=".download-", dir=destination.parent) as directory:
            package = Path(directory) / "onnxruntime.nupkg"
            with urlopen(PACKAGE_URL, timeout=60) as response, package.open("wb") as output:
                shutil.copyfileobj(response, output)
            if sha256(package) != PACKAGE_SHA256:
                raise SystemExit("ONNX Runtime NuGet package SHA-256 mismatch")

            framework = Path(directory) / destination.name
            with ZipFile(package) as archive, archive.open(FRAMEWORK_ENTRY) as source, framework.open("wb") as output:
                shutil.copyfileobj(source, output)
            if sha256(framework) != FRAMEWORK_SHA256:
                raise SystemExit("ONNX Runtime XCFramework SHA-256 mismatch")
            framework.replace(destination)
    print(f"Verified ONNX Runtime 1.24.2 iOS XCFramework ({FRAMEWORK_SHA256})")


if __name__ == "__main__":
    main()
