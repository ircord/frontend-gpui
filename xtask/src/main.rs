//! Repository tasks: `cargo xtask <command>`.
//!
//! GPUI needs a C toolchain and Linux system libraries, and the Windows build
//! needs clang, lld and the Microsoft libraries `cargo-xwin` fetches. All of it
//! runs inside the image built from `tools/build.Dockerfile`, so the only
//! things a host needs are Rust, git and Docker. The macOS build is the
//! exception: it runs on a Mac, without Docker (see `macos.rs`).

mod capture;
mod container;
mod contract;
mod credits;
mod dev;
mod installer_paths;
mod integration;
mod macos;
mod package;
mod release;

use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use std::process::Command;

const USAGE: &str = "\
usage: cargo xtask <command>

  contract [--check]   refresh (or check) crates/contract from the backend checkout
  credits [--check]    write (or check) Ircoid's contributor list from git history (release step)
  build windows        cross-build dist/ircord.exe in the build container
  build linux          build dist/ircord and dist/ircord-linux-x86_64.tar.gz in the build container
  build macos          build dist/IRCord GPUI.app (run on a Mac; needs Xcode, no Docker)
  dev [--restart]      watch native code with hot-patching or full restarts (Dioxus CLI 0.7.10)
  package linux        build dist/IRCord-GPUI-Linux-x64.deb and .AppImage in the build container
  package windows      build dist/IRCord-GPUI-Windows-x64-setup.exe in the build container
  package macos        build the .dmg and the updater's .app.tar.gz in dist/ (on a Mac)
  check                fmt, clippy, contract check and tests: what CI runs on a pull request
  check lint           its first half alone: fmt, clippy and the contract check
  check tests          its second half alone: cargo test
  ladder               the local ladder: check, compile checks, and the installers when the change needs them
  release-assets <version> <installers> <out> <owner/repo>
                       sign the installers, write latest.json and SHA256SUMS (publish job)
  image-tag            print the build image's name (CI builds the image under it)
  integration          run the client against a real backend in disposable containers
  capture              screenshot the Linux app against a disposable backend (target/capture/)
  shell -- <cmd...>    run a command in the build container (e.g. cargo test -p ircord-client)
";

fn main() -> Result<()> {
    let root = repo_root();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["contract"] => contract::run(&root, false),
        ["contract", "--check"] => contract::run(&root, true),
        ["credits"] => credits::run(&root, false),
        ["credits", "--check"] => credits::run(&root, true),
        ["build", "windows"] => container::build_windows(&root),
        ["build", "linux"] => container::build_linux(&root),
        ["build", "macos"] => macos::build(&root).map(drop),
        ["dev"] => dev::run(&root, true),
        ["dev", "--restart"] => dev::run(&root, false),
        ["package", "linux"] => package::linux(&root),
        ["package", "windows"] => package::windows(&root),
        ["package", "macos"] => package::macos(&root),
        ["check"] => check(&root),
        ["check", "lint"] => lint(&root),
        ["check", "tests"] => tests(&root),
        ["ladder"] => ladder(&root),
        ["release-assets", version, installers, out, repo] => release::run(
            &root,
            version,
            std::path::Path::new(installers),
            std::path::Path::new(out),
            repo,
        ),
        ["image-tag"] => {
            println!("{}", container::image_tag(&root)?);
            Ok(())
        }
        ["integration"] => integration::run(&root),
        ["capture"] => capture::run(&root),
        ["shell", "--", rest @ ..] if !rest.is_empty() => container::run(&root, rest),
        _ => {
            eprint!("{USAGE}");
            bail!("unknown command")
        }
    }
}

/// `check`, then the app's compile checks for Linux and Windows, then the
/// installers only for a change that makes CI build them (see
/// `installer_paths`).
fn ladder(root: &std::path::Path) -> Result<()> {
    check(root)?;
    step("cargo check, app without test features");
    container::run(
        root,
        &["cargo", "check", "-p", "ircord-app", "--bin", "ircord"],
    )?;
    // The web engine is off by default, so nothing else compiles the app
    // with it (Linux only; its Windows link is checked by hand for now).
    step("cargo check, app with the web engine");
    container::run(
        root,
        &[
            "cargo",
            "check",
            "-p",
            "ircord-app",
            "--bin",
            "ircord",
            "--features",
            "web-engine",
        ],
    )?;
    step("cargo xwin check, app for Windows");
    container::run(
        root,
        &[
            "cargo",
            "xwin",
            "check",
            "--target",
            container::WINDOWS_TARGET,
            "-p",
            "ircord-app",
            "--bin",
            "ircord",
        ],
    )?;
    match installer_paths::needed(root)? {
        Some(why) => {
            println!("\ninstallers needed: {why}");
            step("cargo xtask package windows");
            package::windows(root)?;
            step("cargo xtask package linux");
            package::linux(root)?;
        }
        None => println!(
            "\nno installer path changed against main: installers skipped (CI builds them for such changes)"
        ),
    }
    println!("\nladder passed");
    Ok(())
}

/// Ladder steps 1 to 3. `check.yaml` runs the two halves side by side.
fn check(root: &std::path::Path) -> Result<()> {
    lint(root)?;
    tests(root)?;
    println!("\ncheck passed");
    Ok(())
}

/// Ladder steps 1 and 2.
fn lint(root: &std::path::Path) -> Result<()> {
    step("cargo fmt --check");
    container::run(root, &["cargo", "fmt", "--all", "--check"])?;
    step("cargo clippy");
    container::run(
        root,
        &[
            "cargo",
            "clippy",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
    )?;
    // The web engine's decoders too: the same code runs on all three, and
    // nothing else compiles it for the other two.
    step("cargo clippy for macOS and Windows (ircord-platform, ircord-web-decode)");
    container::run(
        root,
        &[
            "cargo",
            "clippy",
            "--target",
            "aarch64-apple-darwin",
            "-p",
            "ircord-platform",
            "-p",
            "ircord-web-decode",
            "--",
            "-D",
            "warnings",
        ],
    )?;
    container::run(
        root,
        &[
            "cargo",
            "xwin",
            "clippy",
            "--target",
            container::WINDOWS_TARGET,
            "-p",
            "ircord-platform",
            "-p",
            "ircord-web-decode",
            "--",
            "-D",
            "warnings",
        ],
    )?;
    // The call crate's LiveKit compiles Objective-C++ against the macOS SDK,
    // which this container lacks: it is checked for Windows here and built
    // for macOS only by CI's Mac job.
    step("cargo clippy for Windows (ircord-call)");
    container::run(
        root,
        &[
            "cargo",
            "xwin",
            "clippy",
            "--target",
            container::WINDOWS_TARGET,
            "-p",
            "ircord-call",
            "--",
            "-D",
            "warnings",
        ],
    )?;
    step("cargo xtask contract --check");
    contract::run(root, true)
}

/// Ladder step 3.
fn tests(root: &std::path::Path) -> Result<()> {
    step("cargo test --workspace");
    container::run(root, &["cargo", "test", "--workspace"])
}

/// Runs a host command and fails when it does.
pub(crate) fn run(cmd: &mut Command) -> Result<()> {
    let status = cmd
        .status()
        .with_context(|| format!("run {:?}", cmd.get_program()))?;
    if !status.success() {
        bail!("{:?} failed", cmd.get_program());
    }
    Ok(())
}

fn step(name: &str) {
    println!("\n==> {name}");
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives in the repository root")
        .to_path_buf()
}
