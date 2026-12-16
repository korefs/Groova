# Microsoft Store package (experimental)

This is a starting point for the Store MSIX, not a release-ready package. It does not change the portable ZIP or release workflow. The manifest contains the product identity assigned in Partner Center; these values must match it exactly.

The **Store MSIX (experimental)** GitHub Actions workflow can be run manually from the Actions tab. It builds the selected branch on Windows and uploads the unsigned MSIX as the `Groova-Store-MSIX-x64` artifact. It does not publish to the Store or modify GitHub releases. GitHub only offers manual runs when the workflow exists on the default branch.

Alternatively, on Windows x64, install the Windows SDK. The script looks for `makeappx.exe` on PATH and in the standard SDK directory. From the repository root:

```powershell
cargo build --locked --release --target x86_64-pc-windows-msvc
./windows/store/package.ps1 -Executable target/x86_64-pc-windows-msvc/release/ytm-rs.exe -Version (cargo pkgid --locked | ForEach-Object { ($_ -split '#')[-1] -replace '^.*@', '' })
```

The script creates an unsigned `Groova-Store-x64.msix` for Store submission, not for direct distribution. The Store signs packages after certification. The version mapping is deliberately `major + 1.minor.patch.0` because Store package versions require a nonzero first component and Groova currently uses 0.x versions. Keep this mapping stable for future Store updates. It is not necessarily the app's displayed version.

Before submission, build and test on Windows: validate the package with MakeAppx and the Windows App Certification Kit, test installation with an appropriate test certificate, and verify sign-in, playback, data and settings, links, startup, tray behavior and updates. The package marker disables the existing self-updater so the Store manages updates; verify this behavior on Windows. The manifest declares the Groova and legacy protocol handlers, which also need Windows testing. Store policy compliance needs review. The current manifest and generated artwork have not been verified by Partner Center or on Windows.
