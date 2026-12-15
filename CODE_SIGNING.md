# Groova code signing policy

Groova is independently maintained at [korefs/Groova](https://github.com/korefs/Groova). The [release workflow](.github/workflows/release-please.yml) uses Release Please to tag releases. The [build workflow](.github/workflows/party.yml) builds the portable ZIPs on GitHub Actions and publishes them with `SHA256SUMS.txt`.

## Current signing status

| Package | Signing status |
| --- | --- |
| Windows x64 | `Groova.exe` is not signed with Authenticode. |
| macOS Intel | `Groova.app` is unsigned. |
| macOS Apple Silicon | `Groova.app` has an ad hoc signature, not a Developer ID signature. |

Neither macOS package is notarized. Groova does not currently use SignPath. No external project or maintainer approves Groova releases on our behalf.

## Verify a download

Download the ZIP and `SHA256SUMS.txt` from the same [Groova release](https://github.com/korefs/Groova/releases). In the download directory, run `Get-FileHash .\Groova-*.zip -Algorithm SHA256` in PowerShell or `shasum -a 256 Groova-*.zip` on macOS. Compare the result with the entry for that exact filename. If it differs, do not open the ZIP.

A matching checksum verifies integrity against the published file list. It does not authenticate the publisher. Report unexpected files or mismatches through [Groova’s security reporting channel](SECURITY.md).
