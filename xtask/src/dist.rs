//! Reproducible native packaging. A successful command must produce an installer.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, bail};

const VPK_VERSION: &str = "1.2.161";

pub(crate) fn run(root: &Path) -> anyhow::Result<()> {
    // Fail before a release build if the packaging dependency is unavailable.
    // An override lets CI use an isolated tool installation without changing PATH.
    let vpk = std::env::var_os("SOVRA_VPK").unwrap_or_else(|| "vpk".into());
    let version = Command::new(&vpk).arg("--help").output().with_context(|| {
        format!("Install the build-only packaging tool: dotnet tool install -g vpk --version {VPK_VERSION}; or set SOVRA_VPK to its executable")
    })?;
    let reported = String::from_utf8_lossy(&version.stdout);
    if !version.status.success()
        || !reported.lines().any(|line| {
            line.trim()
                .starts_with(&format!("Velopack CLI {VPK_VERSION},"))
        })
    {
        bail!("Expected Velopack {VPK_VERSION}; found {}", reported.trim());
    }
    let (runtime, channel, extension) = platform(std::env::consts::OS, std::env::consts::ARCH)?;
    let target = root.join("target");
    let mut build = Command::new(env!("CARGO"));
    build
        .current_dir(root)
        // crates/sovra-embed/build.rs stops the build if the search-helper model is missing.
        .env("SOVRA_REQUIRE_EMBEDDER", "1")
        .args([
            "build",
            "--release",
            "--locked",
            "--package",
            "sovra-app",
            "--target-dir",
        ])
        .arg(&target);
    crate::run(&mut build)?;

    let exe = if cfg!(windows) { "sovra.exe" } else { "sovra" };
    // Each invocation has fresh input and output directories: old assets cannot
    // make a broken package look successful, and source/secrets cannot be bundled.
    let run_id = format!("{runtime}-{}", std::process::id());
    let stage = target.join("pack").join(&run_id);
    let output = target.join("dist").join(&run_id);
    std::fs::create_dir_all(stage.parent().context("package parent")?)?;
    std::fs::create_dir(&stage).context("create fresh package staging directory")?;
    std::fs::create_dir_all(output.parent().context("output parent")?)?;
    std::fs::create_dir(&output).context("create fresh installer output directory")?;
    std::fs::copy(target.join("release").join(exe), stage.join(exe))?;

    crate::auth_plugin::stage(root, &stage)?;

    let mut package = Command::new(vpk);
    package
        .current_dir(root)
        .args([
            "pack",
            "--skip-updates",
            "--packId",
            "SovraHarness",
            "--packTitle",
            "Sovra",
            "--packVersion",
            env!("CARGO_PKG_VERSION"),
            "--mainExe",
            exe,
            "--runtime",
            runtime,
            "--channel",
            channel,
            "--packDir",
        ])
        .arg(&stage)
        .arg("--outputDir")
        .arg(&output);
    configure_platform_package(&mut package, root, &output, std::env::consts::OS, runtime)?;
    crate::run(&mut package)?;
    let installer = find_installer(&output, extension)?;
    println!("\nInstaller: {}", installer.display());
    println!("Local build: verify signing/notarization before distributing to other computers.");
    Ok(())
}

fn configure_platform_package(
    package: &mut Command,
    root: &Path,
    output: &Path,
    os: &str,
    runtime: &str,
) -> anyhow::Result<()> {
    // One prerequisite argument preserves both the browser and the native runtime.
    match runtime {
        "win-x64" => {
            package.args(["--framework", "webview2,vcredist145-x64"]);
        }
        "win-arm64" => {
            package.args(["--framework", "webview2,vcredist145-arm64"]);
        }
        _ => {}
    }
    if os == "macos" {
        let plist = output.join("Sovra-Info.plist");
        let template = std::fs::read_to_string(root.join("packaging/macos/Info.plist.in"))?;
        std::fs::write(
            &plist,
            template
                .replace("@VERSION@", env!("CARGO_PKG_VERSION"))
                .replace(
                    "@SHORT_VERSION@",
                    env!("CARGO_PKG_VERSION")
                        .split(['-', '+'])
                        .next()
                        .expect("Cargo version has a numeric part"),
                )
                .replace("@ICON@", "DefaultApp.icns"),
        )?;
        package
            .arg("--plist")
            .arg(plist)
            .arg("--signEntitlements")
            .arg(root.join("packaging/macos/sovra.entitlements"));
    }
    Ok(())
}

fn platform(os: &str, arch: &str) -> anyhow::Result<(&'static str, &'static str, &'static str)> {
    match (os, arch) {
        ("macos", "aarch64") => Ok(("osx-arm64", "osx", "pkg")),
        ("macos", "x86_64") => Ok(("osx-x64", "osx-x64", "pkg")),
        ("windows", "x86_64") => Ok(("win-x64", "win", "exe")),
        ("windows", "aarch64") => Ok(("win-arm64", "win-arm64", "exe")),
        ("linux", "x86_64") => Ok(("linux-x64", "linux", "AppImage")),
        ("linux", "aarch64") => Ok(("linux-arm64", "linux-arm64", "AppImage")),
        _ => bail!("No supported installer target for {os}/{arch}"),
    }
}

fn find_installer(output: &Path, extension: &str) -> anyhow::Result<PathBuf> {
    let mut installers = Vec::new();
    for entry in std::fs::read_dir(output)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|value| value == extension)
            && entry.file_type()?.is_file()
            && entry.metadata()?.len() > 0
        {
            installers.push(path);
        }
    }
    if installers.len() != 1 {
        bail!(
            "Packaging did not produce exactly one nonempty .{extension} installer in {}",
            output.display()
        );
    }
    Ok(installers.remove(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_packages_keep_voice_permission_and_provision_the_workspace_browser() {
        let root = crate::root().expect("package tests run from the workspace");
        let output = std::env::temp_dir().join(format!(
            "sovra-platform-package-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&output).expect("package test output");
        for (os, runtime, expected) in [
            ("windows", "win-x64", Some("webview2,vcredist145-x64")),
            ("windows", "win-arm64", Some("webview2,vcredist145-arm64")),
            ("macos", "osx-arm64", None),
            ("linux", "linux-x64", None),
        ] {
            let mut command = Command::new("vpk");
            configure_platform_package(&mut command, &root, &output, os, runtime)
                .expect("platform package arguments");
            let args: Vec<_> = command.get_args().collect();
            let frameworks: Vec<_> = args
                .windows(2)
                .filter(|pair| pair[0] == "--framework")
                .map(|pair| pair[1])
                .collect();
            let expected: Vec<_> = expected.into_iter().map(std::ffi::OsStr::new).collect();
            assert_eq!(frameworks, expected);
            if os == "macos" {
                let plist = output.join("Sovra-Info.plist");
                assert!(
                    args.windows(2)
                        .any(|pair| { pair[0] == "--plist" && pair[1] == plist.as_os_str() })
                );
                let entitlements = root.join("packaging/macos/sovra.entitlements");
                assert!(args.windows(2).any(|pair| {
                    pair[0] == "--signEntitlements" && pair[1] == entitlements.as_os_str()
                }));
                let contents = std::fs::read_to_string(plist).expect("generated app identity");
                assert!(contents.contains("NSMicrophoneUsageDescription"));
                assert!(contents.contains("com.sovra.harness"));
                assert!(contents.contains(env!("CARGO_PKG_VERSION")));
                assert!(!contents.contains("@VERSION@"));
                assert!(!contents.contains("@SHORT_VERSION@"));
                assert!(!contents.contains("@ICON@"));
            }
        }
        std::fs::remove_dir_all(output).expect("remove package test output");
        let (_, workflow) = shipped_release_sources();
        let windows = workflow
            .split_once("if [[ \"$RUNNER_OS\" == \"Windows\" ]]; then")
            .expect("Windows prerequisites do not depend on signing secrets")
            .1;
        let (before_signing, _) = windows
            .split_once("if [[ \"$HAS_WIN_SIGNING\" == \"true\" ]]; then")
            .expect("signing remains optional");
        assert!(before_signing.contains("ARGS+=(--framework \"webview2,vcredist145-x64\")"));
        assert_eq!(before_signing.matches("--framework").count(), 1);
        for prerequisite in ["webview2", "vcredist145-x64"] {
            assert!(workflow.contains(&format!(
                "python3 .github/scripts/check_windows_runtime.py release-staging/dist {prerequisite}"
            )));
        }
    }

    #[test]
    fn maps_supported_platforms_and_rejects_unknown_targets() {
        assert_eq!(
            platform("macos", "aarch64").expect("supported"),
            ("osx-arm64", "osx", "pkg")
        );
        assert_eq!(
            platform("windows", "x86_64").expect("supported"),
            ("win-x64", "win", "exe")
        );
        assert_eq!(
            platform("linux", "x86_64").expect("supported"),
            ("linux-x64", "linux", "AppImage")
        );
        assert!(platform("freebsd", "x86_64").is_err());
    }

    #[test]
    fn rejects_missing_empty_and_ambiguous_installers() {
        let dir = std::env::temp_dir().join(format!("sovra-package-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("test directory");
        assert!(find_installer(&dir, "pkg").is_err());
        std::fs::write(dir.join("Sovra.pkg"), []).expect("empty package");
        assert!(find_installer(&dir, "pkg").is_err());
        std::fs::write(dir.join("Sovra.pkg"), b"package payload").expect("test package");
        assert_eq!(
            find_installer(&dir, "pkg").expect("one installer"),
            dir.join("Sovra.pkg")
        );
        std::fs::write(dir.join("Other.pkg"), b"unexpected duplicate").expect("duplicate");
        assert!(find_installer(&dir, "pkg").is_err());
        std::fs::remove_dir_all(dir).expect("remove test directory");
    }

    /// The release workflow and the workspace manifest on disk, not a copy of either.
    fn shipped_release_sources() -> (String, String) {
        let root = crate::root().expect("release test runs from the invoked workspace");
        let manifest = std::fs::read_to_string(root.join("Cargo.toml")).expect("root Cargo.toml");
        let workflow = std::fs::read_to_string(root.join(".github/workflows/release.yml"))
            .expect("shipped release workflow");
        (manifest, workflow)
    }

    fn workspace_package_version(manifest: &str) -> String {
        let mut in_package = false;
        for line in manifest.lines() {
            if line == "[workspace.package]" {
                in_package = true;
                continue;
            }
            if in_package && line.starts_with('[') {
                break;
            }
            if in_package {
                let Some(rest) = line.strip_prefix("version = ") else {
                    continue;
                };
                return rest.trim().trim_matches('"').to_string();
            }
        }
        panic!("workspace package version missing from Cargo.toml");
    }

    fn semver_triple(version: &str) -> (u64, u64, u64) {
        let mut parts = version.split('.');
        let major = parts
            .next()
            .and_then(|part| part.parse().ok())
            .expect("major");
        let minor = parts
            .next()
            .and_then(|part| part.parse().ok())
            .expect("minor");
        let patch = parts
            .next()
            .and_then(|part| part.parse().ok())
            .expect("patch");
        assert!(
            parts.next().is_none(),
            "package version is major.minor.patch"
        );
        (major, minor, patch)
    }

    #[test]
    fn main_push_builds_three_os_executables_at_the_package_version() {
        let (manifest, workflow) = shipped_release_sources();
        let version = workspace_package_version(&manifest);
        assert_ne!(
            version, "main",
            "the package version is never the branch name"
        );
        assert!(
            semver_triple(&version) > (0, 3, 0),
            "shipped version {version} must be greater than 0.3.0"
        );
        assert!(
            workflow.contains("branches: [main]"),
            "a push to main runs the release workflow"
        );
        assert!(
            workflow.contains("os: [self-hosted, macOS]"),
            "the Mac installer is built on the owner's Mac"
        );
        assert!(
            !workflow.contains("macos-15")
                && !workflow.contains("macos-14")
                && !workflow.contains("macos-latest"),
            "a GitHub-hosted Mac runner is billed"
        );
        for row in [
            "{ os: windows-latest, channel: win, exe: sovra.exe }",
            "{ os: ubuntu-24.04, channel: linux, exe: sovra }",
        ] {
            assert!(workflow.contains(row), "missing matrix row {row}");
        }
        assert!(workflow.contains("cargo build --release --locked --package sovra-app"));
        assert!(workflow.contains("[workspace.package]"));
        assert!(workflow.contains("workflow_dispatch:"));
        let publish_job = &workflow[workflow.find("  publish:\n").expect("publish job")..];
        assert!(
            publish_job.contains("github.event_name == 'push'"),
            "a manually dispatched candidate build must never publish"
        );
        assert!(
            publish_job.contains("needs.package.result == 'success'")
                && publish_job
                    .contains("(needs.verify.result == 'success' || needs.verify.result == 'skipped')")
                && publish_job.contains(
                    "(needs.verify_main.result == 'success' || needs.verify_main.result == 'skipped')"
                ),
            "publishing requires successful packages and the applicable CI gate"
        );
        assert!(
            workflow.contains("github.ref_name == 'main'")
                && workflow.contains("github.event_name != 'push'"),
            "a main push records the local gate; a tag or manual candidate keeps the reusable CI workflow"
        );
        assert!(
            workflow.contains("\"$EVENT_NAME\" == \"push\""),
            "manual builds have no previous push to compare"
        );
        assert!(workflow.contains("version = "));
        assert!(workflow.contains("packVersion \"$version\""));
        assert!(workflow.contains("tag=\"v$version\""));
        assert!(workflow.contains("gh release create \"$tag\""));
        assert!(workflow.contains("--verify-tag --draft"));
        assert!(workflow.contains("path: target/release/${{ matrix.exe }}"));
        assert!(!workflow.contains("VERSION=\"${GITHUB_REF_NAME#v}\""));
        assert!(!workflow.contains("--tag \"$GITHUB_REF_NAME\""));
        assert!(workflow.contains("HAS_MAC_SIGNING"));
        assert!(workflow.contains("HAS_WIN_SIGNING"));
        assert!(workflow.contains("runner.os == 'macOS' && env.HAS_MAC_SIGNING == 'true'"));
        assert!(workflow.contains("runner.os == 'Windows' && env.HAS_WIN_SIGNING == 'true'"));
        // A release tag with a missing executable must not count as done.
        assert!(
            !workflow.contains("is already published. The same version is not published again."),
            "tag existence alone must not skip publishing"
        );
        // One list of what a complete release carries, read by the job that decides
        // whether to build and by the job that publishes, so they cannot disagree.
        let required = workflow
            .find("RELEASE_ASSETS: >-\n    sovra-macos sovra.exe\n")
            .expect("the release lists macOS sovra and Windows sovra.exe");
        assert_eq!(
            workflow
                .matches("read -r -a required <<< \"${RELEASE_ASSETS//@VERSION@/$version}\"")
                .count(),
            2,
            "prepare and publish both read the one asset list"
        );
        let assets_check = workflow
            .find("--json assets")
            .expect("publishing looks at release assets");
        let skip_when_complete = workflow
            .find("already has the macOS and Windows executables")
            .expect("a complete release is not published again");
        let exit_ok = workflow[skip_when_complete..]
            .find("exit 0")
            .expect("complete draft returns success")
            + skip_when_complete;
        assert!(
            required < assets_check
                && assets_check < skip_when_complete
                && skip_when_complete < exit_ok
        );
        let upload = workflow
            .find("gh release upload")
            .expect("uploads all three executables onto the version release");
        let public_guard = workflow
            .find("if jq -e '.draft == false'")
            .expect("public releases are checked before any publishing mutation");
        let public_done = workflow
            .find("is already public and complete")
            .expect("a complete public release is left unchanged");
        assert!(public_guard < public_done && public_done < upload);
        let guard = &workflow[public_guard..public_done];
        assert!(guard.contains(".state == \"uploaded\" and .size > 0"));
        assert!(
            guard.contains("exit 1"),
            "an incomplete public release requires a new version"
        );
        for copy in [
            "cp dist/executable-osx/sovra named/sovra-macos",
            "cp dist/executable-win/sovra.exe named/sovra.exe",
            "cp dist/executable-linux/sovra named/sovra-linux",
        ] {
            let rename = workflow.find(copy).expect("unique executable asset name");
            assert!(rename < upload, "asset is named before upload: {copy}");
        }
        assert!(workflow[upload..].contains("--clobber named/*"));
        let decide = workflow
            .find("sh .github/scripts/verified-channels.sh dist")
            .expect("publish asks the signature script which channels may upload");
        assert!(
            decide < upload,
            "a channel is chosen from its signature marker before upload"
        );
        let missing = workflow
            .find("Release $tag is missing")
            .expect("a missing release asset fails the publish step");
        let exit_missing = workflow[missing..]
            .find("exit 1")
            .expect("missing executable is a failed publish");
        assert!(exit_ok < upload && upload < missing && exit_missing > 0);
        assert!(!workflow.contains("--merge --publish"));
        for asset in [
            "SovraHarness-osx-Setup.pkg",
            "SovraHarness-win-Setup.exe",
            "releases.osx.json",
            "releases.win.json",
        ] {
            assert!(workflow[required..assets_check].contains(asset));
        }
        assert!(workflow[missing..].contains("publish_draft"));
    }

    /// A push that leaves the version alone must still build it when its release
    /// never finished, and must not start a second build beside one in progress.
    #[test]
    fn an_unfinished_release_is_built_again_by_a_later_push() {
        let (_, workflow) = shipped_release_sources();
        let prepare = &workflow[workflow.find("  prepare:").expect("prepare job")
            ..workflow.find("  verify:").expect("verify job")];
        let unchanged = prepare
            .find("if [[ \"$previous\" == \"$version\" ]]; then")
            .expect("the version is compared with the previous push");
        let published = prepare
            .find("releases/tags/$tag")
            .expect("prepare asks whether the version was really published");
        let in_progress = prepare
            .find("actions/workflows/release.yml/runs")
            .expect("prepare looks for an earlier Release run still working");
        let build = prepare[in_progress..]
            .find("build=true")
            .expect("an unfinished release with nobody working on it is built");
        assert!(unchanged < published && published < in_progress && build > 0);
        // Not knowing is never a reason to build or to fail the push.
        assert!(prepare.contains("Could not ask whether $tag is published"));
        assert!(prepare.contains("Could not list Release runs"));
        assert!(prepare.contains("actions: read"));
        assert!(
            !prepare.contains("contents: write"),
            "deciding needs no write access"
        );
    }

    /// Sign-in ids reach the release build from repository settings, never from
    /// a value written in the workflow.
    #[test]
    fn release_builds_take_sign_in_ids_from_repository_settings() {
        let (_, workflow) = shipped_release_sources();
        for line in [
            "SOVRA_GITHUB_CLIENT_ID: ${{ vars.SOVRA_GITHUB_CLIENT_ID }}",
            "SOVRA_GOOGLE_CLIENT_ID: ${{ vars.SOVRA_GOOGLE_CLIENT_ID }}",
            "SOVRA_GOOGLE_CLIENT_SECRET: ${{ secrets.SOVRA_GOOGLE_CLIENT_SECRET }}",
        ] {
            assert!(workflow.contains(line), "missing {line}");
        }
        assert!(!workflow.contains(".apps.googleusercontent.com"));
        let build = &workflow[workflow.find("      - name: Build\n").expect("build step")..];
        let before_compile = build
            .split_once("cargo build --release")
            .expect("release build")
            .0;
        for name in ["SOVRA_GOOGLE_CLIENT_ID", "SOVRA_GOOGLE_CLIENT_SECRET"] {
            assert!(
                before_compile.contains(&format!("${{{name}:?")),
                "a missing {name} must stop packaging"
            );
        }
    }

    /// The script the publish job runs. A missing marker skips that platform
    /// and still lists the platforms that have one.
    #[test]
    fn a_missing_signature_skips_that_platform_and_still_uploads_the_others() {
        let root = crate::root().expect("workspace root");
        let script = root.join(".github/scripts/verified-channels.sh");
        let workflow = std::fs::read_to_string(root.join(".github/workflows/release.yml"))
            .expect("release workflow");
        let linux = workflow
            .find("name: Linux official installers are not signed")
            .expect("linux has its own step");
        let next = workflow[linux..]
            .find("\n      - ")
            .expect("linux step ends")
            + linux;
        assert!(
            !workflow[linux..next].contains("exit 1"),
            "a missing Linux signing secret must not fail the package job"
        );
        assert!(workflow.contains("hashFiles('target/dist/signature-verified') != ''"));
        assert!(
            !workflow.contains("if [[ ! -f \"dist/dist-$channel/signature-verified\" ]]; then"),
            "one missing marker must not reject the other platforms"
        );
        let publish = workflow
            .find("sh .github/scripts/verified-channels.sh dist")
            .expect("publish runs the script");
        let upload = workflow.find("gh release upload").expect("upload");
        assert!(publish < upload);

        let dir =
            std::env::temp_dir().join(format!("sovra-verified-channels-{}", std::process::id()));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("clean previous directory");
        }
        for channel in ["osx", "win", "linux"] {
            std::fs::create_dir_all(dir.join(format!("dist-{channel}"))).expect("channel dir");
        }
        let run = |root: &Path| {
            let output = Command::new("sh")
                .arg(&script)
                .arg(root)
                .output()
                .expect("run verified-channels.sh");
            (
                output.status.code().expect("script exited"),
                String::from_utf8(output.stdout).expect("script stdout"),
            )
        };
        std::fs::write(dir.join("dist-osx/signature-verified"), b"verified\n").expect("osx");
        std::fs::write(dir.join("dist-win/signature-verified"), b"verified\n").expect("win");
        let (code, stdout) = run(&dir);
        assert_eq!(code, 0, "signed platforms still upload");
        assert_eq!(stdout, "osx\nwin\n");
        assert!(!stdout.contains("linux"));

        std::fs::remove_file(dir.join("dist-osx/signature-verified")).expect("drop osx");
        std::fs::remove_file(dir.join("dist-win/signature-verified")).expect("drop win");
        let (code, stdout) = run(&dir);
        assert_ne!(code, 0, "no verified platform uploads nothing");
        assert_eq!(stdout, "");

        std::fs::write(dir.join("dist-linux/signature-verified"), b"verified\n").expect("linux");
        let (code, stdout) = run(&dir);
        assert_eq!(code, 0);
        assert_eq!(stdout, "linux\n");
        std::fs::remove_dir_all(&dir).expect("remove test directory");
    }
}
