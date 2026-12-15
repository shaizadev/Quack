# Packaging and CI

How Quack gets from source to a file a QA can install. Everything is built by GitHub Actions; nothing here needs a Windows or Mac machine of your own.

| File | What it does |
|---|---|
| `.github/workflows/ci.yml` | On every push and pull request: `cargo test --workspace --locked` and `cargo clippy --workspace --all-targets --locked -- -D warnings` on Linux, Windows and macOS. |
| `.github/workflows/release-build.yml` | Builds the installable files (below). Runs on tags `v*` and by hand. |
| `packaging/windows/quack.iss` | Inno Setup script for the Windows installer. |

## Cutting a build

1. Make sure CI is green on the commit you want to ship.
2. Either:
   - **Tag it.** The tag must match the crate version: for `version = "0.1.0"` in the crates' `Cargo.toml`, push `v0.1.0`. A mismatch fails the first job on purpose.
   - **Or run it by hand.** Actions tab, "Release build", Run workflow, pick the branch. Files are named `<crate version>-<short commit>`.
3. Wait for the run (roughly 10 to 25 minutes cold, faster with the cache). Open the run page; the files are under **Artifacts** at the bottom.

| Artifact | Contents | For |
|---|---|---|
| `Quack-<ver>-windows-x64-setup` | `Quack-<ver>-windows-x64-setup.exe` | QAs: the one-file installer |
| `Quack-<ver>-windows-x64-portable` | zip with `quack-overlay.exe` and `quack.exe` | Machines where installers are blocked |
| `Quack-<ver>-macos` | `Quack-<ver>-macos-arm64.zip` containing `Quack.app` | QAs on Apple Silicon Macs |
| `Quack-<ver>-linux-x64` | tarball with both binaries | Developers |

GitHub wraps each artifact in its own zip, so the QA downloads a zip that contains the installer (or the app zip). Artifacts are kept for 90 days by default and need a GitHub login with access to the repo. To hand a file to someone without repo access, download it and share it yourself.

Each job smoke-tests before uploading: `quack --help` and `quack --version` everywhere, and `quack-overlay --version` and `--self-test` (headless frames, an Excel write-back and bug-draft building, no network) on Windows and Linux; on Windows it also installs the setup silently, checks the files and the Start menu shortcut, runs the installed CLI, and uninstalls. On macOS it verifies the signature after unzipping. If a smoke step fails, nothing is uploaded.

### Installer choice (Windows)

Inno Setup, not a WiX MSI. Reasons: a per-user install with no admin prompt is a two-line setting (`PrivilegesRequired=lowest`, `{autopf}` resolves to `%LOCALAPPDATA%\Programs`); one small script is easy to review; and it installs from Chocolatey on `windows-latest` with a pinned version, whereas WiX needs either a preinstalled toolset whose version has changed between runner images or a compile of `cargo-wix`. Trade-off: an `.exe` setup is not an MSI, so IT teams that deploy through Intune or GPO would want an MSI later. The installer is built for 64-bit Windows only.

The installer puts Quack under `%LOCALAPPDATA%\Programs\Quack`, adds a Start menu shortcut named "Quack" (and an optional desktop shortcut), and registers an uninstaller in Settings, Apps. Installing a newer version over an old one upgrades in place. It does not add `quack.exe` to `PATH` and has no file association.

## Installing on Windows

1. Download and unzip the artifact, then double-click `Quack-<ver>-windows-x64-setup.exe`.
2. Windows SmartScreen will say **"Windows protected your PC"** because the build is not code signed yet. Click **More info**, then **Run anyway**. (If you do not see More info, the file is blocked by a policy; see below.)
3. Click through the installer. No admin rights are needed. Launch Quack from the Start menu.

If "Run anyway" is missing, or the file was blocked after download: right-click the `.exe`, Properties, tick **Unblock** at the bottom, OK. Company-managed machines may block unsigned executables entirely (AppLocker, Smart App Control, or an antivirus policy); then IT must allow the file by hash or publisher, which is one more reason to sign (see below). Smart App Control in "On" mode refuses unsigned apps with no override.

The portable zip needs no install: unzip and run `quack-overlay.exe`. The same SmartScreen prompt applies.

## Installing on macOS

The app is ad-hoc signed (a signature with no Apple identity), not notarized. The zip is built on Apple Silicon, so it runs on M-series Macs only.

1. Unzip the download and drag `Quack.app` to Applications.
2. First launch, macOS 14 and earlier: right-click `Quack.app`, choose **Open**, then **Open** in the dialog.
3. macOS 15 and later: double-click once and dismiss the warning, then System Settings, Privacy & Security, scroll to the message about Quack, and click **Open Anyway**. Right-click Open no longer works there.
4. Alternative from Terminal, for any version: `xattr -dr com.apple.quarantine /Applications/Quack.app`.

You only do this once per downloaded copy. A new build downloaded later is quarantined again.

## What code signing would take

Not set up yet. All of the below is for later; figures are approximate and change, so check the vendor pages.

**Windows**
- *Azure Trusted Signing (now Azure Artifact Signing):* low monthly fee (roughly 10 USD/month at the basic tier). Needs an Azure subscription, identity validation of the organization or individual, and a signing step in the workflow using Microsoft's GitHub Action. Availability for individuals and for non-US/Canada organizations has been limited; confirm eligibility first. Certificates are short lived, so signing must happen in CI.
- *OV code signing certificate:* roughly 100 to 400 USD/year from a certificate authority. Since 2023 the private key must live on a hardware token or in a cloud HSM, so CI signing needs the CA's cloud signing service or a self-hosted runner. SmartScreen reputation builds up slowly after signing.
- *EV certificate:* the most expensive (a few hundred USD/year), also hardware/cloud-key based. It no longer gives instant SmartScreen trust the way it once did, so it is rarely worth the extra cost over OV or Trusted Signing.

**macOS**
- *Apple Developer Program:* 99 USD/year. Gives a Developer ID Application certificate, notarization (`xcrun notarytool`) and stapling. That removes the Gatekeeper warnings entirely. Needs an Apple ID with two-factor authentication, an app-specific password or App Store Connect API key stored as GitHub secrets, a hardened-runtime `codesign` in place of the current ad-hoc one in `macos/build.sh`, and a notarize-and-staple step before `ditto`.
- A universal (Intel + Apple Silicon) build: run `UNIVERSAL=1 macos/build.sh`. CI builds for the runner's architecture (Apple Silicon) only.

Secrets for any of these go in GitHub repository secrets and are used only from the release workflow; do not add them to the repo.

## Known limits

- CI runs on GitHub's hosted runners with no interactive tester. It proves that the code compiles, tests and lints on all three OSes, that the installer installs, creates its shortcut, runs the CLI and uninstalls, and that the `.app` signature verifies. It cannot prove that the overlay window looks right, docks and drags correctly on a real desktop, or that SmartScreen and Gatekeeper behave as described on a QA's managed machine. Someone still has to run the installed app once on a real Windows and a real Mac.
- Release workflow action versions are pinned to commit SHAs. To update them, look up the new tag's SHA and replace both the SHA and the version comment.
