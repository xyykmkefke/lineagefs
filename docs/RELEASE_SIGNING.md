# LineageFS 发布签名、SBOM 与本地更新说明

本文件说明 v1.2.1 之后发布物的完整性校验、代码签名/公证的接入位置，以及零云端策略下的本地更新流程。

## 已实现（每次发布自动执行）

- `SHA256SUMS.txt`：覆盖全部发布资产（二进制、安装包、压缩包、SBOM、文档）；release workflow 在发布前执行 `sha256sum -c SHA256SUMS.txt` 与 `python scripts/validate_release.py --dir dist-release`。
- `sbom.cdx.json`：`scripts/generate_sbom.py` 从 `Cargo.lock` 与 `packages/lighttable-web/package-lock.json` 生成 CycloneDX 1.5 组件清单；validator 校验格式、版本与组件非空。
- 跨平台 CLI 包：`lineagefs-daemon-linux-x64.tar.gz`（ubuntu-latest 构建）与 `lineagefs-daemon-macos-x64.tar.gz`（macos-15-intel 构建）随 GitHub Release 发布；桌面 GUI 安装包目前仍为 Windows x86_64（NSIS/MSI/portable zip）。
- 本地同步：`python scripts/sync_local_release.py --version <ver>` 下载资产、校验上游 SHA256SUMS、重扫 demo.db、重算本地 SHA256SUMS、运行 validator 并重启 47820；`--assets-dir` 可离线，`--no-restart` 跳过重启。

## 代码签名 / 公证（需要外部凭据，仓库不包含证书）

当前发布物**未签名**：Windows SmartScreen 可能提示未知发布者，macOS CLI 包未公证。接入步骤如下（需要团队自己的凭据，禁止把证书/密码写入仓库）：

### Windows Authenticode（NSIS/MSI/daemon/desktop）

1. 准备 EV/OV 代码签名证书（`.pfx`）并存入 GitHub Actions Secrets：`WINDOWS_CERT_PFX_BASE64`、`WINDOWS_CERT_PASSWORD`。
2. 在 release workflow 的 `Build Tauri NSIS bundle` / `Build Tauri MSI bundle` 之后、`Assemble release directory` 之前增加签名步骤（示例，需在受控环境验证）：

```powershell
$pfx = Join-Path $env:RUNNER_TEMP "lineagefs.pfx"
[IO.File]::WriteAllBytes($pfx, [Convert]::FromBase64String($env:WINDOWS_CERT_PFX_BASE64))
$files = @(
  "packages/shell-desktop/src-tauri/target/release/bundle/nsis/LineageFS_${{ env.VERSION }}_x64-setup.exe",
  "packages/shell-desktop/src-tauri/target/release/bundle/msi/LineageFS_${{ env.VERSION }}_x64_en-US.msi",
  "target/release/lineagefs-daemon.exe",
  "packages/shell-desktop/src-tauri/target/release/lineagefs-desktop.exe"
)
foreach ($f in $files) {
  & signtool.exe sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 /f $pfx /p $env:WINDOWS_CERT_PASSWORD $f
}
Remove-Item $pfx -Force
```

3. 安装包与二进制签名后，重新执行 `package_release.py` / `validate_release.py` 并发布；不要修改已发布 tag。

### 发布校验和签名（GPG / Sigstore，可选）

- GPG：用离线私钥对 `SHA256SUMS.txt` 生成 `SHA256SUMS.txt.asc`，把公钥指纹写入 README；验证：`gpg --verify SHA256SUMS.txt.asc SHA256SUMS.txt`。
- Sigstore cosign（无密钥，依赖 OIDC）：`cosign sign-blob --bundle SHA256SUMS.txt.sigstore SHA256SUMS.txt`；验证：`cosign verify-blob --bundle SHA256SUMS.txt.sigstore SHA256SUMS.txt`。
- 任选其一即可；当前仓库未配置签名密钥，因此 release 只提供 SHA256 与 SBOM。

### macOS 公证

macOS CLI 包当前未公证。若要分发公证版本：在 macOS runner 导入 Developer ID Application 证书，使用 `codesign --options runtime --timestamp --sign "Developer ID Application: ..."` 签名，再用 `xcrun notarytool submit --wait` + `xcrun stapler staple` 公证；需要 Apple Developer 账号（`APPLE_ID`、`APPLE_TEAM_ID`、`APPLE_APP_PASSWORD` Secrets）。桌面 GUI 的 macOS 安装包还需要 Tauri 在 macOS 上打包与签名，当前未启用。

## 本地更新 / 版本一致性（零云端）

LineageFS 默认不访问云端更新服务：

1. 下载新版本 release 目录（或 GitHub Release 资产）。
2. 运行 `python scripts/sync_local_release.py --version <ver>`（离线时先下载资产到目录，再用 `--assets-dir <dir>`）。脚本会停止 47820 daemon、替换二进制/安装包/web dist/demo_data、重扫 demo.db、重算 SHA256SUMS、运行 validator、重启 47820。
3. Web UI 状态栏版本徽章对比 UI 构建版本、daemon `/api/health.version` 与桌面壳注入的 `desktop_version`；任一不一致会红色警告并 Toast 提示。
4. 桌面壳从 `%APPDATA%\ai.lineagefs.desktop\roots.json` 读取索引根目录并传给 daemon；首次启动没有根目录时 Web UI 进入“欢迎使用 LineageFS”引导，可选择本地文件夹或加载演示数据。

如需自动更新，必须另行决定更新源与签名信任模型（例如自建更新服务器 + 签名清单），当前版本不启用。
